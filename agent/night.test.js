import test from "node:test";
import assert from "node:assert/strict";
import { buildPrompt } from "./night.js";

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
