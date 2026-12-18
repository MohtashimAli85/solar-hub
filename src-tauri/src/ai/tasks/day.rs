use serde_json::{json, Value};

use crate::ai::llm::{generate_structured, StructuredRequest};
use crate::automation::agent::{AgentError, DayDecision, DayHistoryRow, DayInput, DaySwitchRow, RecentDayRow};

use super::prompt::{lines, n, pad};

pub fn day_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "mode": {"type": "string", "enum": ["sbg", "solar"]},
            "recheck_minutes": {"type": "number"},
            "confidence": {"type": "number"},
            "reason": {"type": "string"}
        },
        "required": ["mode", "recheck_minutes", "confidence", "reason"]
    })
}

fn history_table(rows: &[DayHistoryRow]) -> String {
    if rows.is_empty() {
        return "  (no samples recorded yet)".to_string();
    }
    let header = "  time   PV W  load W  battery A  mode";
    let body = rows
        .iter()
        .map(|row| {
            format!(
                "  {}  {}  {}  {}  {}",
                row.time,
                pad(n(row.pv_w, "", 0), 5),
                pad(n(row.load_w, "", 0), 6),
                pad(n(row.battery_a, "", 1), 9),
                row.mode.as_deref().unwrap_or("?")
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!("{header}\n{body}")
}

fn forecast_section(input: &DayInput) -> String {
    if !input.forecast_available {
        return "Forecast unavailable right now.".to_string();
    }
    if input.forecast.is_empty() {
        return "No forecast hours left before sunset.".to_string();
    }
    input
        .forecast
        .iter()
        .map(|hour| format!("  {} {} radiation, {} cloud", hour.time, n(hour.radiation_w_m2, " W/m²", 0), n(hour.cloud_pct, "%", 0)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn recent_days(days: &[RecentDayRow]) -> String {
    if days.is_empty() {
        "- (no recent days recorded yet)".to_string()
    } else {
        days.iter()
            .map(|day| {
                let outcome = if let Some(full_at) = &day.full_at {
                    format!("battery full by {full_at}")
                } else if let Some(max_soc) = day.max_soc {
                    format!("battery peaked at {}", n(Some(max_soc), "%", 0))
                } else {
                    "not recorded".to_string()
                };
                format!("- {}: {} → {outcome}", day.date, n(day.radiation_kwh_m2, " kWh/m²", 1))
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn battery_outlook(input: &DayInput) -> String {
    let sunset = match input.projected_soc_at_sunset {
        None => "Projection to sunset unavailable.".to_string(),
        Some(projected) => {
            if let Some(full_at) = &input.projected_full_at {
                format!("On pace to be full by {full_at} (about {} at sunset).", n(Some(projected), "%", 0))
            } else {
                format!("About {} by sunset.", n(Some(projected), "%", 0))
            }
        }
    };
    let night = if input.tonight_needs_soc.is_none() {
        String::new()
    } else {
        let left = match input.projected_sunrise_soc {
            None => String::new(),
            Some(soc) => format!(", which would leave about {} at sunrise (the floor is {}%)", n(Some(soc), "%", 0), input.floor_soc),
        };
        format!(" A normal night from {} to sunrise uses about {}{}.", input.usual_night_start, n(input.tonight_needs_soc, "% SOC", 0), left)
    };
    format!("{sunset}{night}")
}

fn switches_section(input: &DayInput) -> String {
    let rows = if input.today_switches.is_empty() {
        "- none yet today".to_string()
    } else {
        input
            .today_switches
            .iter()
            .map(|row: &DaySwitchRow| format!("- {} → {}: {}", row.time, row.mode, row.reason))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let last = match input.minutes_since_last_switch {
        Some(minutes) => format!(" The last switch was {minutes} minutes ago."),
        None => String::new(),
    };
    format!("{rows}\n{} of the 4 allowed switches used today.{last}", input.switches_today)
}

fn load_note(input: &DayInput) -> String {
    match (input.load_w, input.typical_load_now_w) {
        (Some(_), Some(typical)) if input.load_is_unusual => {
            format!(" That is well above the usual {} for this hour — probably a temporary big load such as an EV or the oven.", n(Some(typical), " W", 0))
        }
        (Some(_), Some(typical)) => format!(" (Usual for this hour: {}.)", n(Some(typical), " W", 0)),
        _ => String::new(),
    }
}

pub fn build_prompt(input: &DayInput) -> String {
    format!(
        r#"Daytime decision. It is {now}; sunset {sunset}, {hours_left} of sun left. The inverter is on {current_mode} mode. Choose "sbg" to stay on the battery-first mode or "solar" for Solar mode (solar, then grid, then battery).

The controller's fixed rules did not settle this one: the sky has been {sky} for {dim_minutes} minutes and the forecast is not clear-cut. "grey" means some sun but the battery is draining; "dark" means almost no sun and the battery is draining.

Now:
- Battery {soc} of {capacity}, {voltage}, current {current} (positive charging, negative draining).
- PV {pv}, house load {load}.{load_note}
- Smart load: {smart_load}.

Last 90 minutes, oldest first (a short drain that recovers is a panel ramp-up, not a dark sky):
{history}

Forecast until sunset:
{forecast}

How recent days went (radiation → how the battery charged):
{recent_days}

Battery outlook (use these numbers, don't redo the arithmetic):
{outlook}

Today's switches:
{switches}

Decide:
- mode: "sbg" unless the sun is really gone for long enough, or the battery won't hold what tonight needs and the day won't refill it. A ramp-up drain, a cloud that the forecast says clears, or a comfortable battery means "sbg".
- recheck_minutes: when to look again (15–60). Sooner when the sky is changing, later when it is settled.
- confidence: 0 to 1.
- reason: one or two plain sentences naming the actual factors, e.g. "Dark for 40 minutes and no sun forecast until 15:00". Say "Solar mode", never "grid mode"."#,
        now = input.now,
        sunset = input.sunset,
        hours_left = n(Some(input.hours_of_sun_left), " h", 1),
        current_mode = input.current_mode,
        sky = input.sky,
        dim_minutes = input.dim_minutes,
        soc = n(Some(input.soc), "%", 0),
        capacity = n(Some(input.rated_capacity_ah), " Ah", 0),
        voltage = n(input.battery_v, " V", 1),
        current = n(input.battery_a, " A", 1),
        pv = n(input.pv_w, " W", 0),
        load = n(input.load_w, " W", 0),
        load_note = load_note(input),
        smart_load = match input.smart_load_on {
            None => "unknown",
            Some(true) => "ON (heavy loads cut)",
            Some(false) => "OFF",
        },
        history = history_table(&input.last_90_min),
        forecast = forecast_section(input),
        recent_days = recent_days(&input.recent_days),
        outlook = battery_outlook(input),
        switches = switches_section(input),
    )
}

pub async fn run(input: &DayInput, keys: &[(&str, String)]) -> Result<DayDecision, AgentError> {
    let request = StructuredRequest {
        schema: day_schema(),
        prompt: build_prompt(input),
        instructions: None,
    };
    let (mut value, model) = generate_structured(request, keys, false, false).await?;
    if let Some(object) = value.as_object_mut() {
        object.insert("model".to_string(), json!(model));
    }
    serde_json::from_value(value).map_err(AgentError::Json)
}
