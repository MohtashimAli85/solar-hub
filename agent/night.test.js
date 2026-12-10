import test from "node:test";
import assert from "node:assert/strict";
import { buildPrompt, NIGHT_SCHEMA } from "./night.js";
import { strict } from "./lib.js";

const input = {
  month: "December",
  latitude: 31.5,
  now: "Wed 09 Dec 2026, 20:03",
  floor_soc: 20,
  standby_drain_a: 1,
  min_reserve_soc: 26,
  soc: 84,
  rated_capacity_ah: 100,
  battery_v: 26.5,
  discharge_a: 8,
  discharge_measured: true,
  load_w: 400,
  pv_w: 0,
  sunrise: "07:05",
  hours_until_sunrise: 11,
  soc_per_backup_hour: 4.2,
  coming_day: "tomorrow",
  trajectory: [],
  outages: [],
  outage_window_days: 14,
  longest_outage: { when: "Tue 08 Dec, 23:03", minutes: 427, before_sun_hours: 6.2, reserve_to_cover: 52 },
  refill_check: {
    radiation_kwh_m2: 0.8,
    rain_prob_pct: 80,
    expected_pv_kwh: 1.8,
    refill_soc_points: 6,
    dark_day: true,
    required_reserve_soc: 89,
    stay_solar: false,
  },
  problems: [],
  history_nights: 0,
  recent_nights: [],
  weather: null,
  smart_load: { currently_on: false, trigger_amps: 0, trigger_minutes: 0 },
  usual_night_start: "21:00",
  before_usual_start: false,
};

test("the prompt sizes the outage reserve from the longest outage", () => {
  const prompt = buildPrompt(input);
  assert.match(prompt, /LONGEST outage between midnight and the sun in the last 14 days/);
  assert.match(prompt, /Tue 08 Dec, 23:03, 427 min, 6\.2 h/);
  assert.doesNotMatch(prompt, /single rare very long one/);
});

test("low radiation adds reserve and the prompt shows the code's refill check", () => {
  const prompt = buildPrompt(input);
  assert.match(prompt, /very low \(under 1 kWh\/m²\), add reserve/);
  assert.match(prompt, /0\.8 kWh\/m² radiation, 80% rain chance, about 1\.8 kWh of solar, of which about 6% of the battery/);
  assert.match(prompt, /only accepts a reserve of 89% or more/);
  assert.match(prompt, /dark day/);
});

test("rain on its own is not evidence while the radiation is decent", () => {
  const prompt = buildPrompt(input);
  assert.match(prompt, /Cloud % and rain chance on their own are not evidence while the radiation is decent/);
});

test("a day with next to no refill says the code only accepts solar", () => {
  const prompt = buildPrompt({ ...input, refill_check: { ...input.refill_check, refill_soc_points: 0, stay_solar: true } });
  assert.match(prompt, /code only accepts "solar" tonight/);
});

