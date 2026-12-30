use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};

use super::{
    belief::{element_room, By, GeyserNow, OffHold},
    boost::BoostState,
    load_options, Appliance, BurstSlot, CheckState, Change, Detector, ElementsBelief, EvCheck, EvDecision, EvSoc, GeyserCheck, GeyserIntent,
    topups::TopUps, HotplateRun, Hold, LoadKind, LoadsMemory, HOLD_HEAT_MINUTES, HOTPLATE_CONFIRM_MINUTES, HOTPLATE_MAX_W, HOTPLATE_MIN_W, MAX_GAP_MINUTES, SAVED_LOADS_FRESH_MINUTES,
};
use crate::automation::config::AutomationConfig;
use crate::automation::history::Sample;

const PENDING_FRESH_MINUTES: i64 = 20;
const SAVE_EVERY_MINUTES: i64 = 5;
const DELIVERED_SAVE_STEP_WH: f64 = 50.0;
const CATCH_UP_WAIT_MINUTES: i64 = 3;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct SavedGeyser {
    pending: Option<(GeyserIntent, NaiveDateTime, u8)>,
    last_sent_at: Option<NaiveDateTime>,
    failed_on: Option<NaiveDate>,
    check: Option<GeyserCheck>,
    night_for: Option<NaiveDate>,
    night_done: Option<NaiveDate>,
    night_off_at: Option<NaiveDate>,
    night_warned_at: Option<NaiveDate>,
    #[serde(default)]
    night_until: Option<NaiveDateTime>,
    #[serde(default)]
    run_minutes: Option<i64>,
    #[serde(default)]
    run_day: bool,
    off_known_at: Option<NaiveDateTime>,
    no_draw: u32,
    on_now: bool,
    reheated_at: Option<NaiveDateTime>,
    #[serde(default)]
    bursts: [BurstSlot; 3],
    #[serde(default)]
    burst_run: Option<usize>,
    #[serde(default)]
    burst_day: bool,
    #[serde(default)]
    topups: TopUps,
    #[serde(default)]
    asked_unsure_on: Option<NaiveDate>,
    #[serde(default)]
    evening_asked_on: Option<NaiveDate>,
    #[serde(default)]
    either: Option<(f64, f64)>,
    #[serde(default)]
    awaiting_load: bool,
    #[serde(default)]
    unproven: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct SavedEv {
    soc: Option<EvSoc>,
    last_reading_at: Option<NaiveDateTime>,
    last_passive_soc: Option<f64>,
    decision: Option<EvDecision>,
    last_live: Option<(f64, NaiveDateTime)>,
    charge_check: Option<String>,
    finishing_on: Option<NaiveDate>,
    check_day: Option<NaiveDate>,
    check_attempts: u32,
    check_last_at: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct SavedHotplate {
    running: Option<HotplateRun>,
    declined_at: Option<NaiveDateTime>,
    quiet_since: Option<NaiveDateTime>,
    weak_notified: bool,
}

/// Everything the app believes about one day, kept across a restart and
/// dropped once the day is over.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedDay {
    pub day: NaiveDate,
    pub at: NaiveDateTime,
    #[serde(default)]
    delivered_wh: f64,
    #[serde(default)]
    heated_at: Option<NaiveDateTime>,
    #[serde(default)]
    elements: Option<(bool, bool)>,
    #[serde(default)]
    elements_unsure: bool,
    #[serde(default)]
    elements_at: Option<NaiveDateTime>,
    #[serde(default)]
    elements_why: String,
    #[serde(default)]
    geyser: SavedGeyser,
    #[serde(default)]
    ev: SavedEv,
    #[serde(default)]
    hotplate: SavedHotplate,
    #[serde(default)]
    holds: Vec<Hold>,
    #[serde(default)]
    elements_hot: bool,
    #[serde(default)]
    elements_drawing: bool,
    #[serde(default)]
    stranger_w: Option<f64>,
    #[serde(default)]
    held: Option<OffHold>,
    #[serde(default)]
    boost: BoostState,
    #[serde(default)]
    by: Option<(By, NaiveDateTime)>,
    #[serde(default)]
    seen: Option<GeyserNow>,
}

impl SavedDay {
    pub fn differs(&self, other: &SavedDay) -> bool {
        if self.at - other.at >= Duration::minutes(SAVE_EVERY_MINUTES) || (self.delivered_wh - other.delivered_wh).abs() >= DELIVERED_SAVE_STEP_WH {
            return true;
        }
        let mut same_time = self.clone();
        same_time.at = other.at;
        same_time.delivered_wh = other.delivered_wh;
        same_time != *other
    }
}

pub struct CatchUp<'a> {
    pub samples: &'a [Sample],
    pub now: NaiveDateTime,
    pub config: &'a AutomationConfig,
    pub appliances: &'a [Appliance],
    pub sunrise: NaiveDateTime,
    pub sunset: NaiveDateTime,
    pub hotplate_open: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct CaughtUp {
    pub hotplate_cooked: bool,
}

impl LoadsMemory {
    pub fn saved_day(&self, now: NaiveDateTime) -> Option<SavedDay> {
        let geyser = &self.geyser;
        Some(SavedDay {
            day: self.day?,
            at: now,
            delivered_wh: self.geyser_delivered_wh,
            heated_at: self.geyser_heated_at,
            elements: self.elements.selected,
            elements_unsure: self.elements.unsure,
            elements_at: self.elements.at,
            elements_why: self.elements.why.clone(),
            geyser: SavedGeyser {
                pending: geyser.pending,
                last_sent_at: geyser.last_sent_at,
                failed_on: geyser.failed_on,
                check: geyser.check.clone(),
                night_for: geyser.night_for,
                night_done: geyser.night_done,
                night_off_at: geyser.night_off_at,
                night_warned_at: geyser.night_warned_at,
                night_until: geyser.run_end,
                run_minutes: geyser.run_end.map(|_| geyser.run_minutes),
                run_day: geyser.run_day,
                off_known_at: geyser.off_known_at,
                no_draw: geyser.no_draw,
                on_now: geyser.on_now,
                reheated_at: geyser.reheated_at,
                bursts: geyser.bursts,
                burst_run: geyser.burst_run,
                burst_day: geyser.burst_day,
                topups: geyser.topups.clone(),
                asked_unsure_on: geyser.asked_unsure_on,
                evening_asked_on: geyser.evening_asked_on,
                either: geyser.either,
                awaiting_load: geyser.awaiting_load,
                unproven: geyser.unproven,
            },
            ev: SavedEv {
                soc: self.ev.soc.clone(),
                last_reading_at: self.ev.last_reading_at,
                last_passive_soc: self.ev.last_passive_soc,
                decision: self.ev.decision.clone(),
                last_live: self.ev.last_live,
                charge_check: self.ev.charge_check.clone(),
                finishing_on: self.ev.finishing_on,
                check_day: self.ev.check.day,
                check_attempts: self.ev.check.attempts,
                check_last_at: self.ev.check.last_at,
            },
            hotplate: SavedHotplate {
                running: self.hotplate.running.clone(),
                declined_at: self.hotplate.declined_at,
                quiet_since: self.hotplate.quiet_since,
                weak_notified: self.hotplate.weak_notified,
            },
            holds: self.holds.clone(),
            elements_hot: self.elements.hot,
            elements_drawing: self.detector.running(LoadKind::Geyser).is_some(),
            stranger_w: geyser.stranger_w,
            held: self.held,
            boost: self.boost.clone(),
            by: self.by,
            seen: self.seen.clone(),
        })
    }

    /// Picks up the day as it was before a restart. A day that isn't today
    /// is dropped, except that a night heat started yesterday evening is for
    /// this morning and carries over.
    pub fn restore_day(&mut self, saved: SavedDay, now: NaiveDateTime) -> bool {
        if now < saved.at {
            return false;
        }
        let today = now.date();
        self.held = saved.held;
        self.boost = saved.boost.clone();
        self.restore_elements(&saved, now);
        if saved.day != today {
            return self.restore_night(saved, today);
        }
        self.day = Some(today);
        self.last_at = Some(self.last_at.map_or(saved.at, |at| at.max(saved.at)));
        self.geyser_delivered_wh = self.geyser_delivered_wh.max(saved.delivered_wh);
        self.geyser_heated_at = self.geyser_heated_at.or(saved.heated_at);
        self.by = saved.by;
        self.seen = saved.seen;
        self.restore_geyser(saved.geyser, now);
        let off_confirmed_later = self
            .geyser
            .check
            .as_ref()
            .filter(|check| check.state == CheckState::Confirmed && check.action == "Off")
            .and_then(|check| check.checked_at)
            .is_some_and(|checked| self.elements.at.is_none_or(|changed| checked > changed));
        if off_confirmed_later && self.elements.selected.is_some_and(|(low, high)| low || high) {
            self.elements.selected = Some((false, false));
            self.elements.unsure = true;
            self.elements.why = "remembered as on from before the app restarted, but its last confirmed check says off".into();
        }
        self.holds = saved.holds.into_iter().filter(|hold| hold.since <= now).collect();
        self.ev.soc = saved.ev.soc;
        self.ev.last_reading_at = saved.ev.last_reading_at;
        self.ev.last_passive_soc = saved.ev.last_passive_soc;
        self.ev.decision = saved.ev.decision;
        self.ev.last_live = saved.ev.last_live;
        self.ev.charge_check = saved.ev.charge_check;
        self.ev.finishing_on = saved.ev.finishing_on;
        self.ev.check = EvCheck { day: saved.ev.check_day, attempts: saved.ev.check_attempts, last_at: saved.ev.check_last_at };
        self.hotplate.running = saved.hotplate.running;
        self.hotplate.declined_at = saved.hotplate.declined_at;
        self.hotplate.quiet_since = saved.hotplate.quiet_since;
        self.hotplate.weak_notified = saved.hotplate.weak_notified;
        true
    }

    fn restore_elements(&mut self, saved: &SavedDay, now: NaiveDateTime) {
        if saved.elements.is_none() && !saved.elements_unsure {
            return;
        }
        self.elements = ElementsBelief {
            selected: saved.elements,
            at: saved.elements_at,
            why: saved.elements_why.clone(),
            unsure: saved.elements_unsure,
            hot: saved.elements_hot,
        };
        self.geyser.asked_unsure_on = saved.geyser.asked_unsure_on;
        self.geyser.stranger_w = saved.stranger_w;
        self.geyser.evening_asked_on = saved.geyser.evening_asked_on;
        self.geyser.either = saved.geyser.either;
        if now - saved.at > Duration::minutes(SAVED_LOADS_FRESH_MINUTES) {
            self.geyser.verify_restore = Some(saved.elements_drawing);
        }
    }

    fn restore_night(&mut self, saved: SavedDay, today: NaiveDate) -> bool {
        let geyser = saved.geyser;
        let night_run = geyser.night_until.is_some();
        if saved.day.succ_opt() != Some(today) || (geyser.night_for.is_none_or(|morning| morning < today) && !night_run) {
            return false;
        }
        self.geyser.night_for = geyser.night_for;
        self.geyser.night_done = geyser.night_done;
        self.geyser.night_off_at = geyser.night_off_at;
        self.geyser.night_warned_at = geyser.night_warned_at;
        self.geyser.run_end = geyser.night_until;
        self.geyser.run_minutes = geyser.run_minutes.unwrap_or(HOLD_HEAT_MINUTES);
        self.geyser.run_day = geyser.run_day;
        self.geyser.off_known_at = geyser.off_known_at;
        true
    }

    fn restore_geyser(&mut self, saved: SavedGeyser, now: NaiveDateTime) {
        let geyser = &mut self.geyser;
        geyser.last_sent_at = saved.last_sent_at.filter(|at| *at <= now);
        geyser.failed_on = saved.failed_on;
        geyser.night_for = saved.night_for;
        geyser.night_done = saved.night_done;
        geyser.night_off_at = saved.night_off_at;
        geyser.night_warned_at = saved.night_warned_at;
        geyser.run_end = saved.night_until;
        geyser.run_minutes = saved.run_minutes.unwrap_or(HOLD_HEAT_MINUTES);
        geyser.run_day = saved.run_day;
        geyser.off_known_at = saved.off_known_at.filter(|at| *at <= now);
        geyser.no_draw = saved.no_draw;
        geyser.on_now = saved.on_now;
        geyser.reheated_at = saved.reheated_at;
        geyser.bursts = saved.bursts;
        geyser.burst_run = saved.burst_run;
        geyser.burst_day = saved.burst_day;
        geyser.topups = saved.topups;
        geyser.asked_unsure_on = saved.asked_unsure_on;
        geyser.evening_asked_on = saved.evening_asked_on;
        geyser.awaiting_load = saved.awaiting_load;
        geyser.unproven = saved.unproven;
        geyser.check = saved.check;
        geyser.pending = None;
        let in_flight = saved
            .pending
            .filter(|(_, sent_at, _)| *sent_at <= now && now - *sent_at <= Duration::minutes(PENDING_FRESH_MINUTES));
        match in_flight {
            Some((intent, sent_at, attempts)) => geyser.pending = Some((intent, sent_at, attempts.max(2))),
            None => {
                if let Some(check) = geyser.check.as_mut().filter(|check| check.state == CheckState::Checking) {
                    check.state = CheckState::NotConfirmed;
                    check.checked_at = Some(now);
                    check.note = "The app restarted before the load showed whether the press worked.".into();
                }
            }
        }
    }

    /// Notes a stretch the app didn't watch, to be filled in from the
    /// recorded samples.
    pub fn mark_gap(&mut self, now: NaiveDateTime) {
        self.new_day(now.date());
        if self.gap.is_some() {
            return;
        }
        let midnight = now.date().and_time(NaiveTime::MIN);
        let from = self.last_at.map_or(midnight, |at| at.max(midnight));
        if now - from > Duration::minutes(MAX_GAP_MINUTES) {
            self.gap = Some((from, now));
        }
    }

    pub fn gap(&self) -> Option<(NaiveDateTime, NaiveDateTime)> {
        self.gap
    }

    /// Whether the samples for the gap have had their chance to arrive: a
    /// cloud fill finished after the gap was noticed, or it has waited long enough.
    pub fn catch_up_ready(&self, filled_at: Option<NaiveDateTime>, now: NaiveDateTime) -> bool {
        let Some((_, noticed)) = self.gap else { return false };
        filled_at.is_some_and(|at| at + Duration::minutes(1) >= noticed) || now - noticed >= Duration::minutes(CATCH_UP_WAIT_MINUTES)
    }

    /// Rebuilds what the app would have believed over the gap from the
    /// samples recorded in it (the samples before it only tell what was already
    /// on when it began). Only beliefs change: nothing is pressed, no
    /// mark the family set is touched, and the detector the live readings
    /// use is left alone.
    pub fn catch_up(&mut self, input: &CatchUp) -> CaughtUp {
        let mut caught = CaughtUp::default();
        let Some((from, _)) = self.gap.take() else { return caught };
        let today = input.now.date();
        let config = input.config;
        let esp32 = config.geyser_auto_control && !config.geyser_esp32_host.is_empty();
        let geyser_possible = !esp32 || self.elements.unsure || self.elements.selected.is_some_and(|(low, high)| low || high);
        let options: Vec<(LoadKind, Vec<f64>)> = load_options(config)
            .into_iter()
            .filter(|(kind, _)| *kind != LoadKind::Geyser || geyser_possible)
            .collect();
        let mut detector = Detector::default();
        let mut previous: Option<NaiveDateTime> = None;
        let mut hotplate = HotplateWatch::default();
        let samples = input.samples.iter().filter(|sample| sample.at < input.now && sample.at.date() == today);
        for sample in samples {
            let Some(load) = sample.load_w else { continue };
            let at = sample.at;
            let counted = at > from;
            if let (Some(before), Some(running)) = (previous, detector.running(LoadKind::Geyser)) {
                let seconds = (at - before.max(from)).num_seconds().clamp(0, MAX_GAP_MINUTES * 60);
                if counted {
                    self.geyser_delivered_wh += running.watts * seconds as f64 / 3600.0;
                }
            }
            previous = Some(at);
            let unplaced_before = detector.unplaced;
            let changes = detector.observe(at, load, &options, &[]);
            let daytime = at >= input.sunrise && at < input.sunset;
            for change in &changes {
                match change {
                    Change::Stopped(LoadKind::Geyser, _) | Change::Lost(LoadKind::Geyser)
                        if counted && self.geyser.pending.is_none() && !element_room(load - detector.running_w(), config) =>
                    {
                        self.geyser_stopped(change, at, daytime, config);
                    }
                    _ => {}
                }
            }
            hotplate.observe(at, detector.unplaced, unplaced_before, input);
        }
        caught.hotplate_cooked = input.hotplate_open && hotplate.cooked(previous);
        caught
    }

    fn geyser_stopped(&mut self, change: &Change, at: NaiveDateTime, daytime: bool, config: &AutomationConfig) {
        use chrono::Timelike;
        let night_heat = self.geyser.night_for.filter(|morning| !daytime && self.geyser.night_done != Some(*morning));
        if night_heat.is_some() {
            if !self.hot_plausible(at, config) {
                return;
            }
            let morning = if at.hour() >= 12 { at.date() + Duration::days(1) } else { at.date() };
            self.geyser.night_done = Some(morning);
            self.last_hot_at = Some(at);
            if at.date() == morning {
                self.geyser_heated_at = Some(at);
            }
        } else if matches!(change, Change::Stopped(..)) && daytime && self.geyser_heated_at.is_none() && self.hot_plausible(at, config) {
            self.geyser_heated_at = Some(at);
            self.last_hot_at = Some(at);
            if !self.elements.unsure {
                self.elements.mark_hot(None, at);
            }
        }
    }
}

#[derive(Default)]
struct HotplateWatch {
    since: Option<(NaiveDateTime, f64)>,
    cooked: bool,
}

impl HotplateWatch {
    fn observe(&mut self, at: NaiveDateTime, unplaced: Option<(NaiveDateTime, f64)>, before: Option<(NaiveDateTime, f64)>, input: &CatchUp) {
        let in_window = at >= at.date().and_time(NaiveTime::MIN) + Duration::hours(i64::from(input.config.hotplate_start_hour))
            && at < at.date().and_time(NaiveTime::MIN) + Duration::hours(i64::from(input.config.hotplate_end_hour));
        let known = |watts: f64| {
            input
                .appliances
                .iter()
                .any(|appliance| (appliance.watts - watts).abs() <= (appliance.watts * 0.2).max(150.0))
        };
        if let Some((started, watts)) = unplaced.filter(|rise| Some(*rise) != before) {
            let plausible = in_window && (HOTPLATE_MIN_W..=HOTPLATE_MAX_W).contains(&watts) && !known(watts);
            self.since = plausible.then_some((started, watts));
        } else if unplaced.is_none() {
            if let Some((started, _)) = self.since.take() {
                if at - started >= Duration::minutes(HOTPLATE_CONFIRM_MINUTES) {
                    self.cooked = true;
                }
            }
        }
    }

    fn cooked(&self, last: Option<NaiveDateTime>) -> bool {
        self.cooked || self.since.zip(last).is_some_and(|((started, _), last)| last - started >= Duration::minutes(HOTPLATE_CONFIRM_MINUTES))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::loads::{EvCharge, SocBasis};

    fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 11, day).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    fn sample(when: NaiveDateTime, load_w: f64) -> Sample {
        Sample {
            at: when,
            soc: None,
            load_w: Some(load_w),
            pv_w: Some(2000.0),
            battery_a: None,
            battery_v: None,
            grid_on: Some(true),
            grid_basis: "ac_input".into(),
            mode: None,
            source: "inverter".into(),
        }
    }

    fn quiet_config() -> AutomationConfig {
        AutomationConfig {
            water_reminder_enabled: false,
            ev_enabled: false,
            hotplate_enabled: true,
            geyser_enabled: true,
            geyser_auto_control: false,
            ..AutomationConfig::default()
        }
    }

    fn busy_memory(now: NaiveDateTime) -> LoadsMemory {
        let mut memory = LoadsMemory::default();
        memory.new_day(now.date());
        memory.geyser_delivered_wh = 2150.0;
        memory.geyser_heated_at = Some(at(12, 11, 20));
        memory.elements.set((true, false), at(12, 9, 50), "the app pressed 800 W".into());
        memory.geyser.last_sent_at = Some(at(12, 9, 50));
        memory.geyser.pending = Some((GeyserIntent::On(800.0), now - Duration::minutes(3), 1));
        memory.geyser.check = Some(GeyserCheck {
            action: "On at 800 W".into(),
            sent_at: now - Duration::minutes(3),
            state: CheckState::Checking,
            checked_at: None,
            note: "Pressed 800 W; checking the load.".into(),
        });
        memory.geyser.night_for = Some(at(13, 0, 0).date());
        memory.geyser.night_done = Some(at(12, 0, 0).date());
        memory.geyser.on_now = true;
        memory.geyser.no_draw = 1;
        memory.ev.soc = Some(EvSoc { soc: 41.0, at: at(12, 8, 0), basis: SocBasis::Read });
        memory.ev.decision = Some(EvDecision {
            charge: EvCharge::Yes,
            reason: "41%, at or below 60%".into(),
            model: Some("test-model".into()),
            at: at(12, 8, 5),
            soc: 41.0,
            recheck_at: at(12, 14, 0),
        });
        memory.ev.last_live = Some((41.0, at(12, 8, 0)));
        memory.ev.finishing_on = Some(at(12, 0, 0).date());
        memory.ev.check = EvCheck { day: Some(at(12, 0, 0).date()), attempts: 2, last_at: Some(at(12, 8, 30)) };
        memory.hotplate.declined_at = Some(at(12, 10, 40));
        memory.hotplate.running = Some(HotplateRun { since: at(12, 11, 0), base_w: 400.0, believed_at: at(12, 11, 5), confirmed: true });
        memory
    }

    fn restarted(saved: &SavedDay, now: NaiveDateTime) -> (LoadsMemory, bool) {
        let json = serde_json::to_string(saved).unwrap();
        let mut memory = LoadsMemory::default();
        let restored = memory.restore_day(serde_json::from_str(&json).unwrap(), now);
        (memory, restored)
    }

    #[test]
    fn a_restart_mid_day_restores_the_whole_day() {
        let before = at(12, 12, 0);
        let memory = busy_memory(before);
        let saved = memory.saved_day(before).unwrap();
        let (back, restored) = restarted(&saved, at(12, 15, 30));
        assert!(restored);
        assert_eq!(back.day, Some(at(12, 0, 0).date()));
        assert_eq!(back.geyser_delivered_wh, 2150.0);
        assert_eq!(back.geyser_heated_at, Some(at(12, 11, 20)));
        assert_eq!(back.elements.selected, Some((true, false)));
        assert_eq!(back.geyser.night_for, memory.geyser.night_for);
        assert_eq!(back.geyser.night_done, memory.geyser.night_done);
        assert!(back.geyser.on_now);
        assert_eq!(back.geyser.no_draw, 1);
        assert_eq!(back.geyser.last_sent_at, memory.geyser.last_sent_at);
        assert_eq!(back.ev.soc, memory.ev.soc);
        assert_eq!(back.ev.decision, memory.ev.decision);
        assert_eq!(back.ev.last_live, memory.ev.last_live);
        assert_eq!(back.ev.finishing_on, memory.ev.finishing_on);
        assert_eq!(back.ev.check.attempts, 2);
        assert_eq!(back.hotplate.declined_at, memory.hotplate.declined_at);
        assert_eq!(back.hotplate.running, memory.hotplate.running);
    }

    #[test]
    fn a_saved_day_survives_the_store_with_nothing_but_its_day() {
        let empty: SavedDay = serde_json::from_str(r#"{"day":"2026-11-12","at":"2026-11-12T10:00:00"}"#).unwrap();
        let (memory, restored) = restarted(&empty, at(12, 10, 5));
        assert!(restored);
        assert_eq!(memory.geyser_delivered_wh, 0.0);
    }

    #[test]
    fn a_new_day_drops_it() {
        let memory = busy_memory(at(12, 12, 0));
        let mut saved = memory.saved_day(at(12, 12, 0)).unwrap();
        saved.geyser.night_for = Some(at(13, 0, 0).date());
        let (next_day, restored) = restarted(&saved, at(14, 9, 0));
        assert!(!restored);
        assert_eq!(next_day.day, None);
        assert_eq!(next_day.geyser_delivered_wh, 0.0);
        assert_eq!(next_day.geyser_heated_at, None);
        assert_eq!(next_day.ev.soc, None);
        assert_eq!(next_day.hotplate.declined_at, None);
        assert_eq!(next_day.geyser.night_for, None);
        assert_eq!(next_day.elements.selected, Some((true, false)), "the switches stay where they were");
    }

    #[test]
    fn a_night_heat_for_this_morning_carries_over_midnight_but_nothing_else_does() {
        let memory = busy_memory(at(12, 22, 0));
        let saved = memory.saved_day(at(12, 23, 30)).unwrap();
        let (morning, restored) = restarted(&saved, at(13, 2, 0));
        assert!(restored);
        assert_eq!(morning.geyser.night_for, Some(at(13, 0, 0).date()));
        assert_eq!(morning.geyser_delivered_wh, 0.0);
        assert_eq!(morning.ev.soc, None);
        assert_eq!(morning.geyser.pending, None);
        assert!(!morning.geyser.on_now);
    }

    #[test]
    fn a_press_check_in_flight_expires_instead_of_pressing_again() {
        let sent = at(12, 11, 57);
        let memory = busy_memory(at(12, 12, 0));
        let mut saved = memory.saved_day(at(12, 12, 0)).unwrap();
        saved.geyser.pending = Some((GeyserIntent::Off, sent, 1));
        let (soon, _) = restarted(&saved, at(12, 12, 5));
        let (intent, _, attempts) = soon.geyser.pending.unwrap();
        assert_eq!(intent, GeyserIntent::Off);
        assert!(attempts >= 2, "a restored check only verifies, never presses again");

        let (later, restored) = restarted(&saved, at(12, 15, 0));
        assert!(restored);
        assert_eq!(later.geyser.pending, None);
        let check = later.geyser.check.unwrap();
        assert_eq!(check.state, CheckState::NotConfirmed);
    }

    #[test]
    fn a_long_gap_keeps_what_was_known_and_leaves_the_load_to_contradict_it() {
        let memory = busy_memory(at(12, 12, 0));
        let saved = memory.saved_day(at(12, 12, 0)).unwrap();
        let (fresh, _) = restarted(&saved, at(12, 12, 10));
        assert!(!fresh.elements.unsure);
        let (stale, _) = restarted(&saved, at(12, 17, 0));
        assert_eq!(stale.elements.selected, Some((true, false)));
        assert!(!stale.elements.unsure);
        assert!(stale.geyser.verify_restore.is_some() && fresh.geyser.verify_restore.is_none());
    }

    #[test]
    fn saving_follows_the_state_not_the_clock_alone() {
        let memory = busy_memory(at(12, 12, 0));
        let first = memory.saved_day(at(12, 12, 0)).unwrap();
        let later = memory.saved_day(at(12, 12, 2)).unwrap();
        assert!(!later.differs(&first));
        assert!(memory.saved_day(at(12, 12, 6)).unwrap().differs(&first));
        let mut changed = busy_memory(at(12, 12, 0));
        changed.hotplate.declined_at = None;
        assert!(changed.saved_day(at(12, 12, 1)).unwrap().differs(&first));
        let mut heated = busy_memory(at(12, 12, 0));
        heated.geyser_delivered_wh += 60.0;
        assert!(heated.saved_day(at(12, 12, 1)).unwrap().differs(&first));
    }

    fn day_of_samples(from: NaiveDateTime, until: NaiveDateTime, load: impl Fn(NaiveDateTime) -> f64) -> Vec<Sample> {
        let mut samples = Vec::new();
        let mut when = from;
        while when <= until {
            samples.push(sample(when, load(when)));
            when += Duration::minutes(5);
        }
        samples
    }

    fn catch_up_input<'a>(samples: &'a [Sample], now: NaiveDateTime, config: &'a AutomationConfig, open: bool) -> CatchUp<'a> {
        CatchUp {
            samples,
            now,
            config,
            appliances: &[],
            sunrise: at(12, 6, 30),
            sunset: at(12, 17, 30),
            hotplate_open: open,
        }
    }

    #[test]
    fn replaying_the_samples_rebuilds_what_the_geyser_took_without_touching_a_device() {
        let config = quiet_config();
        let now = at(12, 14, 0);
        let samples = day_of_samples(at(12, 9, 0), at(12, 13, 55), |when| {
            if when >= at(12, 9, 30) && when < at(12, 12, 0) { 1500.0 } else { 300.0 }
        });
        let mut memory = LoadsMemory::default();
        memory.mark_gap(now);
        assert_eq!(memory.gap(), Some((at(12, 0, 0), now)));
        let caught = memory.catch_up(&catch_up_input(&samples, now, &config, false));
        assert!(memory.geyser_delivered_wh > 2800.0 && memory.geyser_delivered_wh < 3200.0, "{}", memory.geyser_delivered_wh);
        assert_eq!(memory.geyser_heated_at, Some(at(12, 12, 0)));
        assert_eq!(memory.last_hot_at, Some(at(12, 12, 0)));
        assert!(!caught.hotplate_cooked);
        assert_eq!(memory.gap(), None);
        assert!(memory.geyser.pending.is_none());
        assert!(memory.geyser.check.is_none());
        assert!(memory.geyser.idle_elements.is_none());
        assert!(memory.geyser.last_sent_at.is_none());
        assert_eq!(memory.elements.selected, None);
        assert!(memory.detector.running(LoadKind::Geyser).is_none());
    }

    #[test]
    fn the_replay_adds_to_what_was_restored_and_only_covers_the_gap() {
        let config = quiet_config();
        let mut memory = busy_memory(at(12, 11, 30));
        memory.geyser_heated_at = None;
        memory.geyser_delivered_wh = 600.0;
        memory.last_at = Some(at(12, 11, 30));
        let samples = day_of_samples(at(12, 9, 0), at(12, 14, 55), |when| if when >= at(12, 9, 30) && when < at(12, 13, 0) { 1500.0 } else { 300.0 });
        memory.mark_gap(at(12, 15, 0));
        assert_eq!(memory.gap().map(|gap| gap.0), Some(at(12, 11, 30)));
        memory.catch_up(&catch_up_input(&samples, at(12, 15, 0), &config, false));
        let added = memory.geyser_delivered_wh - 600.0;
        assert!(added > 1500.0 && added < 2000.0, "only 11:30 to 13:00 counts: {added}");
    }

    #[test]
    fn a_short_gap_is_left_to_the_live_readings() {
        let mut memory = LoadsMemory::default();
        memory.new_day(at(12, 10, 0).date());
        memory.last_at = Some(at(12, 10, 0));
        memory.mark_gap(at(12, 10, 12));
        assert_eq!(memory.gap(), None);
    }

    #[test]
    fn the_replay_waits_for_the_cloud_fill_but_not_for_ever() {
        let mut memory = LoadsMemory::default();
        memory.mark_gap(at(12, 14, 0));
        assert!(!memory.catch_up_ready(None, at(12, 14, 0)));
        assert!(!memory.catch_up_ready(Some(at(12, 13, 0)), at(12, 14, 1)));
        assert!(memory.catch_up_ready(Some(at(12, 14, 0)), at(12, 14, 1)));
        assert!(memory.catch_up_ready(None, at(12, 14, 4)));
    }

    #[test]
    fn a_long_cooking_load_in_the_window_makes_a_cooking_day_unless_the_family_already_said() {
        let config = AutomationConfig { geyser_enabled: false, ..quiet_config() };
        let now = at(12, 14, 0);
        let samples = day_of_samples(at(12, 9, 0), at(12, 13, 55), |when| if when >= at(12, 11, 0) && when < at(12, 12, 0) { 2200.0 } else { 400.0 });

        let mut memory = LoadsMemory::default();
        memory.mark_gap(now);
        assert!(memory.catch_up(&catch_up_input(&samples, now, &config, true)).hotplate_cooked);

        let mut memory = LoadsMemory::default();
        memory.mark_gap(now);
        assert!(!memory.catch_up(&catch_up_input(&samples, now, &config, false)).hotplate_cooked, "a skip or an earlier mark stays as it is");

        let kettle = day_of_samples(at(12, 9, 0), at(12, 13, 55), |when| if when >= at(12, 11, 0) && when < at(12, 11, 10) { 2200.0 } else { 400.0 });
        let mut memory = LoadsMemory::default();
        memory.mark_gap(now);
        assert!(!memory.catch_up(&catch_up_input(&kettle, now, &config, true)).hotplate_cooked);
    }

    #[test]
    fn with_an_esp32_the_replay_ignores_geyser_sized_steps_it_cannot_tie_to_the_geyser() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "192.168.1.100".into(), ..quiet_config() };
        let now = at(12, 14, 0);
        let samples = day_of_samples(at(12, 9, 0), at(12, 13, 55), |when| if when >= at(12, 9, 30) && when < at(12, 12, 0) { 1500.0 } else { 300.0 });
        let mut memory = LoadsMemory::default();
        memory.mark_gap(now);
        memory.catch_up(&catch_up_input(&samples, now, &config, false));
        assert_eq!(memory.geyser_delivered_wh, 0.0);
    }
}
