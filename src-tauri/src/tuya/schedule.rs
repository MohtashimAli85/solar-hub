use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};

/// How long after its start time a plain schedule may still fire, so a
/// short app restart doesn't lose it.
const GRACE_MINUTES: i64 = 15;
/// Used when a device has no rated watts and the rule asks for sun.
const DEFAULT_WATTS: f64 = 500.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    On,
    Off,
}

/// Run only when the sun and battery can carry the device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmartRule {
    /// The battery must be at or above this %.
    pub min_soc: f64,
    /// Also need live solar covering the device, or a forecast that fills the battery.
    #[serde(default)]
    pub require_sun: bool,
    /// "HH:MM". Until then the schedule keeps waiting for good conditions.
    #[serde(default)]
    pub latest_start: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    #[serde(default)]
    pub id: String,
    pub device_id: String,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    /// "HH:MM" in the site's time zone.
    pub time: String,
    /// 0 = Monday … 6 = Sunday. Empty = every day.
    #[serde(default)]
    pub days: Vec<u8>,
    pub action: Action,
    /// For "on": switch off again after this many minutes.
    #[serde(default)]
    pub duration_min: Option<u32>,
    #[serde(default)]
    pub smart: Option<SmartRule>,
    #[serde(default)]
    pub last_run: Option<NaiveDate>,
}

fn enabled_by_default() -> bool {
    true
}

#[derive(Debug, Clone, Default)]
pub struct SolarContext {
    pub soc: Option<f64>,
    pub pv_w: Option<f64>,
    /// The day projection says the battery will be full by sunset.
    pub fills_today: bool,
    /// Some(false) while the grid is off.
    pub grid_on: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    NotDue,
    Fire,
    /// Due, but waiting for better conditions.
    Hold(String),
    /// Due and no longer able to run today.
    Skip(String),
}

pub fn parse_time(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text.trim(), "%H:%M").ok()
}

/// Why a smart "on" can't run right now, or None when it can.
pub fn gate(rule: &SmartRule, watts: Option<f64>, ctx: &SolarContext) -> Option<String> {
    let Some(soc) = ctx.soc else {
        return Some("battery level unknown".into());
    };
    if soc < rule.min_soc {
        return Some(format!("battery {soc:.0}% is below {:.0}%", rule.min_soc));
    }
    if rule.require_sun && !ctx.fills_today {
        let needed = watts.filter(|w| *w > 0.0).unwrap_or(DEFAULT_WATTS);
        let have = ctx.pv_w.unwrap_or(0.0);
        if have < needed {
            return Some(format!("not enough sun: {have:.0} W of the {needed:.0} W needed"));
        }
    }
    None
}

pub fn decide(schedule: &Schedule, now: NaiveDateTime, watts: Option<f64>, ctx: &SolarContext) -> Decision {
    if !schedule.enabled {
        return Decision::NotDue;
    }
    let Some(start) = parse_time(&schedule.time) else {
        return Decision::NotDue;
    };
    let today = now.date();
    if !schedule.days.is_empty() && !schedule.days.contains(&(today.weekday().num_days_from_monday() as u8)) {
        return Decision::NotDue;
    }
    if schedule.last_run == Some(today) {
        return Decision::NotDue;
    }
    let start_at = today.and_time(start);
    if now < start_at {
        return Decision::NotDue;
    }
    let smart = schedule.smart.as_ref().filter(|_| schedule.action == Action::On);
    let end_at = smart
        .and_then(|rule| rule.latest_start.as_deref())
        .and_then(parse_time)
        .map(|time| today.and_time(time))
        .unwrap_or(start_at)
        .max(start_at + Duration::minutes(GRACE_MINUTES));
    let blocked = smart.and_then(|rule| gate(rule, watts, ctx));
    if now > end_at {
        return Decision::Skip(match blocked {
            Some(reason) => format!("skipped, {reason}"),
            None => "missed, the app was not running".into(),
        });
    }
    match blocked {
        Some(reason) => Decision::Hold(reason),
        None => Decision::Fire,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        // 2026-06-01 is a Monday.
        NaiveDate::from_ymd_opt(2026, 6, day).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    fn schedule(action: Action) -> Schedule {
        Schedule {
            id: "s".into(),
            device_id: "d".into(),
            enabled: true,
            time: "11:00".into(),
            days: vec![],
            action,
            duration_min: None,
            smart: None,
            last_run: None,
        }
    }

    fn smart(min_soc: f64, require_sun: bool, latest: Option<&str>) -> Option<SmartRule> {
        Some(SmartRule { min_soc, require_sun, latest_start: latest.map(String::from) })
    }

    #[test]
    fn plain_schedule_fires_in_its_grace_window_only() {
        let s = schedule(Action::On);
        let ctx = SolarContext::default();
        assert_eq!(decide(&s, at(1, 10, 59), None, &ctx), Decision::NotDue);
        assert_eq!(decide(&s, at(1, 11, 0), None, &ctx), Decision::Fire);
        assert_eq!(decide(&s, at(1, 11, 15), None, &ctx), Decision::Fire);
        assert!(matches!(decide(&s, at(1, 11, 16), None, &ctx), Decision::Skip(_)));
    }

    #[test]
    fn respects_days_and_last_run() {
        let mut s = schedule(Action::Off);
        s.days = vec![1]; // Tuesday
        let ctx = SolarContext::default();
        assert_eq!(decide(&s, at(1, 11, 0), None, &ctx), Decision::NotDue);
        assert_eq!(decide(&s, at(2, 11, 0), None, &ctx), Decision::Fire);
        s.last_run = Some(at(2, 11, 0).date());
        assert_eq!(decide(&s, at(2, 11, 1), None, &ctx), Decision::NotDue);
    }

    #[test]
    fn smart_on_waits_for_sun_until_latest_start() {
        let mut s = schedule(Action::On);
        s.smart = smart(40.0, true, Some("14:00"));
        let cloudy = SolarContext { soc: Some(80.0), pv_w: Some(300.0), fills_today: false, ..Default::default() };
        let sunny = SolarContext { soc: Some(80.0), pv_w: Some(2500.0), fills_today: false, ..Default::default() };
        assert!(matches!(decide(&s, at(1, 11, 0), Some(1500.0), &cloudy), Decision::Hold(_)));
        assert_eq!(decide(&s, at(1, 12, 30), Some(1500.0), &sunny), Decision::Fire);
        assert!(matches!(decide(&s, at(1, 14, 1), Some(1500.0), &cloudy), Decision::Skip(_)));
    }

    #[test]
    fn smart_on_needs_battery_and_accepts_a_filling_forecast() {
        let mut s = schedule(Action::On);
        s.smart = smart(50.0, true, None);
        let low = SolarContext { soc: Some(30.0), pv_w: Some(5000.0), fills_today: true, ..Default::default() };
        let unknown = SolarContext::default();
        let fills = SolarContext { soc: Some(60.0), pv_w: Some(0.0), fills_today: true, ..Default::default() };
        assert!(matches!(decide(&s, at(1, 11, 0), Some(1500.0), &low), Decision::Hold(_)));
        assert!(matches!(decide(&s, at(1, 11, 0), Some(1500.0), &unknown), Decision::Hold(_)));
        assert_eq!(decide(&s, at(1, 11, 0), Some(1500.0), &fills), Decision::Fire);
    }

    #[test]
    fn smart_rule_never_blocks_an_off() {
        let mut s = schedule(Action::Off);
        s.smart = smart(90.0, true, None);
        assert_eq!(decide(&s, at(1, 11, 0), None, &SolarContext::default()), Decision::Fire);
    }
}
