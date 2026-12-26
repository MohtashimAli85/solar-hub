use serde_json::{json, Value};

use crate::ai::llm::{generate_structured, StructuredRequest};
use crate::automation::agent::{
    AgentError, NightInput, NightOutcomeRow, NightPlan, OutageReturnRow, OutageRow, RecentDayRow, RefillCheck, RefillSummary,
    SmartLoadBrief, WeatherBrief,
};

use super::prompt::{lines, n};

pub fn night_schema() -> Value {
    json!({
    "type": "object",
    "properties": {
        "mode": {"type": "string", "enum": ["sbg", "solar"]},
        "reserve_soc": {"type": "number"},
        "recheck_minutes": {"type": "number"},
        "grid_charge": {
            "type": "object",
            "properties": {
                "on": {"type": "boolean"},
                "target_soc": {"type": "number"}
            },
            "required": ["on", "target_soc"]
        },
        "confidence": {"type": "number"},
        "reason": {"type": "string"}
    },
        "required": ["mode", "reserve_soc", "recheck_minutes", "grid_charge", "confidence", "reason"]
    })
}

const DARK_RADIATION: f64 = 1.0;
const DARK_RAIN: f64 = 70.0;

fn day_line(day: &RecentDayRow) -> String {
    let refill = if let Some(full_at) = &day.full_at {
        format!("full again by {full_at}")
    } else if let Some(max_soc) = day.max_soc {
        format!("only reached {}", n(Some(max_soc), "%", 0))
    } else {
        "refill not recorded".to_string()
    };
    let start = match day.morning_low_soc {
        Some(soc) => format!("battery started the morning at {}", n(Some(soc), "%", 0)),
        None => "morning start not recorded".to_string(),
    };
    format!(
        "{}: {} radiation, {} cloud, {} rain chance → {}, {}",
        day.date,
        n(day.radiation_kwh_m2, " kWh/m²", 1),
        n(day.cloud_pct, "%", 0),
        n(day.rain_prob_pct, "%", 0),
        start,
        refill
    )
}

fn refill_section(refill: Option<&RefillSummary>) -> String {
    let Some(refill) = refill else {
        return "No recorded refills yet.".to_string();
    };
    let latest = refill.latest_full_at.as_deref().map(|at| format!(", at the latest by {at}")).unwrap_or_default();
    let lowest = refill
        .lowest_start_filled
        .map(|soc| format!(" The lowest morning start that still filled was {}.", n(Some(soc), "%", 0)))
        .unwrap_or_default();
    let darkest = refill
        .darkest_full
        .as_ref()
        .map(|day| format!("\n- Darkest day that still filled: {}.", day_line(day)))
        .unwrap_or_default();
    let wettest = match (&refill.wettest_full, &refill.darkest_full) {
        (Some(wettest), Some(darkest)) if wettest.date != darkest.date => format!("\n- Rainiest-forecast day that still filled: {}.", day_line(wettest)),
        (Some(wettest), None) => format!("\n- Rainiest-forecast day that still filled: {}.", day_line(wettest)),
        _ => String::new(),
    };
    format!(
        "The battery was full again on {} of the last {} recorded days{}.{}{}{}",
        refill.full_days, refill.days, latest, lowest, darkest, wettest
    )
}

fn weather_section(weather: Option<&WeatherBrief>, coming_day: &str) -> String {
    let Some(weather) = weather else {
        return format!(
            "Forecast unavailable right now, so {coming_day}'s sun is uncertain: lean on the recent nights below, and keep a few % more only if they show refills were tight."
        );
    };
    let next_line = match &weather.next_day {
        Some(next) => {
            let pv = weather
                .expected_pv_kwh_next_day
                .map(|kwh| format!(" About {} of solar expected.", n(Some(kwh), " kWh", 1)))
                .unwrap_or_default();
            format!(
                "{} ({}): {} radiation (last 7 days averaged {}), {} sunshine, {} daytime cloud, {} rain chance.{}",
                next.relative,
                next.date,
                n(next.radiation_kwh_m2, " kWh/m²", 1),
                n(weather.recent_avg_radiation_kwh_m2, " kWh/m²", 1),
                n(next.sunshine_h, " h", 1),
                n(next.cloud_pct, "%", 0),
                n(next.rain_prob_pct, "%", 0),
                pv
            )
        }
        None => format!("No forecast for {coming_day}."),
    };
    format!(
        r#"The sun that will next charge the battery — {next_line}

Refill evidence (what the sun actually did on recent days):
{refill}
{recent}

Tonight's forecast low: {tonight} vs {recent_nights} average over the last week's nights. Below about 20°C nobody runs fans or AC, so a degree up or down changes nothing; above that, warmer nights than recent ones mean more fan/AC load than the learned routine."#,
        refill = refill_section(weather.refill.as_ref()),
        recent = lines(&weather.recent_days, |day| format!("- {}", day_line(day)), "- (no recent days recorded yet)"),
        tonight = n(weather.tonight_min_temp_c, "°C", 1),
        recent_nights = n(weather.recent_nights_min_temp_c, "°C", 1),
    )
}