test("the problems from the last answer are sent back", () => {
  const prompt = buildPrompt({ ...input, problems: ["A 35% reserve can't be back to 95% by sunset."] });
  assert.match(prompt, /YOUR PREVIOUS ANSWER FAILED THE APP'S CHECK/);
  assert.match(prompt, /- A 35% reserve can't be back/);
  assert.doesNotMatch(buildPrompt(input), /PREVIOUS ANSWER FAILED/);
});

test("it still works without a refill estimate or an outage", () => {
  const prompt = buildPrompt({ ...input, refill_check: null, longest_outage: null, problems: undefined });
  assert.match(prompt, /no refill estimate/);
  assert.match(prompt, /No outage between midnight and the sun in the last 14 days/);
});

const gridCharge = {
  enabled: true,
  allowed: true,
  blocked_reason: null,
  charging_now: false,
  grid_on: true,
  required_soc: 50,
  outage_reserve_soc: 52,
  refill_reserve_soc: 40,
  shortfall_pct: 10,
  rate_pct_per_hour: 15,
  rate_measured: false,
  hours_left: 9.5,
  reachable_soc: 50,
  max_target_soc: 50,
  sun_can_fix: null,
  peak_window: null,
  in_peak_now: false,
  peak_ends_at: null,
};
const low = { ...input, soc: 40 };

test("the schema requires grid_charge with on and target_soc", () => {
  assert.ok(NIGHT_SCHEMA.required.includes("grid_charge"));
  const g = NIGHT_SCHEMA.properties.grid_charge;
  assert.equal(g.type, "object");
  assert.deepEqual(g.required, ["on", "target_soc"]);
  assert.equal(g.properties.on.type, "boolean");
  assert.equal(g.properties.target_soc.type, "number");
  assert.deepEqual(NIGHT_SCHEMA.properties.mode.enum, ["sbg", "solar"]);
});

test("strict mode forbids extra keys on the nested grid_charge object and keeps everything required", () => {
  const strictSchema = strict(NIGHT_SCHEMA);
  assert.equal(strictSchema.additionalProperties, false);
  assert.equal(strictSchema.properties.grid_charge.additionalProperties, false);
  for (const object of [strictSchema, strictSchema.properties.grid_charge]) {
    assert.deepEqual([...object.required].sort(), Object.keys(object.properties).sort());
  }
  assert.equal(NIGHT_SCHEMA.properties.grid_charge.additionalProperties, undefined);
});

test("the prompt frames grid charging as critical-only and shows the numbers", () => {
  const prompt = buildPrompt({ ...low, grid_charge: gridCharge });
  assert.doesNotMatch(prompt, /never charged from the grid/);
  assert.doesNotMatch(prompt, /[Ss]low grid charging|about 2% an hour/);
  assert.match(prompt, /Grid charging:/);
  assert.match(prompt, /only for a very critical situation; the sun is always the main source/);
  assert.match(prompt, /It is never for tomorrow's refill/);
  assert.match(prompt, /about 15\.0% an hour \(the default for the charger setting\) and never above 50%/);
  assert.match(prompt, /critical reserve is 52%, above the 50% cap, so a charge aims at 50% and then the house just stays in Solar mode; that is not a failure/);
  assert.match(prompt, /shortfall of 10%/);
  assert.match(prompt, /9\.5 h until the sun can take over/);
  assert.doesNotMatch(prompt, /only get part of the way/);
  assert.match(prompt, /- grid_charge: /);
  assert.match(prompt, /never above 50\)/);
  assert.match(prompt, /a target_soc above the cap \(50%\)/);
});

test("a measured rate is labelled as measured", () => {
  assert.match(buildPrompt({ ...low, grid_charge: { ...gridCharge, rate_measured: true } }), /\(measured on the battery\)/);
});

test("it says plainly when charging cannot reach the target in time", () => {
  const prompt = buildPrompt({ ...low, grid_charge: { ...gridCharge, reachable_soc: 45 } });
  assert.match(prompt, /below 50%: charging will only get part of the way by the time the sun takes over/);
  assert.match(prompt, /still charge/);
});

test("peak hours and a blocked reason are mentioned", () => {
  const prompt = buildPrompt({
    ...low,
    grid_charge: {
      ...gridCharge,
      allowed: false,
      blocked_reason: "peak hours 18:00–22:00, until 10 PM",
      peak_window: "18:00–22:00",
      in_peak_now: true,
      peak_ends_at: "10 PM",
    },
  });
  assert.match(prompt, /peak hours \(18:00–22:00\)/);
  assert.match(prompt, /peak time now until 10 PM/);
  assert.match(prompt, /within 5 points of the floor/);
  assert.match(prompt, /charge once the peak is over/);
  assert.match(prompt, /Charging cannot start now: peak hours 18:00–22:00, until 10 PM\./);
});

test("a sunny day where the sun can fix it says grid charging is not needed", () => {
  const prompt = buildPrompt({ ...low, grid_charge: { ...gridCharge, sun_can_fix: true } });
  assert.match(prompt, /can lift the battery to the reserve by sunset, so grid charging is not needed/);
  assert.match(buildPrompt({ ...low, grid_charge: { ...gridCharge, sun_can_fix: false } }), /can't lift the battery to the reserve by sunset/);
});

test("when only the refill check wants more, hold in solar with grid charging off", () => {
  const prompt = buildPrompt({
    ...low,
    grid_charge: { ...gridCharge, shortfall_pct: 0, required_soc: 30, outage_reserve_soc: 30, refill_reserve_soc: 60 },
  });
  assert.match(prompt, /no shortfall/);
  assert.match(prompt, /refill check for tomorrow wants 60%, more than the battery has; that never triggers grid charging/);
  assert.match(prompt, /answer mode "solar" \(hold the battery, the grid carries the house\) with grid_charge on false/);
  assert.doesNotMatch(buildPrompt({ ...low, grid_charge: gridCharge }), /refill check for tomorrow wants/);
});

test("with no recorded outage there is no critical reserve and no charging", () => {
  const prompt = buildPrompt({ ...low, grid_charge: { ...gridCharge, outage_reserve_soc: null, required_soc: 0, shortfall_pct: 0, allowed: false } });
  assert.match(prompt, /No outage was recorded, so there is no critical reserve and grid charging is not allowed/);
});

test("a grid that is off is explained", () => {
  assert.match(buildPrompt({ ...low, grid_charge: { ...gridCharge, grid_on: false } }), /grid is off right now; if there is a shortfall still answer on/);
});

test("without grid_charge the prompt says it is unavailable", () => {
  for (const missing of [undefined, null, { ...gridCharge, enabled: false }]) {
    const prompt = buildPrompt({ ...low, grid_charge: missing });
    assert.match(prompt, /Grid charging is unavailable/);
    assert.match(prompt, /"on": false, "target_soc": 0/);
    assert.doesNotMatch(prompt, /shortfall of/);
  }
});

test("the problems about grid charge are sent back", () => {
  const prompt = buildPrompt({ ...low, grid_charge: gridCharge, problems: ["Grid charging can't be off with a 10% shortfall while the grid is on."] });
  assert.match(prompt, /YOUR PREVIOUS ANSWER FAILED THE APP'S CHECK/);
  assert.match(prompt, /- Grid charging can't be off/);
});
