use serde_json::{json, Value};

use crate::ai::llm::{generate_structured, StructuredRequest};
use crate::automation::agent::{AgentError, LoadsAiInput, LoadsDecision};

use super::prompt::n;

pub fn loads_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "running": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {"load": {"type": "string", "enum": ["water", "geyser", "hotplate", "scooter"]}, "watts": {"type": "number"}, "since": {"type": "string"}},
                    "required": ["load", "watts", "since"]
                }
            },
            "others": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {"name": {"type": "string"}, "watts": {"type": "number"}},
                    "required": ["name", "watts"]
                }
            },
            "sure": {"type": "boolean"},
            "question": {"type": "string"},
            "plan": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {"load": {"type": "string", "enum": ["water", "geyser", "hotplate", "scooter"]}, "start": {"type": "string"}, "end": {"type": "string"}, "watts": {"type": "number"}},
                    "required": ["load", "start", "end", "watts"]
                }
            },
            "scooter_first": {"type": "boolean"},
            "notes": {
                "type": "object",
                "properties": {
                    "water": {"type": "string"},
                    "geyser": {"type": "string"},
                    "hotplate": {"type": "string"},
                    "scooter": {"type": "string"}
                },
                "required": ["water", "geyser", "hotplate", "scooter"]
            },
            "recheck_minutes": {"type": "number"},
            "reason": {"type": "string"}
        },
        "required": ["running", "others", "sure", "question", "plan", "scooter_first", "notes", "recheck_minutes", "reason"]
    })
}