fn outage_section(outages: &[OutageRow]) -> String {
    if outages.is_empty() {
        return "- none recorded".to_string();
    }
    lines(
        outages,
        |outage| {
            if outage.before_sun_hours > 0.0 {
                format!(
                    "- {}, {}: {} of it between midnight and the sun taking over → a {} reserve would have carried it.",
                    outage.when,
                    n(Some(outage.minutes), " min", 0),
                    n(Some(outage.before_sun_hours), " h", 1),
                    n(outage.reserve_to_cover, "%", 0)
                )
            } else {
                format!(
                    "- {}, {}: before midnight or in daylight, when the battery is still high or the sun carries the house; the reserve isn't needed for it.",
                    outage.when,
                    n(Some(outage.minutes), " min", 0)
                )
            }
        },
        "- none recorded",
    )
}

fn longest_outage_section(input: &NightInput) -> String {
    let days = input.outage_window_days;
    match &input.longest_outage {
        Some(outage) => format!(
            "The longest outage between midnight and the sun in the last {days} days: {}, {}, {} of it in those hours → a {} reserve would have carried it.",
            outage.when,
            n(Some(outage.minutes), " min", 0),
            n(Some(outage.before_sun_hours), " h", 1),
            n(outage.reserve_to_cover, "%", 0)
        ),
        None => format!("No outage between midnight and the sun in the last {days} days."),
    }
}

fn refill_check_section(check: Option<&RefillCheck>, coming_day: &str) -> String {
    let Some(check) = check else {
        return format!(
            "The code has no refill estimate for {coming_day} (no forecast or panel size), so it does not check the reserve against one."
        );
    };
    let rain = check
        .rain_prob_pct
        .map(|pct| format!(", {} rain chance", n(Some(pct), "%", 0)))
        .unwrap_or_default();
    let dark = if check.radiation_kwh_m2 < DARK_RADIATION {
        format!(" This is a dark day (under 1 kWh/m²): forecasts of dark days run high and the panels can give far less than this, so keep the battery rather than spend it.")
    } else if check.dark_day {
        format!(
            " The rain chance is {} or more, so the code also caps tonight's battery use by this refill; with decent radiation that costs you nothing.",
            n(Some(DARK_RAIN), "%", 0)
        )
    } else {
        String::new()
    };
    let verdict = if check.stay_solar {
        " The sun can refill almost nothing, so the code only accepts \"solar\" tonight.".to_string()
    } else {
        format!(
            " The code only accepts a reserve of {} or more.",
            n(Some(check.required_reserve_soc), "%", 0)
        )
    };
    format!(
        "The code checks your answer against its own refill estimate for {coming_day}: {} radiation{rain}, about {} of solar, of which about {} of the battery comes back after the house's daytime load.{dark}{verdict} An answer that breaks it is sent back to you once, then replaced by Solar mode.",
        n(Some(check.radiation_kwh_m2), " kWh/m²", 1),
        n(Some(check.expected_pv_kwh), " kWh", 1),
        n(Some(check.refill_soc_points), "%", 0),
    )
}

fn problems_section(problems: &[String]) -> String {
    if problems.is_empty() {
        String::new()
    } else {
        format!(
            "\nYOUR PREVIOUS ANSWER FAILED THE APP'S CHECK. Fix every one of these:\n{}\n",
            problems.iter().map(|problem| format!("- {problem}")).collect::<Vec<_>>().join("\n")
        )
    }
}

