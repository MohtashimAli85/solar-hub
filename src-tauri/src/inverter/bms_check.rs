//! Whether the inverter looks like it is talking to the battery's BMS or guessing from voltage.
//! Nothing here reads the link itself; it judges from what the inverter reports.

use serde::Serialize;

use super::local::{AlertEvent, LivePoint};

/// A step in the net battery current at least this big counts as a load change.
const STEP_A: f64 = 15.0;
/// How far apart the readings compared around a step are.
const STEP_WINDOW_MS: i64 = 12_000;
/// A voltage-guessed charge level jumps by this many points when the load changes.
const SOC_SNAP: f64 = 3.0;
const MIN_BATTERY_VOLTS: f64 = 5.0;
/// The same warning this many times looks like a pattern.
const REPEATS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Ok,
    Warn,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Check {
    pub id: &'static str,
    pub title: &'static str,
    pub verdict: Verdict,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BmsCheck {
    pub overall: Verdict,
    pub checks: Vec<Check>,
}

pub fn run(battery_type: Option<&str>, history: &[LivePoint], log: &[AlertEvent]) -> BmsCheck {
    let checks = vec![battery_setting(battery_type), soc_behaviour(history), alert_pattern(log), charge_taper(history)];
    let overall = if checks.iter().any(|check| check.verdict == Verdict::Warn) {
        Verdict::Warn
    } else if checks.iter().any(|check| check.verdict == Verdict::Ok) {
        Verdict::Ok
    } else {
        Verdict::Unknown
    };
    BmsCheck { overall, checks }
}

fn check(id: &'static str, title: &'static str, verdict: Verdict, detail: impl Into<String>) -> Check {
    Check { id, title, verdict, detail: detail.into() }
}

fn battery_setting(battery_type: Option<&str>) -> Check {
    const ID: &str = "battery_type";
    const TITLE: &str = "Battery type on the inverter";
    let Some(label) = battery_type.map(str::trim).filter(|label| !label.is_empty()) else {
        return check(ID, TITLE, Verdict::Unknown, "WatchPower didn't say. Check the inverter's battery type setting yourself: it should be the Pylontech/lithium protocol.");
    };
    let lower = label.to_lowercase();
    if lower.contains("pylon") {
        check(ID, TITLE, Verdict::Ok, format!("Set to \"{label}\", the protocol that makes the inverter listen to the battery."))
    } else if ["agm", "flood", "gel", "user", "lead"].iter().any(|word| lower.contains(word)) {
        check(ID, TITLE, Verdict::Warn, format!("Set to \"{label}\". The inverter ignores the BMS and guesses the charge from voltage. Choose the Pylontech/lithium protocol."))
    } else if ["lithium", "lib", "li-", "weco", "soltaro", "protocol"].iter().any(|word| lower.contains(word)) {
        check(ID, TITLE, Verdict::Warn, format!("Set to \"{label}\". It talks to a BMS, but it isn't named as Pylontech. Make sure it matches your battery."))
    } else {
        check(ID, TITLE, Verdict::Unknown, format!("Set to \"{label}\". This app doesn't know whether that listens to a BMS."))
    }
}

fn usable(point: &&LivePoint) -> bool {
    point.battery_v >= MIN_BATTERY_VOLTS
}

fn net_a(point: &LivePoint) -> f64 {
    point.charge_a - point.discharge_a
}

/// A BMS-driven charge level stays put when the load changes; a voltage-guessed one jumps with the sag.
fn soc_behaviour(history: &[LivePoint]) -> Check {
    const ID: &str = "soc_behaviour";
    const TITLE: &str = "Charge level when the load changes";
    let points: Vec<&LivePoint> = history.iter().filter(usable).collect();
    let mut steps = 0;
    let mut snaps = 0;
    let mut index = 1;
    while index < points.len() {
        let change = net_a(points[index]) - net_a(points[index - 1]);
        if change.abs() >= STEP_A {
            let at = points[index].t;
            let after = points.iter().skip(index).take_while(|point| point.t - at <= STEP_WINDOW_MS).last();
            if let Some(after) = after.filter(|after| after.t - at >= STEP_WINDOW_MS / 2) {
                steps += 1;
                if (after.soc - points[index - 1].soc).abs() >= SOC_SNAP {
                    snaps += 1;
                }
            }
            // One load change is one step, not a run of them.
            index += (STEP_WINDOW_MS / 2_000) as usize;
        } else {
            index += 1;
        }
    }
    if steps == 0 {
        return check(ID, TITLE, Verdict::Unknown, "No load change in the last 30 minutes to judge by. Switch a heavy appliance on and off, then look again.");
    }
    if snaps > 0 {
        check(ID, TITLE, Verdict::Warn, format!("The charge level jumped {SOC_SNAP:.0}+ points within seconds in {snaps} of {steps} load changes. That's how a voltage guess behaves; a BMS reports a steady figure."))
    } else {
        check(ID, TITLE, Verdict::Ok, format!("The charge level stayed steady through {steps} load change{}, as a BMS-reported figure does.", if steps == 1 { "" } else { "s" }))
    }
}

fn alert_pattern(log: &[AlertEvent]) -> Check {
    const ID: &str = "alert_pattern";
    const TITLE: &str = "Warnings since the app started";
    if log.is_empty() {
        return check(ID, TITLE, Verdict::Ok, "The inverter hasn't raised a fault or warning that the live link caught.");
    }
    let (notices, problems): (Vec<&AlertEvent>, Vec<&AlertEvent>) = log.iter().partition(|event| event.alert.benign);
    let mut detail = Vec::new();
    let mut verdict = Verdict::Ok;
    if !notices.is_empty() {
        detail.push(format!(
            "The inverter showed \"{}\" {} time{}{}. That means it is talking to the BMS and the BMS is flagging a charge request, which is a good sign for the link.",
            notices[0].alert.title,
            notices.len(),
            if notices.len() == 1 { "" } else { "s" },
            interval(&notices.iter().map(|event| event.at).collect::<Vec<_>>()).map_or(String::new(), |minutes| format!(", about every {minutes:.0} min"))
        ));
    }
    if !problems.is_empty() {
        let mut worst: Option<(&AlertEvent, Vec<i64>)> = None;
        for event in &problems {
            let times: Vec<i64> = problems.iter().filter(|other| other.alert.title == event.alert.title).map(|other| other.at).collect();
            if worst.as_ref().is_none_or(|(_, best)| times.len() > best.len()) {
                worst = Some((event, times));
            }
        }
        let (event, times) = worst.expect("there are problems");
        let battery = problems.iter().any(|event| event.alert.battery_related);
        if times.len() >= REPEATS {
            verdict = Verdict::Warn;
            let side = if event.alert.battery_related { "It's a battery-side warning, so suspect the link." } else { "The app doesn't know if it's about the battery; match it with the inverter's display." };
            detail.push(format!("\"{}\" came {} times{}. {side}", event.alert.title, times.len(), interval(&times).map_or(String::new(), |minutes| format!(", about every {minutes:.0} min"))));
        } else if battery {
            verdict = Verdict::Warn;
            detail.push("A battery-side fault or warning was seen. Open the alert details.".into());
        } else {
            detail.push(format!("{} other warning{} seen, none repeating or battery-related.", problems.len(), if problems.len() == 1 { "" } else { "s" }));
        }
    }
    check(ID, TITLE, verdict, detail.join(" "))
}

/// The average minutes between events, once there are at least two.
fn interval(times: &[i64]) -> Option<f64> {
    let mut times = times.to_vec();
    times.sort_unstable();
    let gaps: Vec<i64> = times.windows(2).map(|pair| pair[1] - pair[0]).collect();
    (!gaps.is_empty()).then(|| gaps.iter().sum::<i64>() as f64 / gaps.len() as f64 / 60_000.0)
}

/// With a BMS the charge current eases off as the pack fills; without one it keeps pushing until the voltage limit.
fn charge_taper(history: &[LivePoint]) -> Check {
    const ID: &str = "charge_taper";
    const TITLE: &str = "Charging near full";
    let points: Vec<&LivePoint> = history.iter().filter(usable).collect();
    let peak = points.iter().filter(|point| point.charge_a > 0.0).map(|point| point.charge_a).fold(0.0, f64::max);
    let full = points.iter().filter(|point| point.soc >= 95.0 && point.charge_a > 0.0).last();
    let Some(full) = full.filter(|_| peak >= 10.0) else {
        return check(ID, TITLE, Verdict::Unknown, "The battery didn't charge up to full in the last 30 minutes, so there's nothing to judge by.");
    };
    if full.soc >= 100.0 && full.charge_a >= 10.0 {
        check(ID, TITLE, Verdict::Warn, format!("Still charging at {:.0} A at 100%. A BMS tells the inverter to stop.", full.charge_a))
    } else if full.charge_a <= peak * 0.5 {
        check(ID, TITLE, Verdict::Ok, format!("The charge current eased from {peak:.0} A to {:.0} A near full, as a BMS requests.", full.charge_a))
    } else {
        check(ID, TITLE, Verdict::Unknown, format!("Still charging at {:.0} A at {:.0}%. Wait until the battery is full to judge.", full.charge_a, full.soc))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inverter::alerts::decode;

    fn point(t_s: i64, soc: f64, charge: f64, discharge: f64) -> LivePoint {
        LivePoint { t: t_s * 1000, pv_w: 0.0, load_w: 0.0, grid_v: 0.0, grid_on: false, soc, battery_v: 52.0, charge_a: charge, discharge_a: discharge }
    }

    /// Steady at 5 A for a minute, then a 30 A load for a minute; `soc_after` is the charge level seen during the load.
    fn load_change(soc_before: f64, soc_after: f64) -> Vec<LivePoint> {
        (0..60)
            .map(|i| if i < 30 { point(i * 2, soc_before, 0.0, 5.0) } else { point(i * 2, soc_after, 0.0, 35.0) })
            .collect()
    }

    fn event(at_min: i64, code_warning: usize) -> AlertEvent {
        let alert = decode(0, &[code_warning]).remove(0);
        AlertEvent { at: at_min * 60_000, last_seen: at_min * 60_000, alert, raw: None }
    }

    #[test]
    fn a_steady_charge_level_through_a_load_change_is_ok() {
        assert_eq!(soc_behaviour(&load_change(80.0, 80.0)).verdict, Verdict::Ok);
    }

    #[test]
    fn a_charge_level_that_snaps_with_the_load_is_flagged() {
        assert_eq!(soc_behaviour(&load_change(80.0, 74.0)).verdict, Verdict::Warn);
    }

    #[test]
    fn without_a_load_change_it_cant_tell() {
        let calm: Vec<LivePoint> = (0..60).map(|i| point(i * 2, 80.0, 0.0, 5.0)).collect();
        assert_eq!(soc_behaviour(&calm).verdict, Verdict::Unknown);
    }

    #[test]
    fn lead_acid_and_user_settings_mean_no_bms() {
        assert_eq!(battery_setting(Some("User-defined")).verdict, Verdict::Warn);
        assert_eq!(battery_setting(Some("Pylontech battery")).verdict, Verdict::Ok);
        assert_eq!(battery_setting(None).verdict, Verdict::Unknown);
    }

    #[test]
    fn a_repeating_warning_is_a_pattern_with_its_interval() {
        let log = vec![event(0, 40), event(10, 40), event(20, 40)];
        let found = alert_pattern(&log);
        assert_eq!(found.verdict, Verdict::Warn);
        assert!(found.detail.contains("every 10 min"), "{}", found.detail);
    }

    #[test]
    fn the_code_70_notice_counts_in_the_links_favour() {
        let log = vec![event(0, 8), event(10, 8), event(20, 8)];
        let found = alert_pattern(&log);
        assert_eq!(found.verdict, Verdict::Ok);
        assert!(found.detail.contains("good sign"), "{}", found.detail);
    }

    #[test]
    fn charging_hard_at_100_percent_is_flagged_and_a_taper_is_ok() {
        let hard = vec![point(0, 90.0, 30.0, 0.0), point(2, 100.0, 25.0, 0.0)];
        assert_eq!(charge_taper(&hard).verdict, Verdict::Warn);
        let taper = vec![point(0, 90.0, 30.0, 0.0), point(2, 98.0, 8.0, 0.0)];
        assert_eq!(charge_taper(&taper).verdict, Verdict::Ok);
    }

    #[test]
    fn the_overall_verdict_is_the_worst_one() {
        let found = run(Some("User-defined"), &[], &[]);
        assert_eq!(found.overall, Verdict::Warn);
        assert_eq!(found.checks.len(), 4);
    }
}