fn readings(rows: &[crate::automation::agent::LoadsReading]) -> String {
    rows.iter()
        .map(|row| {
            format!(
                "  {}  load {}  solar {}  battery {}",
                row.time,
                pad_left(n(row.load_w, " W", 0), 7),
                pad_left(n(row.pv_w, " W", 0), 7),
                n(row.soc, "%", 0)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn pad_left(text: String, width: usize) -> String {
    if text.chars().count() >= width {
        text
    } else {
        format!("{:>width$}", text, width = width)
    }
}

fn hours(rows: &[crate::automation::agent::LoadsHour]) -> String {
    if rows.is_empty() {
        return "  (no more sun today)".to_string();
    }
    rows.iter()
        .map(|row| {
            let spare = (row.sun_w - row.house_w).max(0.0);
            format!(
                "  {}  panels {}  house {}  spare for the loads {}",
                row.time,
                pad_left(n(Some(row.sun_w), " W", 0), 7),
                pad_left(n(Some(row.house_w), " W", 0), 6),
                n(Some(spare), " W", 0)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn days(rows: &[crate::automation::agent::EvDayRow]) -> String {
    if rows.is_empty() {
        return "- Forecast unavailable.".to_string();
    }
    rows.iter()
        .map(|day| {
            let cooking = if day.cooking_day { ", a cooking day" } else { "" };
            format!(
                "- {} ({}){}: {} cloud, {} rain chance → about {} of solar, {} left for the scooter and geyser",
                day.relative,
                day.date,
                cooking,
                n(day.cloud_pct, "%", 0),
                n(day.rain_prob_pct, "%", 0),
                n(day.expected_pv_kwh, " kWh", 1),
                n(day.expected_spare_kwh, " kWh", 1)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn room(input: &LoadsAiInput) -> String {
    match (input.load_w, Some(input.house_usual_w)) {
        (Some(load_w), Some(house_usual_w)) => {
            let most = house_usual_w + (house_usual_w * 0.5).max(400.0);
            let low = ((load_w - most).max(0.0)).round() as i64;
            let high = (load_w + 150.0).round() as i64;
            format!(" So the loads you list as running must add up to between {low} and {high} W.")
        }
        _ => String::new(),
    }
}

fn appliances(input: &LoadsAiInput) -> String {
    let known = input
        .appliances
        .iter()
        .map(|appliance| {
            let minutes = appliance
                .minutes
                .map(|m| format!(" for about {}", n(Some(m), " min", 0)))
                .unwrap_or_default();
            format!("{} about {}{}", appliance.name, n(Some(appliance.watts), " W", 0), minutes)
        })
        .collect::<Vec<_>>()
        .join("; ");
    let on = input
        .others_on
        .iter()
        .map(|item| format!("{} at {} since {}", item.load, n(Some(item.watts), " W", 0), item.since))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "\nAppliances the family has named (not loads; the app knows them by the size of their jump): {}.\nOf those or other appliances, the app believes on now: {}.",
        if known.is_empty() { "none yet".to_string() } else { known },
        if on.is_empty() { "nothing".to_string() } else { on }
    )
}

pub fn build_prompt(input: &LoadsAiInput) -> String {
    let believed = if input.believed.is_empty() {
        "nothing".to_string()
    } else {
        input
            .believed
            .iter()
            .map(|item| format!("{} at {} since {}", item.load, n(Some(item.watts), " W", 0), item.since))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let held = if input.pv_held_back {
        " The battery is full or charging at its limit, so the inverter holds the panels back: live solar shows only what is used, not what the panels could give — trust the forecast below for what's spare.".to_string()
    } else {
        String::new()
    };
    let sky = match input.sky_vs_forecast_pct {
        Some(pct) if (pct - 100.0).abs() >= 15.0 => format!(
            " For the last half hour the panels gave {} of what the forecast expected, so the sky is {} than forecast. The hours below already assume it stays like this; don't plan on the forecast's original numbers, and check again soon in case it changes.",
            n(Some(pct), "%", 0),
            if pct < 100.0 { "darker" } else { "brighter" }
        ),
        _ => String::new(),
    };
    let answers = if input.answers.is_empty() {
        String::new()
    } else {
        format!(
            "\nWhat the family told the app today (true; the latest line for a load wins, until the readings show it changed since):\n{}\n",
            input.answers.iter().map(|answer| format!("- {answer}")).collect::<Vec<_>>().join("\n")
        )
    };
    let previous = input
        .previous
        .as_ref()
        .map(|value| format!("\nYour last decision ({value})\n"))
        .unwrap_or_default();
    let problems = if input.problems.is_empty() {
        String::new()
    } else {
        format!(
            "\nYOUR PREVIOUS ANSWER FAILED THE APP'S CHECKS. Fix every one of these:\n{}\n",
            input.problems.iter().map(|problem| format!("- {problem}")).collect::<Vec<_>>().join("\n")
        )
    };

    format!(
        r#"Solar loads decision. It is {now}, {time}; sunset {sunset}. Times are 24-hour HH:MM.

House battery: {soc} of {battery_kwh}{battery_in}. With no flexible loads the sun would fill it {full_by} and leave it at {sunset_soc} at sunset. The family's rules: the battery is back to 100% before the sun fades (your plan may not end the day lower than the sun alone would), and in the day it never goes below {floor}. The loads only get sun beyond that. So in the day the battery can lend at most about {lend} to the loads, and only if spare sun later puts it back: keep each hour's runs within that hour's spare sun, borrowing little.

Some loads are marked "Required today" below. Those run today whatever the sun: give each its full run even when the spare sun can't carry it, placed in the sunniest hours so the grid has to add as little as possible. While the battery can't lend it and still be full by sunset, the app switches to Solar mode and the grid tops the load up; the battery isn't drained for it. Loads that aren't required still get only spare sun; on a dark day the hotplate waits and they cook on gas.

Now: the house uses {load} and the panels give {pv}. Without the loads below, the house usually uses about {usual} at this hour.{room}{held}{sky}
Readings, last hour about every 5 minutes (oldest first):
{readings}
What the app believes is on: {believed}.{appliances}

The loads, all switched by hand when the app says so:
- water: {water}
- geyser: {geyser}
- hotplate: {hotplate}
- scooter: {scooter}
Order: {priority} The scooter follows the family's rule in its line above: when it says charge today, give it a run (first if the sun is short); when it says no charge is needed, leave it out.

The rest of today (forecast, corrected by the latest readings):
{hours}

Coming days:
{days}
{answers}{previous}{problems}
Answer:
- running: every load on right now, its watts and since when. The house load must equal the usual house plus what you list in running and others (give or take ~150 W). Read the jumps: +1200 W that stayed is the geyser at 1200 W or the hotplate; two loads can change between readings (the motor going off while the geyser comes on shows as about +200 W), and a load already on before the first reading has no jump at all. Don't drop a load the app believes is on unless the readings show it went off, but the app's beliefs can be wrong: if they add up to more than the house is using, leave out what can't be on. Load above the usual house that the geyser, motor and scooter don't explain: first, a jump that matches one of the family's named appliances (within about 20%) is that appliance; list it in others, not running. The hotplate cooks for an hour or more in its hours and holds one level; it can be on even on a day that isn't a cooking day. A jump of about 1000–2200 W that lasts only a few minutes is more likely a kettle, an iron or a heater than the hotplate. Think about what fits the readings; when it isn't the hotplate or a named appliance, list it in others with your best guess and a question mark (e.g. "kettle?"), so the family can tell the app what it really is.
- others: appliances on now that aren't one of the loads, {{name, watts}}, using the family's names; [] when none. They never go in the plan.
- sure: false only when two explanations fit about equally (the geyser at 1200 W or the hotplate at 1200 W). Then question: one short yes/no question naming your best guess, e.g. "Is the geyser on at 1200 W?", and list that guess in running. Otherwise sure: true and question "".
- plan: today's runs, one per load at most: {{load, start, end, watts}}. A load that's on and should stay on starts now ({time}); a load on now but left out of the plan means "switch it off now". Leave out loads that shouldn't run. Never put the geyser in the plan: the app switches it by its own fixed rules (list it in running when it's on). The hotplate runs one level for the whole session; the scooter and the motor at their own watts. Keep each load inside its hours and the battery rules. When the battery is full and the panels are held back, start loads now rather than later.
- scooter_first: true only if the scooter goes ahead of the others today.
- notes: one short line per load (at most about 60 characters) for the family's dashboard saying what to do now or next, with 12-hour times, e.g. "Plug in the scooter until 1:30 PM." or "Not a cooking day." Use "" for a load that's off, and always "" for the geyser.
- recheck_minutes: 20–45, sooner while things are changing.
- reason: one or two sentences on what decided the plan."#,
        now = input.now,
        time = input.time,
        sunset = input.sunset,
        soc = n(Some(input.soc), "%", 0),
        battery_kwh = n(Some(input.battery_kwh), " kWh", 1),
        battery_in = input.battery_w.map(|w| format!(", {} going in", n(Some(w), " W", 0))).unwrap_or_default(),
        full_by = input.full_by_sun_alone.as_ref().map(|value| format!("by {value}")).unwrap_or_else(|| "not at all today".to_string()),
        sunset_soc = n(Some(input.sunset_soc_sun_alone), "%", 0),
        floor = n(Some(input.day_floor_soc), "%", 0),
        lend = n(Some(input.battery_lend_kwh), " kWh", 1),
        load = n(input.load_w, " W", 0),
        pv = n(input.pv_w, " W", 0),
        usual = n(Some(input.house_usual_w), " W", 0),
        room = room(input),
        held = held,
        sky = sky,
        readings = readings(&input.recent),
        believed = believed,
        appliances = appliances(input),
        water = input.water,
        geyser = input.geyser,
        hotplate = input.hotplate,
        scooter = input.scooter,
        priority = input.priority,
        hours = hours(&input.hours),
        days = days(&input.next_days),
        answers = answers,
        previous = previous,
        problems = problems,
    )
}

pub async fn run(input: &LoadsAiInput, keys: &[(&str, String)]) -> Result<LoadsDecision, AgentError> {
    let request = StructuredRequest {
        schema: loads_schema(),
        prompt: build_prompt(input),
        instructions: None,
    };
    let (mut value, model) = generate_structured(request, keys, false, true).await?;
    if let Some(object) = value.as_object_mut() {
        object.insert("model".to_string(), json!(model));
    }
    serde_json::from_value(value).map_err(AgentError::Json)
}