fn grid_charge_section(input: &NightInput) -> String {
    let Some(grid) = input.grid_charge.as_ref().filter(|grid| grid.enabled) else {
        return "Grid charging is unavailable (switched off in settings), so answer grid_charge {\"on\": false, \"target_soc\": 0}.".to_string();
    };
    let cap = grid.max_target_soc;
    let rate = format!(
        "{} ({})",
        n(Some(grid.rate_pct_per_hour), "% an hour", 1),
        if grid.rate_measured { "measured on the battery" } else { "the default for the charger setting" }
    );
    let intro = format!(
        "Grid charging is only for a very critical situation; the sun is always the main source. It is allowed only when all of these hold: the battery is below the critical reserve (the outage reserve, the SOC that rides out the longest outage between midnight and the sun without going under the floor), the sun can't fix it in time, the grid is on, and it is not peak time unless the battery is within 5 points of the floor. It is never for {}'s refill and never for saving money. It charges at about {} and never above {}.",
        input.coming_day,
        rate,
        n(Some(cap), "%", 0)
    );
    let reserve = match grid.outage_reserve_soc {
        None => "No outage was recorded, so there is no critical reserve and grid charging is not allowed.".to_string(),
        Some(outage_reserve) => {
            let above = if outage_reserve > cap {
                format!(
                    ", above the {} cap, so a charge aims at {} and then the house just stays in Solar mode; that is not a failure",
                    n(Some(cap), "%", 0),
                    n(Some(grid.required_soc), "%", 0)
                )
            } else {
                String::new()
            };
            format!(
                "The critical reserve is {}{}. The battery is {} now.",
                n(Some(outage_reserve), "%", 0),
                above,
                n(Some(input.soc), "%", 0)
            )
        }
    };
    let sun = match grid.sun_can_fix {
        Some(true) => " The sun left today can lift the battery to the reserve by sunset, so grid charging is not needed.".to_string(),
        Some(false) => " The sun left today can't lift the battery to the reserve by sunset.".to_string(),
        None => String::new(),
    };
    let need = if grid.shortfall_pct > 0.0 {
        let partial = if grid.reachable_soc < grid.required_soc {
            format!(" That is below {}: charging will only get part of the way by the time the sun takes over, but it still helps, so still charge.", n(Some(grid.required_soc), "%", 0))
        } else {
            String::new()
        };
        format!(
            " The target is {}, a shortfall of {}. There are {} until the sun can take over, which lets charging reach about {}.{}",
            n(Some(grid.required_soc), "%", 0),
            n(Some(grid.shortfall_pct), "%", 0),
            n(Some(grid.hours_left), " h", 1),
            n(Some(grid.reachable_soc), "%", 0),
            partial
        )
    } else {
        " There is no shortfall: the battery is at or above the level a grid charge would aim at.".to_string()
    };
    let refill = if grid.refill_reserve_soc > input.soc {
        format!(
            " The refill check for {} wants {}, more than the battery has; that never triggers grid charging. If that is the only gap, answer mode \"solar\" (hold the battery, the grid carries the house) with grid_charge on false.",
            input.coming_day,
            n(Some(grid.refill_reserve_soc), "%", 0)
        )
    } else {
        String::new()
    };
    let grid_on = match grid.grid_on {
        Some(false) => " The grid is off right now; if there is a shortfall still answer on, the controller waits for the grid.".to_string(),
        _ => String::new(),
    };
    let peak = match &grid.peak_window {
        Some(window) => {
            let now = if grid.in_peak_now {
                match &grid.peak_ends_at {
                    Some(ends) => format!(" It is peak time now until {ends}, so with a real shortfall charging waits for the end of the peak window (the code starts it earlier only when the battery is within 5 points of the floor); you may still answer on to mean \"charge once the peak is over\"."),
                    None => " It is peak time now, so with a real shortfall charging waits for the end of the peak window (the code starts it earlier only when the battery is within 5 points of the floor); you may still answer on to mean \"charge once the peak is over\".".to_string(),
                }
            } else {
                String::new()
            };
            format!(" The family avoids grid charging in peak hours ({window}).{now}")
        }
        None => String::new(),
    };
    let charging = if grid.charging_now { " Grid charging is running right now." } else { "" };
    let blocked = if let Some(reason) = &grid.blocked_reason {
        format!(" Charging cannot start now: {reason}.")
    } else if grid.allowed {
        " Charging can start right now.".to_string()
    } else {
        String::new()
    };
    format!(
        "{intro}\n{reserve}{sun}{need}{refill}{grid_on}{peak}{charging}{blocked}\nCharging only happens with the house in \"solar\" mode, so never combine grid_charge.on true with \"sbg\" while the SOC is above your reserve_soc; if the battery is below {} choose \"solar\".",
        n(Some(grid.required_soc), "%", 0)
    )
}

fn part_of_day_section(part: &str, coming_day: &str) -> String {
    match part {
        "early morning" => "It is early morning, not night: the night is nearly over and the coming sun is today's, so only the few hours until it takes over need covering.".to_string(),
        "morning" => "The night is over and today's sun is starting to take over.".to_string(),
        "midday" | "afternoon" => format!("It is still daytime: the whole night is ahead and the coming sun is {coming_day}'s."),
        "evening" => format!("It is the evening: the whole night is ahead and the coming sun is {coming_day}'s."),
        _ => format!("It is night: the coming sun is {coming_day}'s."),
    }
}

fn outage_return_section(cut: Option<&OutageReturnRow>) -> String {
    let Some(cut) = cut else {
        return String::new();
    };
    format!(
        "\n5. Usual outage: the grid was off before morning on {} of the last {} recorded nights, usually {}–{}, and the battery then gives about {}% an hour. So with \"sbg\", reserve_soc must be at least {}% to leave about {}% when the grid returns; the app rejects a lower one. Name this in the reason when it sets the reserve.",
        cut.nights, cut.known_nights, cut.from, cut.until, cut.drain_pct_per_hour, cut.reserve_soc, cut.return_soc
    )
}

fn smart_load_section(smart: &SmartLoadBrief) -> String {
    let state = match smart.currently_on {
        None => "unknown".to_string(),
        Some(true) => "ON (enabled — heavy loads cut)".to_string(),
        Some(false) => "OFF (disabled — everything running)".to_string(),
    };
    let rule = if smart.trigger_amps > 0.0 {
        format!(
            "The controller enables it on its own if the battery drain stays at or above {} for {} minutes; short spikes don't count.",
            n(Some(smart.trigger_amps), " A", 0),
            smart.trigger_minutes
        )
    } else {
        "The controller doesn't enable it at night.".to_string()
    };
    format!("Smart load is currently {state}. {rule} You don't decide it.")
}

