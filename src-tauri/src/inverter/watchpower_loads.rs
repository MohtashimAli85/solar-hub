//! Loads a family plans around a WatchPower inverter's spare sun. They are
//! advice only: Solar Hub never switches anything, and every load is kept
//! per inverter.

use std::collections::HashMap;

use chrono::{Duration, NaiveDate, NaiveDateTime, Timelike};
use serde::{Deserialize, Serialize};

use crate::automation::loads::SunHour;
use crate::notifications::Importance;

pub const MIN_WATTS: f64 = 10.0;
pub const MAX_WATTS: f64 = 10_000.0;
pub const MIN_MINUTES: f64 = 5.0;
pub const MAX_MINUTES: f64 = 600.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoadKind {
    Water,
    Geyser,
    Ev,
    Hotplate,
}

impl LoadKind {
    pub const ALL: [LoadKind; 4] = [LoadKind::Water, LoadKind::Geyser, LoadKind::Ev, LoadKind::Hotplate];

    pub fn label(self) -> &'static str {
        match self {
            LoadKind::Water => "Water tank",
            LoadKind::Geyser => "Geyser",
            LoadKind::Ev => "Scooter",
            LoadKind::Hotplate => "Hotplate",
        }
    }

    pub fn importance(self) -> Importance {
        match self {
            LoadKind::Hotplate => Importance::Info,
            _ => Importance::Action,
        }
    }

    fn chore(self) -> &'static str {
        match self {
            LoadKind::Water => "turn on the motor",
            LoadKind::Geyser => "turn on the geyser",
            LoadKind::Ev => "plug in the scooter",
            LoadKind::Hotplate => "start cooking",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchLoad {
    pub kind: LoadKind,
    pub watts: f64,
    pub minutes: f64,
    #[serde(default = "on")]
    pub enabled: bool,
}

fn on() -> bool {
    true
}

impl WatchLoad {
    pub fn check(&self) -> Result<(), String> {
        if !(MIN_WATTS..=MAX_WATTS).contains(&self.watts) {
            return Err("Its power should be between 10 and 10,000 W.".into());
        }
        if !(MIN_MINUTES..=MAX_MINUTES).contains(&self.minutes) {
            return Err("Its run time should be between 5 and 600 minutes.".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkKind {
    Done,
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub date: NaiveDate,
    pub kind: MarkKind,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoadsBook {
    pub loads: HashMap<String, Vec<WatchLoad>>,
    pub marks: HashMap<String, HashMap<LoadKind, Mark>>,
    pub reminded: HashMap<String, HashMap<LoadKind, NaiveDate>>,
}

impl LoadsBook {
    pub fn loads_of(&self, sn: &str) -> Vec<WatchLoad> {
        let mut loads = self.loads.get(sn).cloned().unwrap_or_default();
        loads.sort_by_key(|load| LoadKind::ALL.iter().position(|kind| *kind == load.kind));
        loads
    }

    pub fn save_load(&mut self, sn: &str, load: WatchLoad) -> Result<(), String> {
        load.check()?;
        let loads = self.loads.entry(sn.to_string()).or_default();
        match loads.iter_mut().find(|existing| existing.kind == load.kind) {
            Some(existing) => *existing = load,
            None => loads.push(load),
        }
        Ok(())
    }

    pub fn remove_load(&mut self, sn: &str, kind: LoadKind) {
        if let Some(loads) = self.loads.get_mut(sn) {
            loads.retain(|load| load.kind != kind);
            if loads.is_empty() {
                self.loads.remove(sn);
            }
        }
        if let Some(marks) = self.marks.get_mut(sn) {
            marks.remove(&kind);
        }
        if let Some(reminded) = self.reminded.get_mut(sn) {
            reminded.remove(&kind);
        }
    }

    pub fn set_mark(&mut self, sn: &str, kind: LoadKind, mark: Option<MarkKind>, today: NaiveDate) -> Result<(), String> {
        if !self.loads.get(sn).is_some_and(|loads| loads.iter().any(|load| load.kind == kind)) {
            return Err("That load isn't on this inverter.".into());
        }
        let marks = self.marks.entry(sn.to_string()).or_default();
        match mark {
            Some(kind_of_mark) => marks.insert(kind, Mark { date: today, kind: kind_of_mark }),
            None => marks.remove(&kind),
        };
        Ok(())
    }

    pub fn mark_today(&self, sn: &str, kind: LoadKind, today: NaiveDate) -> Option<MarkKind> {
        self.marks.get(sn)?.get(&kind).filter(|mark| mark.date == today).map(|mark| mark.kind)
    }

    pub fn reminded_today(&self, sn: &str, kind: LoadKind, today: NaiveDate) -> bool {
        self.reminded.get(sn).and_then(|reminded| reminded.get(&kind)).is_some_and(|date| *date == today)
    }

    pub fn note_reminded(&mut self, sn: &str, kind: LoadKind, today: NaiveDate) {
        self.reminded.entry(sn.to_string()).or_default().insert(kind, today);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Ready,
    Waiting,
    Done,
    Skipped,
    NoSun,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LoadAdvice {
    pub kind: LoadKind,
    pub watts: f64,
    pub minutes: f64,
    pub enabled: bool,
    pub phase: Phase,
    pub spare_w: Option<f64>,
    pub from: Option<NaiveDateTime>,
    pub until: Option<NaiveDateTime>,
    pub note: String,
}

struct Run {
    from: NaiveDateTime,
    until: NaiveDateTime,
    lowest_spare_w: f64,
}

fn spare(hour: &SunHour) -> f64 {
    (hour.sun_w - hour.house_w - hour.loads_w).max(0.0)
}

fn hour_start(at: NaiveDateTime) -> NaiveDateTime {
    at.date().and_hms_opt(at.hour(), 0, 0).expect("hour")
}

fn hour_end(at: NaiveDateTime) -> NaiveDateTime {
    hour_start(at) + Duration::hours(1)
}

fn runs(hours: &[SunHour], watts: f64) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    let mut previous: Option<&SunHour> = None;
    for hour in hours {
        let spare_w = spare(hour);
        if spare_w < watts {
            previous = None;
            continue;
        }
        let joins = previous.is_some_and(|last| hour_end(last.at) == hour_start(hour.at));
        match runs.last_mut().filter(|_| joins) {
            Some(run) => {
                run.until = hour_end(hour.at);
                run.lowest_spare_w = run.lowest_spare_w.min(spare_w);
            }
            None => runs.push(Run { from: hour.at, until: hour_end(hour.at), lowest_spare_w: spare_w }),
        }
        previous = Some(hour);
    }
    runs
}

pub struct LivePv {
    pub pv_w: Option<f64>,
    pub soc: Option<f64>,
    pub battery_detected: bool,
    pub stale: bool,
}

const FULL_BATTERY_PERCENT: f64 = 98.0;

pub fn apply_live_sun(hours: &mut [SunHour], live: &LivePv, now: NaiveDateTime) {
    if live.stale || !live.battery_detected || live.soc.is_none_or(|soc| soc >= FULL_BATTERY_PERCENT) {
        return;
    }
    let Some(pv_w) = live.pv_w.filter(|watts| watts.is_finite()) else {
        return;
    };
    if let Some(current) = hours.first_mut().filter(|hour| hour.at.hour() == now.hour()) {
        current.sun_w = pv_w.max(0.0).round();
    }
}

pub fn hour_text(at: NaiveDateTime) -> String {
    let hour = at.hour();
    let minute = at.minute();
    let (twelve, suffix) = match hour {
        0 => (12, "AM"),
        12 => (12, "PM"),
        h if h < 12 => (h, "AM"),
        h => (h - 12, "PM"),
    };
    if minute == 0 {
        format!("{twelve} {suffix}")
    } else {
        format!("{twelve}:{minute:02} {suffix}")
    }
}

fn watts_text(watts: f64) -> String {
    let rounded = (watts / 10.0).round() as i64 * 10;
    let digits = rounded.to_string();
    if digits.len() > 3 {
        format!("{},{}", &digits[..digits.len() - 3], &digits[digits.len() - 3..])
    } else {
        digits
    }
}

pub fn advise(load: &WatchLoad, mark: Option<MarkKind>, hours: &[SunHour], now: NaiveDateTime) -> LoadAdvice {
    let spare_w = hours.first().filter(|hour| hour.at.hour() == now.hour()).map(spare);
    let mut advice = LoadAdvice {
        kind: load.kind,
        watts: load.watts,
        minutes: load.minutes,
        enabled: load.enabled,
        phase: Phase::NoSun,
        spare_w,
        from: None,
        until: None,
        note: String::new(),
    };
    match mark {
        Some(MarkKind::Done) => {
            advice.phase = Phase::Done;
            advice.note = "Done for today.".into();
            return advice;
        }
        Some(MarkKind::Skipped) => {
            advice.phase = Phase::Skipped;
            advice.note = "Skipped for today.".into();
            return advice;
        }
        None => {}
    }
    let needed = Duration::minutes(load.minutes.ceil() as i64);
    let fitting: Vec<Run> = runs(hours, load.watts).into_iter().filter(|run| run.until - run.from.max(now) >= needed).collect();
    let current = fitting.iter().find(|run| run.from <= now);
    if let Some(run) = current {
        advice.phase = Phase::Ready;
        advice.from = Some(now);
        advice.until = Some(run.until);
        advice.note = format!(
            "Good time now: about {} W spare, enough until about {}.",
            watts_text(spare_w.unwrap_or(run.lowest_spare_w)),
            hour_text(run.until)
        );
        return advice;
    }
    let best = fitting.iter().filter(|run| run.from > now).max_by(|a, b| {
        (a.until - a.from).cmp(&(b.until - b.from)).then(b.from.cmp(&a.from))
    });
    match best {
        Some(run) => {
            advice.phase = Phase::Waiting;
            advice.from = Some(run.from);
            advice.until = Some(run.until);
            advice.note = format!(
                "Best from {} to {}, with about {} W spare.",
                hour_text(run.from),
                hour_text(run.until),
                watts_text(run.lowest_spare_w)
            );
        }
        None => {
            advice.note = if hours.is_empty() {
                "No sun left today.".into()
            } else {
                format!("Not enough spare sun for {} W today.", watts_text(load.watts))
            };
        }
    }
    advice
}

pub fn advise_all(book: &LoadsBook, sn: &str, hours: &[SunHour], now: NaiveDateTime) -> Vec<LoadAdvice> {
    book.loads_of(sn)
        .iter()
        .map(|load| advise(load, book.mark_today(sn, load.kind, now.date()), hours, now))
        .collect()
}

pub struct Reminder {
    pub kind: LoadKind,
    pub title: String,
    pub body: String,
}

pub fn due_reminders(book: &LoadsBook, sn: &str, inverter: &str, advice: &[LoadAdvice], today: NaiveDate) -> Vec<Reminder> {
    advice
        .iter()
        .filter(|item| item.enabled && item.phase == Phase::Ready && !book.reminded_today(sn, item.kind, today))
        .map(|item| Reminder {
            kind: item.kind,
            title: format!("{} · {inverter}", item.kind.label()),
            body: format!(
                "Good sun: {}. {} Tap Done in Solar Hub once it's finished.",
                item.kind.chore(),
                item.note.replacen("Good time now: ", "", 1)
            ),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 8).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    fn day(sun: &[(u32, f64)], house_w: f64, now: NaiveDateTime) -> Vec<SunHour> {
        sun.iter()
            .filter(|(hour, _)| *hour >= now.hour())
            .map(|(hour, sun_w)| SunHour { at: if *hour == now.hour() { now } else { at(*hour, 0) }, sun_w: *sun_w, house_w, loads_w: 0.0 })
            .collect()
    }

    const CURVE: [(u32, f64); 8] = [(9, 600.0), (10, 1400.0), (11, 2200.0), (12, 2600.0), (13, 2400.0), (14, 1600.0), (15, 800.0), (16, 300.0)];

    fn motor() -> WatchLoad {
        WatchLoad { kind: LoadKind::Water, watts: 750.0, minutes: 30.0, enabled: true }
    }

    #[test]
    fn a_load_waits_for_the_hour_the_sun_covers_it() {
        let now = at(8, 30);
        let mut hours = vec![SunHour { at: now, sun_w: 200.0, house_w: 500.0, loads_w: 0.0 }];
        hours.extend(day(&CURVE, 500.0, now));
        let advice = advise(&motor(), None, &hours, now);
        assert_eq!(advice.phase, Phase::Waiting);
        assert_eq!(advice.from, Some(at(10, 0)));
        assert_eq!(advice.until, Some(at(15, 0)));
        assert!(advice.note.starts_with("Best from 10 AM to 3 PM"));
    }

    #[test]
    fn a_load_is_ready_when_the_current_hour_has_the_spare() {
        let now = at(11, 20);
        let advice = advise(&motor(), None, &day(&CURVE, 500.0, now), now);
        assert_eq!(advice.phase, Phase::Ready);
        assert_eq!(advice.from, Some(now));
        assert_eq!(advice.until, Some(at(15, 0)));
        assert_eq!(advice.spare_w, Some(1700.0));
        assert!(advice.note.contains("about 1,700 W spare") && advice.note.contains("until about 3 PM"));
    }

    #[test]
    fn a_window_too_short_for_the_run_time_is_not_offered() {
        let now = at(14, 50);
        let load = WatchLoad { minutes: 30.0, ..motor() };
        let short = advise(&load, None, &day(&CURVE, 500.0, now), now);
        assert_eq!(short.phase, Phase::NoSun);
        assert!(short.note.contains("Not enough spare sun for 750 W"));
        let fits = advise(&WatchLoad { minutes: 5.0, ..load }, None, &day(&CURVE, 500.0, now), now);
        assert_eq!(fits.phase, Phase::Ready);
    }

    #[test]
    fn the_longest_window_wins_and_a_gap_splits_windows() {
        let now = at(8, 0);
        let curve = [(9, 900.0), (10, 100.0), (11, 1000.0), (12, 1000.0), (13, 1000.0)];
        let advice = advise(&WatchLoad { minutes: 60.0, ..motor() }, None, &day(&curve, 100.0, now), now);
        assert_eq!((advice.from, advice.until), (Some(at(11, 0)), Some(at(14, 0))));
        let tie = [(9, 1000.0), (10, 100.0), (11, 1000.0), (12, 100.0)];
        let advice = advise(&motor(), None, &day(&tie, 100.0, now), now);
        assert_eq!(advice.from, Some(at(9, 0)));
    }

    #[test]
    fn a_heavier_load_needs_more_sun() {
        let now = at(12, 0);
        let geyser = WatchLoad { kind: LoadKind::Geyser, watts: 2000.0, minutes: 60.0, enabled: true };
        let advice = advise(&geyser, None, &day(&CURVE, 500.0, now), now);
        assert_eq!(advice.phase, Phase::Ready);
        assert_eq!(advice.until, Some(at(13, 0)));
        let cloudy: Vec<(u32, f64)> = CURVE.iter().map(|(hour, watts)| (*hour, watts / 3.0)).collect();
        let advice = advise(&geyser, None, &day(&cloudy, 500.0, now), now);
        assert_eq!(advice.phase, Phase::NoSun);
    }

    #[test]
    fn no_sun_hours_says_the_day_is_over() {
        let advice = advise(&motor(), None, &[], at(19, 0));
        assert_eq!((advice.phase, advice.note.as_str()), (Phase::NoSun, "No sun left today."));
    }

    #[test]
    fn live_sun_replaces_the_forecast_only_while_the_battery_is_not_full() {
        let now = at(11, 20);
        let live = |soc: Option<f64>, battery_detected: bool, stale: bool| LivePv { pv_w: Some(300.0), soc, battery_detected, stale };
        let mut hours = day(&CURVE, 500.0, now);
        apply_live_sun(&mut hours, &live(Some(80.0), true, false), now);
        assert_eq!(hours[0].sun_w, 300.0);
        assert_eq!(hours[1].sun_w, 2600.0);
        assert_eq!(advise(&motor(), None, &hours, now).phase, Phase::Waiting);
        for skipped in [live(Some(100.0), true, false), live(None, true, false), live(Some(80.0), false, false), live(Some(80.0), true, true)] {
            let mut hours = day(&CURVE, 500.0, now);
            apply_live_sun(&mut hours, &skipped, now);
            assert_eq!(hours[0].sun_w, 2200.0);
        }
    }

    #[test]
    fn a_mark_settles_the_load_for_the_day() {
        let now = at(11, 0);
        let hours = day(&CURVE, 500.0, now);
        assert_eq!(advise(&motor(), Some(MarkKind::Done), &hours, now).phase, Phase::Done);
        assert_eq!(advise(&motor(), Some(MarkKind::Skipped), &hours, now).phase, Phase::Skipped);
    }

    #[test]
    fn the_book_keeps_loads_per_inverter_and_marks_only_for_today() {
        let mut book = LoadsBook::default();
        book.save_load("A", motor()).unwrap();
        book.save_load("A", WatchLoad { kind: LoadKind::Geyser, watts: 2000.0, minutes: 60.0, enabled: true }).unwrap();
        book.save_load("B", WatchLoad { watts: 900.0, ..motor() }).unwrap();
        assert_eq!(book.loads_of("A").len(), 2);
        assert_eq!(book.loads_of("B")[0].watts, 900.0);
        assert!(book.loads_of("C").is_empty());
        book.save_load("A", WatchLoad { watts: 800.0, ..motor() }).unwrap();
        assert_eq!(book.loads_of("A").len(), 2);
        assert_eq!(book.loads_of("A")[0].watts, 800.0);

        let today = at(9, 0).date();
        book.set_mark("A", LoadKind::Water, Some(MarkKind::Done), today).unwrap();
        assert_eq!(book.mark_today("A", LoadKind::Water, today), Some(MarkKind::Done));
        assert_eq!(book.mark_today("B", LoadKind::Water, today), None);
        assert_eq!(book.mark_today("A", LoadKind::Water, today + Duration::days(1)), None);
        assert!(book.set_mark("A", LoadKind::Hotplate, Some(MarkKind::Done), today).is_err());
        book.set_mark("A", LoadKind::Water, None, today).unwrap();
        assert_eq!(book.mark_today("A", LoadKind::Water, today), None);

        book.remove_load("A", LoadKind::Water);
        assert_eq!(book.loads_of("A").len(), 1);
        assert_eq!(book.loads_of("B").len(), 1);
    }

    #[test]
    fn loads_are_checked_on_the_way_in() {
        let mut book = LoadsBook::default();
        assert!(book.save_load("A", WatchLoad { watts: 5.0, ..motor() }).is_err());
        assert!(book.save_load("A", WatchLoad { watts: 20_000.0, ..motor() }).is_err());
        assert!(book.save_load("A", WatchLoad { minutes: 1.0, ..motor() }).is_err());
        assert!(book.save_load("A", WatchLoad { minutes: 700.0, ..motor() }).is_err());
        assert!(book.loads_of("A").is_empty());
    }

    #[test]
    fn the_book_round_trips_through_json() {
        let mut book = LoadsBook::default();
        book.save_load("A", motor()).unwrap();
        book.set_mark("A", LoadKind::Water, Some(MarkKind::Skipped), at(9, 0).date()).unwrap();
        book.note_reminded("A", LoadKind::Water, at(9, 0).date());
        let back: LoadsBook = serde_json::from_value(serde_json::to_value(&book).unwrap()).unwrap();
        assert_eq!(back, book);
        assert_eq!(serde_json::from_str::<LoadsBook>("{}").unwrap(), LoadsBook::default());
    }

    #[test]
    fn a_reminder_comes_once_a_day_for_ready_loads_that_are_on() {
        let now = at(11, 0);
        let mut book = LoadsBook::default();
        book.save_load("A", motor()).unwrap();
        book.save_load("A", WatchLoad { kind: LoadKind::Hotplate, watts: 1500.0, minutes: 60.0, enabled: false }).unwrap();
        let advice = advise_all(&book, "A", &day(&CURVE, 500.0, now), now);
        let due = due_reminders(&book, "A", "NRE PV Max", &advice, now.date());
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].title, "Water tank · NRE PV Max");
        assert!(due[0].body.starts_with("Good sun: turn on the motor."));
        book.note_reminded("A", LoadKind::Water, now.date());
        assert!(due_reminders(&book, "A", "NRE PV Max", &advice, now.date()).is_empty());
        assert_eq!(due_reminders(&book, "A", "NRE PV Max", &advice, now.date() + Duration::days(1)).len(), 1);
        book.set_mark("A", LoadKind::Water, Some(MarkKind::Done), now.date()).unwrap();
        let advice = advise_all(&book, "A", &day(&CURVE, 500.0, now), now);
        assert!(due_reminders(&book, "A", "NRE PV Max", &advice, now.date()).is_empty());
    }

    #[test]
    fn only_the_chores_raise_a_system_notification() {
        assert_eq!(LoadKind::Water.importance(), Importance::Action);
        assert_eq!(LoadKind::Geyser.importance(), Importance::Action);
        assert_eq!(LoadKind::Ev.importance(), Importance::Action);
        assert_eq!(LoadKind::Hotplate.importance(), Importance::Info);
    }

    #[test]
    fn hours_read_like_the_rest_of_the_app() {
        assert_eq!(hour_text(at(0, 0)), "12 AM");
        assert_eq!(hour_text(at(12, 0)), "12 PM");
        assert_eq!(hour_text(at(15, 0)), "3 PM");
        assert_eq!(hour_text(at(9, 5)), "9:05 AM");
    }
}