fn recent_nights_section(nights: &[NightOutcomeRow]) -> String {
    if nights.is_empty() {
        "No earlier nights recorded yet.".to_string()
    } else {
        lines(
            nights,
            |night| {
                let battery = match &night.battery_from {
                    Some(from) => format!(
                        "on battery {}–{} from {}, evening draw {}, sleeping draw {}",
                        from,
                        night.battery_until.as_deref().unwrap_or("?"),
                        n(night.soc_at_battery_start, "%", 0),
                        n(night.evening_draw_a, " A", 1),
                        n(night.sleep_draw_a, " A", 1)
                    ),
                    None => "not on battery".to_string(),
                };
                let next = if let Some(at) = &night.next_day_full_at {
                    format!("next day full by {at}")
                } else if let Some(soc) = night.next_day_max_soc {
                    format!("next day peaked at {}", n(Some(soc), "%", 0))
                } else {
                    "next day not recorded".to_string()
                };
                format!(
                    "- {}: {}; lowest {}, morning {}; {}.",
                    night.night,
                    battery,
                    n(night.lowest_soc, "%", 0),
                    n(night.morning_soc, "%", 0),
                    next
                )
            },
            "No earlier nights recorded yet.",
        )
    }
}

fn evening_section(input: &NightInput) -> String {
    if !input.before_usual_start {
        return String::new();
    }
    let waiting = match input.sunrise_soc_if_waiting {
        Some(soc) => format!(
            " If you wait until {} and then run on battery for the rest of the night, it still holds about {} at sunrise (the floor is {}%). Whatever that leaves above the reserve you want is battery that goes unused unless you start earlier; if it's at or below that reserve, waiting is right.",
            input.usual_night_start,
            n(Some(soc), "%", 0),
            input.floor_soc
        ),
        None => String::new(),
    };
    format!(
        "It is the evening, before the usual night start at {}.{} You may start the battery early — choose \"sbg\" now — when the battery is high (around 80–90% or more), the projection below shows it can carry the busy evening (usually 10–20 A until bedtime) and then the quiet night (around 4 A) down to a sensible reserve, and {}'s sun looks able to refill it. Look at how recent nights went: if they reached the morning with plenty left and the next day still filled the battery, starting earlier is the better use of it. Otherwise choose \"solar\" and a recheck_minutes that brings you back later this evening; the controller asks again by {} at the latest.\n\n",
        input.usual_night_start,
        waiting,
        input.coming_day,
        input.usual_night_start
    )
}

pub fn build_prompt(input: &NightInput) -> String {
    let usable = (input.soc - input.floor_soc).max(0.0);
    let on_battery = if input.on_battery {
        format!(
            "The house has been running on battery (\"sbg\") since {}.",
            input.on_battery_since.as_deref().unwrap_or("earlier tonight")
        )
    } else {
        "The inverter is currently in \"solar\" mode — the grid powers the house and the battery is kept.".to_string()
    };
    let previous = match &input.previous_plan {
        Some(plan) => format!(
            " Your previous plan tonight: a {}% reserve, because \"{}\". Keep that reserve unless a fact below has really changed (a new outage, a clearly different forecast, the load running well above or below the routine); don't move it by a few % between checks.",
            plan.reserve_soc,
            plan.reason
        ),
        None => String::new(),
    };
    let routine = if input.history_nights > 0 {
        format!(
            "Learned from the last {} recorded night(s):\n- Typical load at this hour: {} (right now it is {}).\n- The house usually goes quiet by: {}.\n- Typical load until the sun takes over:\n{}",
            input.history_nights,
            n(input.typical_load_now_w, " W", 0),
            n(input.load_w, " W", 0),
            input.quiet_by.as_deref().unwrap_or("no clear drop found"),
            lines(
                &input.typical_hourly_load,
                |hour| format!("  {} {} (≈{} from the battery)", hour.hour, n(Some(hour.load_w), " W", 0), n(Some(hour.draw_a), " A", 1)),
                "  (none)"
            )
        )
    } else {
        "No household history recorded yet. Infer the routine from the time and the current load (a household is usually most active in the evening and quieter after bedtime), and prefer a shorter recheck so the measured draw can correct you.".to_string()
    };
    let trajectory_basis = if input.trajectory_basis == "history" {
        "current load for this hour, then the learned routine"
    } else {
        "assuming today's current load all night"
    };
    let max_target = input.grid_charge.as_ref().map(|grid| grid.max_target_soc).unwrap_or(50.0);
    format!(
        r#"Night-plan decision for {month}, latitude {latitude}°. It is {now}. {part} Here "sbg" means the house runs from the battery; "solar" means the grid powers it and the battery is kept.

Instead of an all-or-nothing call, you set a RESERVE: the house runs on battery until the battery reaches reserve_soc, then the controller automatically switches to "solar" (grid) for the rest of the night. It is completely fine if the battery would not last until sunrise — that is what the reserve is for.

The hard floor is {floor}%. Even after the switch to "solar", the inverter itself keeps drawing about {standby} from the battery until the sun is up, so right now the lowest reserve that still keeps the battery at {floor}% by morning is {min_reserve}% — the controller never stops lower than that. Normally the battery is charged only by the sun, and the family wants it back to 100% every day; every % the battery carries tonight is grid power saved. The one exception is grid charging, described below, which you may switch on only in a very critical situation: the battery is below the reserve that carries the house through the longest recent outage and the sun can't fix it in time.

How to choose reserve_soc — go through these in order:
1. Start at {min_reserve}%.
2. Outage backup. The reserve is what carries the house if the grid goes off after the switch to "solar". Size it from the LONGEST outage between midnight and the sun in the last {outage_window} days — not the typical or median one — because the one long night is what empties the battery. {longest} Evening and daytime outages don't need the reserve.
3. Refill check. Go higher than step 2 when {coming_day}'s sun might not bring the battery back to 100% from that level. Cloud % and rain chance on their own are not evidence while the radiation is decent (about 1 kWh/m² or more): then the radiation figure and the recorded refills are, and if recent days with similar or lower radiation still filled from a similar or lower morning start, the refill is not a reason to keep more. When the radiation is very low (under 1 kWh/m²), add reserve: don't lean on recent days that filled under brighter skies, and use the code's estimate. {refill_check}
4. Use the larger of steps 2 and 3, as a whole number.{outage_return}

{on_battery}{previous}{problems}

Battery now:
- SOC: {soc} ({usable} above the floor), capacity {capacity}, {battery_v}.
- Draw: {discharge} ({discharge_source}); load {load}, PV {pv}.
- Sunrise {sunrise}; {hours} until the sun can take over again (including ramp-up).
- Each hour of backup at the typical sleeping load costs about {backup_cost}.

{evening}Household routine:
{routine}

How recent nights went (battery use, draw, and the next day's refill):
{recent_nights}

Projected SOC if the house stays on battery from now ({trajectory_basis} — use these numbers, don't redo the arithmetic):
{trajectory}

Grid outages in the last 7 days:
{outages}

Weather and season:
{weather}

{smart_load}

Grid charging:
{grid_charge}

Decide:
- mode: "sbg" to run on battery now (until reserve_soc), or "solar" to stay in Solar mode for now, with the grid powering the house (e.g. SOC is already at or near the reserve you'd want, or it's better to wait).
- reserve_soc: the SOC at which to switch back to "solar" mode, between {min_reserve} and 95.
- recheck_minutes: when to look again (15–120). Check sooner when the load is changing (family still awake, no history yet) or the battery is close to the reserve; later when things are steady.
- grid_charge: {{"on", "target_soc"}}. Answer on true with target_soc equal to the target given above (up to 5 points more as margin, never above {max_target}) only when every allow condition holds: a critical reserve exists, the battery is below the target, the sun can't fix it in time, the grid is on, charging is not ruled out for tonight, and the house is or will be in "solar" mode. Answer on false with target_soc 0 otherwise: no shortfall, the sun can fix it, no critical reserve, already tried and failed tonight, grid charging unavailable, or only the refill check wants more (then choose "solar"). The code rejects: on true when there is no shortfall, the sun can fix it, there is no critical reserve or it failed tonight; on false when all conditions hold, the grid is on, charging is allowed now and the SOC is under the target; a target_soc above the cap ({max_target}%) or below the target; on true together with "sbg" above the reserve. Put the numbers in the reason (critical reserve, shortfall, rate, hours left, the peak window if it matters).
- reason: one or two short sentences with the numbers that set the reserve: which outage it covers, and whether {coming_day}'s sun can refill from it (compared with a recent day that did). Refer to that day as "{coming_day}". Speak plainly to the homeowner."#,
        month = input.month,
        latitude = input.latitude,
        now = input.now,
        part = part_of_day_section(&input.part_of_day, &input.coming_day),
        outage_return = outage_return_section(input.outage_return.as_ref()),
        floor = input.floor_soc,
        standby = n(Some(input.standby_drain_a), " A", 1),
        min_reserve = input.min_reserve_soc,
        outage_window = input.outage_window_days,
        longest = longest_outage_section(input),
        coming_day = input.coming_day,
        refill_check = refill_check_section(input.refill_check.as_ref(), &input.coming_day),
        on_battery = on_battery,
        previous = previous,
        problems = problems_section(&input.problems),
        soc = n(Some(input.soc), "%", 0),
        usable = n(Some(usable), "%", 0),
        capacity = n(Some(input.rated_capacity_ah), " Ah", 0),
        battery_v = n(input.battery_v, " V", 1),
        discharge = n(Some(input.discharge_a), " A", 1),
        discharge_source = if input.discharge_measured { "measured from the battery" } else { "estimated from the house load" },
        load = n(input.load_w, " W", 0),
        pv = n(input.pv_w, " W", 0),
        sunrise = input.sunrise,
        hours = n(Some(input.hours_until_sunrise), " h", 1),
        backup_cost = n(input.soc_per_backup_hour, "% SOC", 1),
        evening = evening_section(input),
        routine = routine,
        recent_nights = recent_nights_section(&input.recent_nights),
        trajectory_basis = trajectory_basis,
        trajectory = lines(&input.trajectory, |point| format!("  {} {}", point.time, n(Some(point.soc), "%", 0)), "  (not available)"),
        outages = outage_section(&input.outages),
        weather = weather_section(input.weather.as_ref(), &input.coming_day),
        smart_load = smart_load_section(&input.smart_load),
        grid_charge = grid_charge_section(input),
        max_target = max_target,
    )
}

pub async fn run(input: &NightInput, keys: &[(&str, String)]) -> Result<NightPlan, AgentError> {
    let request = StructuredRequest {
        schema: night_schema(),
        prompt: build_prompt(input),
        instructions: None,
    };
    let (mut value, model) = generate_structured(request, keys, false, false).await?;
    if let Some(object) = value.as_object_mut() {
        object.insert("model".to_string(), json!(model));
    }
    serde_json::from_value(value).map_err(AgentError::Json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::agent::{GridChargeBrief, HourLoadRow};
    use crate::ai::llm::strict;

    fn input() -> NightInput {
        NightInput {
            month: "December".into(),
            latitude: 31.5,
            now: "Wed 09 Dec 2026, 20:03".into(),
            on_battery: false,
            on_battery_since: None,
            previous_plan: None,
            soc: 84.0,
            rated_capacity_ah: 100.0,
            battery_v: Some(26.5),
            floor_soc: 20.0,
            min_reserve_soc: 26.0,
            standby_drain_a: 1.0,
            load_w: Some(400.0),
            pv_w: Some(0.0),
            discharge_a: 8.0,
            discharge_measured: true,
            sunrise: "07:05".into(),
            hours_until_sunrise: 11.0,
            history_nights: 0,
            typical_load_now_w: None,
            typical_hourly_load: Vec::<HourLoadRow>::new(),
            quiet_by: None,
            trajectory: Vec::new(),
            trajectory_basis: "current".into(),
            soc_per_backup_hour: Some(4.2),
            outages: Vec::new(),
            outage_window_days: 14,
            longest_outage: Some(OutageRow {
                when: "Tue 08 Dec, 23:03".into(),
                minutes: 427.0,
                before_sun_hours: 6.2,
                reserve_to_cover: Some(52.0),
            }),
            refill_check: Some(RefillCheck {
                radiation_kwh_m2: 0.8,
                rain_prob_pct: Some(80.0),
                expected_pv_kwh: 1.8,
                refill_soc_points: 6.0,
                dark_day: true,
                required_reserve_soc: 89.0,
                stay_solar: false,
            }),
            problems: Vec::new(),
            weather: None,
            smart_load: SmartLoadBrief { currently_on: Some(false), trigger_amps: 0.0, trigger_minutes: 0 },
            usual_night_start: "21:00".into(),
            before_usual_start: false,
            sunrise_soc_if_waiting: None,
            recent_nights: Vec::new(),
            grid_charge: None,
            coming_day: "tomorrow".into(),
            part_of_day: "evening".into(),
            outage_return: None,
        }
    }

    #[test]
    fn the_prompt_fits_the_part_of_day_and_states_the_usual_outage() {
        let evening = build_prompt(&input());
        assert!(evening.contains("the whole night is ahead and the coming sun is tomorrow's"));
        assert!(!evening.contains("Usual outage"));

        let mut early = input();
        early.part_of_day = "early morning".into();
        early.coming_day = "today".into();
        early.outage_return = Some(OutageReturnRow {
            from: "00:00".into(),
            until: "06:00".into(),
            nights: 12,
            known_nights: 14,
            drain_pct_per_hour: 4.0,
            return_soc: 30.0,
            reserve_soc: 34.0,
        });
        let prompt = build_prompt(&early);
        assert!(prompt.contains("early morning, not night: the night is nearly over and the coming sun is today's"));
        assert!(prompt.contains("usually 00:00–06:00"));
        assert!(prompt.contains("must be at least 34% to leave about 30%"));
    }

    fn charge() -> GridChargeBrief {
        GridChargeBrief {
            enabled: true,
            allowed: true,
            blocked_reason: None,
            charging_now: false,
            grid_on: Some(true),
            required_soc: 50.0,
            outage_reserve_soc: Some(52.0),
            refill_reserve_soc: 40.0,
            shortfall_pct: 10.0,
            rate_pct_per_hour: 15.0,
            rate_measured: false,
            hours_left: 9.5,
            reachable_soc: 50.0,
            max_target_soc: 50.0,
            sun_can_fix: None,
            peak_window: None,
            in_peak_now: false,
            peak_ends_at: None,
            failed_tonight: false,
        }
    }

    fn low() -> NightInput {
        let mut i = input();
        i.soc = 40.0;
        i
    }

    #[test]
    fn the_prompt_sizes_the_outage_reserve_from_the_longest_outage() {
        let prompt = build_prompt(&input());
        assert!(prompt.contains("LONGEST outage between midnight and the sun in the last 14 days"));
        assert!(prompt.contains("Tue 08 Dec, 23:03, 427 min, 6.2 h"));
        assert!(!prompt.contains("single rare very long one"));
    }

    #[test]
    fn low_radiation_adds_reserve_and_the_prompt_shows_the_codes_refill_check() {
        let prompt = build_prompt(&input());
        assert!(prompt.contains("very low (under 1 kWh/m²), add reserve"));
        assert!(prompt.contains("0.8 kWh/m² radiation, 80% rain chance, about 1.8 kWh of solar, of which about 6% of the battery"));
        assert!(prompt.contains("only accepts a reserve of 89% or more"));
        assert!(prompt.contains("dark day"));
    }

    #[test]
    fn rain_on_its_own_is_not_evidence_while_the_radiation_is_decent() {
        let prompt = build_prompt(&input());
        assert!(prompt.contains("Cloud % and rain chance on their own are not evidence while the radiation is decent"));
    }

    #[test]
    fn a_day_with_next_to_no_refill_says_the_code_only_accepts_solar() {
        let mut i = input();
        let mut refill = i.refill_check.clone().unwrap();
        refill.refill_soc_points = 0.0;
        refill.stay_solar = true;
        i.refill_check = Some(refill);
        let prompt = build_prompt(&i);
        assert!(prompt.contains("code only accepts \"solar\" tonight"));
    }

    #[test]
    fn the_problems_from_the_last_answer_are_sent_back() {
        let mut i = input();
        i.problems = vec!["A 35% reserve can't be back to 95% by sunset.".into()];
        let prompt = build_prompt(&i);
        assert!(prompt.contains("YOUR PREVIOUS ANSWER FAILED THE APP'S CHECK"));
        assert!(prompt.contains("- A 35% reserve can't be back"));
        let clean = build_prompt(&input());
        assert!(!clean.contains("PREVIOUS ANSWER FAILED"));
    }

    #[test]
    fn it_still_works_without_a_refill_estimate_or_an_outage() {
        let mut i = input();
        i.refill_check = None;
        i.longest_outage = None;
        i.problems = Vec::new();
        let prompt = build_prompt(&i);
        assert!(prompt.contains("no refill estimate"));
        assert!(prompt.contains("No outage between midnight and the sun in the last 14 days"));
    }

    #[test]
    fn the_schema_requires_grid_charge_with_on_and_target_soc() {
        let schema = night_schema();
        let required = schema["required"].as_array().unwrap();
        assert!(required.iter().any(|v| v == "grid_charge"));
        let g = &schema["properties"]["grid_charge"];
        assert_eq!(g["type"], "object");
        assert_eq!(g["required"], json!(["on", "target_soc"]));
        assert_eq!(g["properties"]["on"]["type"], "boolean");
        assert_eq!(g["properties"]["target_soc"]["type"], "number");
        assert_eq!(schema["properties"]["mode"]["enum"], json!(["sbg", "solar"]));
    }

    #[test]
    fn strict_mode_forbids_extra_keys_on_the_nested_grid_charge_object_and_keeps_everything_required() {
        let strict_schema = strict(&night_schema());
        assert_eq!(strict_schema["additionalProperties"], json!(false));
        assert_eq!(strict_schema["properties"]["grid_charge"]["additionalProperties"], json!(false));
        for object in [&strict_schema, &strict_schema["properties"]["grid_charge"]] {
            let mut required: Vec<String> = object["required"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
            let mut props: Vec<String> = object["properties"].as_object().unwrap().keys().cloned().collect();
            required.sort();
            props.sort();
            assert_eq!(required, props);
        }
        assert!(night_schema()["properties"]["grid_charge"].get("additionalProperties").is_none());
    }

    #[test]
    fn the_prompt_frames_grid_charging_as_critical_only_and_shows_the_numbers() {
        let mut i = low();
        i.grid_charge = Some(charge());
        let prompt = build_prompt(&i);
        assert!(!prompt.to_lowercase().contains("never charged from the grid"));
        assert!(!prompt.contains("Slow grid charging"));
        assert!(!prompt.contains("slow grid charging"));
        assert!(!prompt.contains("about 2% an hour"));
        assert!(prompt.contains("Grid charging:"));
        assert!(prompt.contains("only for a very critical situation; the sun is always the main source"));
        assert!(prompt.contains("It is never for tomorrow's refill"));
        assert!(prompt.contains("about 15.0% an hour (the default for the charger setting) and never above 50%"));
        assert!(prompt.contains("critical reserve is 52%, above the 50% cap, so a charge aims at 50% and then the house just stays in Solar mode; that is not a failure"));
        assert!(prompt.contains("shortfall of 10%"));
        assert!(prompt.contains("9.5 h until the sun can take over"));
        assert!(!prompt.contains("only get part of the way"));
        assert!(prompt.contains("- grid_charge: "));
        assert!(prompt.contains("never above 50)"));
        assert!(prompt.contains("a target_soc above the cap (50%)"));
    }

    #[test]
    fn a_measured_rate_is_labelled_as_measured() {
        let mut i = low();
        let mut c = charge();
        c.rate_measured = true;
        i.grid_charge = Some(c);
        assert!(build_prompt(&i).contains("(measured on the battery)"));
    }

    #[test]
    fn it_says_plainly_when_charging_cannot_reach_the_target_in_time() {
        let mut i = low();
        let mut c = charge();
        c.reachable_soc = 45.0;
        i.grid_charge = Some(c);
        let prompt = build_prompt(&i);
        assert!(prompt.contains("below 50%: charging will only get part of the way by the time the sun takes over"));
        assert!(prompt.contains("still charge"));
    }

    #[test]
    fn peak_hours_and_a_blocked_reason_are_mentioned() {
        let mut i = low();
        let mut c = charge();
        c.allowed = false;
        c.blocked_reason = Some("peak hours 18:00–22:00, until 10 PM".into());
        c.peak_window = Some("18:00–22:00".into());
        c.in_peak_now = true;
        c.peak_ends_at = Some("10 PM".into());
        i.grid_charge = Some(c);
        let prompt = build_prompt(&i);
        assert!(prompt.contains("peak hours (18:00–22:00)"));
        assert!(prompt.contains("peak time now until 10 PM"));
        assert!(prompt.contains("within 5 points of the floor"));
        assert!(prompt.contains("charge once the peak is over"));
        assert!(prompt.contains("Charging cannot start now: peak hours 18:00–22:00, until 10 PM."));
    }

    #[test]
    fn a_sunny_day_where_the_sun_can_fix_it_says_grid_charging_is_not_needed() {
        let mut i = low();
        let mut c = charge();
        c.sun_can_fix = Some(true);
        i.grid_charge = Some(c);
        assert!(build_prompt(&i).contains("can lift the battery to the reserve by sunset, so grid charging is not needed"));
        let mut i2 = low();
        let mut c2 = charge();
        c2.sun_can_fix = Some(false);
        i2.grid_charge = Some(c2);
        assert!(build_prompt(&i2).contains("can't lift the battery to the reserve by sunset"));
    }

    #[test]
    fn when_only_the_refill_check_wants_more_hold_in_solar_with_grid_charging_off() {
        let mut i = low();
        let mut c = charge();
        c.shortfall_pct = 0.0;
        c.required_soc = 30.0;
        c.outage_reserve_soc = Some(30.0);
        c.refill_reserve_soc = 60.0;
        i.grid_charge = Some(c);
        let prompt = build_prompt(&i);
        assert!(prompt.contains("no shortfall"));
        assert!(prompt.contains("refill check for tomorrow wants 60%, more than the battery has; that never triggers grid charging"));
        assert!(prompt.contains("answer mode \"solar\" (hold the battery, the grid carries the house) with grid_charge on false"));
        let mut i2 = low();
        i2.grid_charge = Some(charge());
        assert!(!build_prompt(&i2).contains("refill check for tomorrow wants"));
    }

    #[test]
    fn with_no_recorded_outage_there_is_no_critical_reserve_and_no_charging() {
        let mut i = low();
        let mut c = charge();
        c.outage_reserve_soc = None;
        c.required_soc = 0.0;
        c.shortfall_pct = 0.0;
        c.allowed = false;
        i.grid_charge = Some(c);
        let prompt = build_prompt(&i);
        assert!(prompt.contains("No outage was recorded, so there is no critical reserve and grid charging is not allowed"));
    }

    #[test]
    fn a_grid_that_is_off_is_explained() {
        let mut i = low();
        let mut c = charge();
        c.grid_on = Some(false);
        i.grid_charge = Some(c);
        assert!(build_prompt(&i).contains("grid is off right now; if there is a shortfall still answer on"));
    }

    #[test]
    fn without_grid_charge_the_prompt_says_it_is_unavailable() {
        for missing in [None, Some(GridChargeBrief { enabled: false, ..charge() })] {
            let mut i = low();
            i.grid_charge = missing;
            let prompt = build_prompt(&i);
            assert!(prompt.contains("Grid charging is unavailable"));
            assert!(prompt.contains("\"on\": false, \"target_soc\": 0"));
            assert!(!prompt.contains("shortfall of"));
        }
    }

    #[test]
    fn the_problems_about_grid_charge_are_sent_back() {
        let mut i = low();
        i.grid_charge = Some(charge());
        i.problems = vec!["Grid charging can't be off with a 10% shortfall while the grid is on.".into()];
        let prompt = build_prompt(&i);
        assert!(prompt.contains("YOUR PREVIOUS ANSWER FAILED THE APP'S CHECK"));
        assert!(prompt.contains("- Grid charging can't be off"));
    }
}
