use chrono::{Duration, NaiveDateTime, Timelike};
use serde::{Deserialize, Serialize};

use super::*;

pub(super) const HOLD_OFF_MINUTES: i64 = 60;
const HANDOFF_MINUTES: i64 = 10;
const BY_FRESH_MINUTES: i64 = 15;
const CLAIM_MISSES: u8 = 2;
const TRUST_OFF_MINUTES: i64 = 60;

pub(super) const UNSURE_ASK: &str =
    "The app can't tell what the geyser is doing, so it presses nothing: say what the geyser is doing on the Devices page.";
const REFUSE_UNSURE: &str =
    "The app can't tell what the geyser is doing, so nothing was pressed. First say what the geyser is doing on the Devices page.";
pub(super) const REFUSE_SMART_LOAD: &str = "Smart load is cutting the geyser's power, so nothing was pressed.";

fn powered(input: &LoadsInput) -> bool {
    !input.smart_load_on && (input.grid_on != Some(false) || !input.no_battery)
}

pub(super) fn element_room(left: f64, config: &AutomationConfig) -> bool {
    let low = config.geyser_low_watts.min(config.geyser_high_watts);
    left >= low - tolerance(low)
}

pub(super) fn either_rise(higher: f64, target: f64, rise: f64, believed: f64, config: &AutomationConfig) -> bool {
    let both = config.geyser_low_watts + config.geyser_high_watts;
    higher >= both - 1.0 && target < both - 1.0 && rise >= MIN_STEP_W && rise - (target - believed) >= MIN_STEP_W
}

fn fitting(left: f64, on: (bool, bool), config: &AutomationConfig) -> Option<(bool, bool)> {
    [(on.0, false), (false, on.1), on]
        .into_iter()
        .map(|elements| (elements, element_watts(elements, config)))
        .filter(|(_, watts)| *watts > 0.0 && (left - watts).abs() <= tolerance(*watts))
        .min_by(|a, b| (left - a.1).abs().total_cmp(&(left - b.1).abs()))
        .map(|(elements, _)| elements)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    App,
    Family,
    Remote,
    Timer,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NowKind {
    On,
    #[default]
    Off,
    Unsure,
}

/// What the geyser is doing as far as the app knows. `hot` means the
/// thermostat has cut out: on but not drawing, or off with the water hot.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GeyserNow {
    pub kind: NowKind,
    pub watts: Option<f64>,
    pub hot: bool,
    pub by: Option<By>,
    pub since: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(super) struct OffHold {
    until: NaiveDateTime,
    on_now: bool,
}

pub(super) struct Before {
    answering: bool,
    on: bool,
    in_flight: bool,
    family_run: bool,
    own_run: bool,
    night_run: bool,
    selected: Option<(bool, bool)>,
}

impl ElementsBelief {
    pub(super) fn mark_hot(&mut self, elements: Option<(bool, bool)>, now: NaiveDateTime) {
        if let Some(selected) = self.selected.filter(|&(low, high)| low || high).or(elements) {
            self.set(selected, now, format!("the thermostat cut it out at {}; it is still switched on", clock_time(now)));
            self.hot = true;
        }
    }

    pub(super) fn doubt(&mut self, now: NaiveDateTime, why: String) {
        self.unsure = true;
        self.hot = false;
        self.at = Some(now);
        self.why = why;
    }
}

impl LoadsMemory {
    pub(super) fn held_until(&self, now: NaiveDateTime) -> Option<NaiveDateTime> {
        self.held.filter(|hold| now < hold.until).map(|hold| hold.until)
    }

    pub(super) fn hold_off(&mut self, now: NaiveDateTime) {
        let on_now = self.geyser.on_now || self.held.is_some_and(|hold| hold.on_now);
        self.held = Some(OffHold { until: now + Duration::minutes(HOLD_OFF_MINUTES), on_now });
        self.geyser.on_now = false;
        self.boost.stop();
    }

    pub(super) fn release_hold(&mut self) {
        self.held = None;
    }

    pub(super) fn resume_hold(&mut self) {
        if let Some(hold) = self.held.take() {
            self.geyser.on_now |= hold.on_now;
        }
    }

    pub(super) fn geyser_unsure(&self) -> bool {
        self.geyser.unknown || self.elements.unsure
    }

    pub(super) fn selected_on(&self) -> Option<(bool, bool)> {
        self.elements.selected.filter(|&(low, high)| low || high)
    }

    pub(super) fn checking(&self, now: NaiveDateTime) -> bool {
        self.geyser
            .check
            .as_ref()
            .is_some_and(|check| check.state == CheckState::Checking && now < check.sent_at + Duration::minutes(JUDGE_DEADLINE_MINUTES))
    }

    fn told_off_lately(&self, now: NaiveDateTime, load_w: Option<f64>) -> bool {
        self.told_off.is_some_and(|(at, then)| {
            now - at < Duration::minutes(TRUST_OFF_MINUTES) && load_w.is_none_or(|load| (load - then).abs() < MIN_STEP_W)
        })
    }

    pub(super) fn refusal(&self, on: bool, running: bool, now: NaiveDateTime, load_w: Option<f64>, config: &AutomationConfig) -> Option<String> {
        if on && self.geyser.smart_load_on {
            return Some(REFUSE_SMART_LOAD.into());
        }
        if heading(self, config).is_some() {
            return None;
        }
        if self.geyser_unsure() {
            return Some(REFUSE_UNSURE.into());
        }
        if running || self.selected_on().is_some() || self.told_off_lately(now, load_w) {
            return None;
        }
        let low = config.geyser_low_watts.min(config.geyser_high_watts);
        let (seen, least) = if on {
            (self.geyser.hidden_w.max(self.geyser.unknown_w), GEYSER_UNKNOWN_LOAD_W)
        } else {
            (self.geyser.hidden_w, low - tolerance(low))
        };
        (seen > least).then(|| {
            format!("Nothing pressed: about {seen:.0} W is on that the app can't place, and it could be the geyser. First say what the geyser is doing on the Devices page.")
        })
    }

    pub(super) fn before_correction(&self, now: NaiveDateTime) -> Before {
        let in_doubt = self.geyser_unsure() && !self.checking(now);
        Before {
            answering: self.geyser.asked_unsure_on.is_some() || in_doubt,
            on: !in_doubt && (self.detector.running(LoadKind::Geyser).is_some() || self.selected_on().is_some()),
            in_flight: self.geyser.pending.is_some() || self.checking(now),
            family_run: !self.holds.is_empty(),
            own_run: self.holds.iter().any(|hold| hold.own),
            night_run: self.geyser.run_end.is_some(),
            selected: self.selected_on(),
        }
    }

    pub(super) fn correct_geyser(
        &mut self,
        edit: &LoadEdit,
        before: Before,
        now: NaiveDateTime,
        load_w: Option<f64>,
        daytime: bool,
        config: &AutomationConfig,
    ) {
        let geyser = &mut self.geyser;
        geyser.pending = None;
        geyser.check = None;
        geyser.judge = None;
        geyser.unknown = false;
        geyser.unknown_alerted = false;
        geyser.unsure_press = None;
        geyser.idle_elements = None;
        geyser.idle_check = None;
        geyser.idle_off = false;
        geyser.manual = None;
        geyser.manual_sent = None;
        geyser.card_press = false;
        geyser.blind_press = false;
        geyser.off_known_at = None;
        geyser.run_end = geyser.run_end.filter(|_| geyser.run_day && daytime && edit.state == EditState::On);
        geyser.night_off_at = None;
        geyser.night_warned_at = None;
        geyser.night_run_seen = None;
        geyser.burst_run = None;
        geyser.on_sent = None;
        geyser.press_from = None;
        geyser.sent_running = None;
        geyser.quick = false;
        geyser.quiet_press = false;
        geyser.auto_off = None;
        geyser.watch = None;
        geyser.reheat_since = None;
        geyser.drain_since = None;
        geyser.failed_on = None;
        geyser.no_draw = 0;
        geyser.remote_off = None;
        geyser.asked_unsure_on = None;
        geyser.stranger = None;
        geyser.stranger_w = None;
        geyser.either = None;
        geyser.awaiting_load = false;
        geyser.verify_restore = None;
        geyser.redo_off = None;
        geyser.redo_pending = false;
        geyser.redone = false;
        geyser.blocked_alerted = false;
        geyser.unsupported_since = None;
        geyser.topups.sun.since = None;
        geyser.topups.sun.weak_since = None;
        geyser.topups.evening.since = None;
        geyser.topups.evening.cut = false;
        geyser.topups.evening.back_since = None;
        geyser.topups.evening.wants_at = None;
        self.holds.clear();
        self.claim = None;
        self.told_off = None;
        self.boost.stop();
        match edit.state {
            EditState::On => {
                let watts = self.detector.running(LoadKind::Geyser).map_or(config.geyser_low_watts, |running| running.watts);
                if let Some(selected) = geyser_elements(watts, config) {
                    self.elements.set(selected, now, format!("you said it's on at {watts:.0} W"));
                }
                self.claim = Some((now, 0));
                self.release_hold();
                if !daytime {
                    if !before.on || before.night_run {
                        start_night_run(&mut self.geyser, now);
                    }
                } else if self.geyser.run_end.is_none() && (!before.on || before.family_run) {
                    for button in self.selected_on().and_then(elements_off).unwrap_or_default() {
                        self.holds.push(Hold { button, since: now, heated_s: 0.0, day: true, own: before.own_run });
                    }
                }
            }
            EditState::Off | EditState::Done => {
                let why = if edit.state == EditState::Done { "you said it's off and the water is hot enough" } else { "you said it's off" };
                self.elements.set((false, false), now, why.into());
                self.geyser.on_now = false;
                self.told_off = load_w.map(|load| (now, load));
                if edit.state == EditState::Off && !before.answering && (before.on || before.in_flight) {
                    self.hold_off(now);
                }
            }
            EditState::Hot => {
                let selected = edit
                    .watts
                    .and_then(|watts| geyser_elements(watts, config))
                    .or(before.selected)
                    .or_else(|| geyser_elements(config.geyser_low_watts.min(config.geyser_high_watts), config));
                if let Some(selected) = selected {
                    self.elements.set(selected, now, "you said it's switched on and the thermostat has cut out".into());
                    self.elements.hot = true;
                }
                self.geyser_heated_at = Some(now);
                self.last_hot_at = Some(now);
                self.release_hold();
            }
        }
        self.by = Some((By::Family, now));
        self.seen = None;
    }

    pub(super) fn check_claim(&mut self, input: &LoadsInput, fresh: Option<f64>) -> Option<Notice> {
        let (now, config) = (input.now, input.config);
        let (at, misses) = self.claim?;
        let Some(watts) = self.detector.running(LoadKind::Geyser).map(|running| running.watts) else {
            self.claim = None;
            return None;
        };
        let load = fresh.filter(|_| now >= at + Duration::seconds(GEYSER_SETTLE_SECONDS))?;
        if load >= watts - tolerance(watts) {
            self.claim = None;
            return None;
        }
        if misses + 1 < CLAIM_MISSES {
            self.claim = Some((at, misses + 1));
            return None;
        }
        self.claim = None;
        self.holds.clear();
        let was = self.detector.running.remove(&LoadKind::Geyser);
        if self.drop_rejected(was.as_ref(), input) {
            return None;
        }
        if self.hot_plausible(now, config) || self.hot_lately(now) {
            self.elements.mark_hot(geyser_elements(watts, config), now);
            return None;
        }
        if let Some(selected) = geyser_elements(watts, config) {
            self.elements.set(selected, now, format!("you said it's on; the load doesn't show it drawing"));
        }
        Some(Notice::action(
            GEYSER_TITLE,
            format!("You said the geyser is on at {watts:.0} W, but the whole house only uses {load:.0} W, so it isn't drawing. The app takes it as switched on: check its panel."),
        ))
    }

    pub(super) fn hot_lately(&self, now: NaiveDateTime) -> bool {
        self.last_hot_at.is_some_and(|at| now - at < Duration::hours(BOOST_HOT_SKIP_HOURS))
    }

    pub(super) fn watch_stranger(&mut self, rise: Option<(f64, f64)>, now: NaiveDateTime, input: &LoadsInput) {
        if self.geyser_unsure() || self.detector.running(LoadKind::Geyser).is_some() || !powered(input) {
            self.geyser.stranger = None;
            return;
        }
        if let Some((since, watts, before)) = self.geyser.stranger {
            let Some(load) = input.load_w else { return };
            if load < before + watts - tolerance(watts) {
                self.geyser.stranger = None;
            } else if now - since >= Duration::minutes(STRANGER_MINUTES) {
                self.geyser.stranger = None;
                self.geyser.stranger_w = Some(watts);
                self.elements.doubt(now, format!("about {watts:.0} W has been on since {} that the app can't place, and it could be the geyser", clock_time(since)));
            }
            return;
        }
        self.geyser.stranger = rise.map(|(watts, before)| (now, watts, before));
    }

    pub(super) fn verify_restored(&mut self, now: NaiveDateTime, input: &LoadsInput, fresh: bool) {
        let Some(was_drawing) = self.geyser.verify_restore else { return };
        let Some(load) = input.load_w.filter(|_| fresh && self.geyser.readings_seen >= 1) else { return };
        self.geyser.verify_restore = None;
        if self.geyser_unsure() || self.detector.running(LoadKind::Geyser).is_some() || self.geyser.pending.is_some() {
            return;
        }
        let config = input.config;
        let low = config.geyser_low_watts.min(config.geyser_high_watts);
        match self.selected_on() {
            Some(selected) if was_drawing && !self.elements.hot => {
                let watts = element_watts(selected, config);
                if load < watts - tolerance(watts) {
                    self.elements.doubt(now, format!("it was heating before the app restarted, and the whole house now uses only {load:.0} W"));
                } else {
                    self.detector.running.insert(LoadKind::Geyser, Running { watts, since: now });
                }
            }
            None if self.geyser.hidden_w >= low - tolerance(low) => {
                self.geyser.stranger = Some((now, self.geyser.hidden_w, load - self.geyser.hidden_w));
            }
            _ => {}
        }
    }

    pub(super) fn left_over(&self, input: &LoadsInput) -> Option<f64> {
        let load = input.load_w?;
        let running: f64 = self.detector.running.iter().filter(|(kind, _)| **kind != LoadKind::Geyser).map(|(_, running)| running.watts).sum();
        let named: f64 = self.others.iter().map(|other| other.watts).sum();
        let cooking = self.hotplate.running.as_ref().map_or(0.0, |_| self.hotplate.pick.map_or(input.config.hotplate_watts, |(picked, _)| picked));
        let usual = (input.typical_load)(input.now.hour()).unwrap_or(0.0);
        Some((load - running - named - cooking - usual).max(0.0))
    }

    pub(super) fn powered_left(&self, input: &LoadsInput) -> f64 {
        self.left_over(input).filter(|_| powered(input)).unwrap_or(0.0)
    }

    pub(super) fn check_reading_age(&mut self, input: &LoadsInput) {
        let draw = input.battery_w.filter(|_| !input.no_battery).map(|watts| -watts);
        let disagrees = input.load_w.zip(draw).is_some_and(|(load, draw)| {
            let explained = (load - input.pv_w.unwrap_or(0.0)).max(0.0) / INVERTER_EFFICIENCY;
            element_room(draw - explained, input.config)
        });
        if disagrees {
            self.geyser.doubted_load = input.load_w;
        } else if self.geyser.doubted_load != input.load_w {
            self.geyser.doubted_load = None;
        }
        self.geyser.load_outdated = disagrees || self.geyser.doubted_load.is_some();
    }

    pub(super) fn drop_rejected(&mut self, was: Option<&Running>, input: &LoadsInput) -> bool {
        let (now, config) = (input.now, input.config);
        if let Some(was) = was.filter(|_| self.geyser.load_outdated && powered(input)) {
            self.detector.running.insert(LoadKind::Geyser, was.clone());
            return true;
        }
        let left = self.powered_left(input);
        if !element_room(left, config) {
            return false;
        }
        if self.geyser_unsure() {
            return true;
        }
        let before = self.selected_on().or_else(|| was.and_then(|running| geyser_elements(running.watts, config)));
        match before.and_then(|on| fitting(left, on, config)) {
            Some(elements) => {
                let watts = element_watts(elements, config);
                let since = was.map_or(now, |running| running.since);
                self.detector.running.insert(LoadKind::Geyser, Running { watts, since });
                if self.elements.selected == Some(elements) {
                    self.elements.hot = false;
                } else {
                    self.elements.set(elements, now, format!("about {left:.0} W of the load is still unexplained, so it's taken as on at {watts:.0} W"));
                }
            }
            None => {
                self.detector.running.remove(&LoadKind::Geyser);
                self.elements.doubt(now, format!("the load fell, but about {left:.0} W is still unexplained, so the geyser may still be on"));
            }
        }
        true
    }

    pub(super) fn split_rise(&mut self, input: &LoadsInput, fresh: Option<f64>, changes: &mut Vec<Change>, infos: &mut Vec<Notice>) {
        let (now, config) = (input.now, input.config);
        let Some((GeyserIntent::On(target), _, _)) = self.geyser.pending else { return };
        let Some((load, before)) = fresh.zip(self.geyser.on_sent.as_ref().map(|(before, _)| *before)) else { return };
        let believed = self.geyser.sent_running.unwrap_or(0.0);
        let higher = self.detector.running(LoadKind::Geyser).map(|running| running.watts);
        if let Some(higher) = higher.filter(|higher| either_rise(*higher, target, load - before, believed, config)) {
            self.hold_either(now, target, higher, load - before, believed, config, infos);
            changes.retain(|change| change.kind() != LoadKind::Geyser);
        }
    }

    pub(super) fn hold_either(&mut self, now: NaiveDateTime, target: f64, higher: f64, rise: f64, believed: f64, config: &AutomationConfig, infos: &mut Vec<Notice>) {
        let Some(elements) = geyser_elements(target, config) else { return };
        let extra = rise - (target - believed);
        let since = self.detector.running(LoadKind::Geyser).map_or(now, |running| running.since);
        self.detector.running.insert(LoadKind::Geyser, Running { watts: higher, since });
        self.detector.unplaced = Some((now, extra));
        self.geyser.pending = None;
        self.geyser.judge = None;
        self.geyser.on_sent = None;
        self.geyser.manual_sent = None;
        self.geyser.either = Some((target, extra));
        self.geyser.checked(now, CheckState::NotConfirmed, format!("The load rose {rise:.0} W, more than {target:.0} W explains."));
        self.elements.set(elements, now, format!("the load rose {rise:.0} W after the press: {target:.0} W and another appliance, or {higher:.0} W"));
        self.elements.unsure = true;
        infos.push(Notice::info(
            GEYSER_TITLE,
            format!(
                "The load rose {rise:.0} W after the press. The geyser may be at {target:.0} W with another appliance, or at {higher:.0} W, so the app presses nothing until it knows."
            ),
        ));
    }

    pub(super) fn settle_either(&mut self, input: &LoadsInput, previous: Option<f64>, fresh: Option<f64>, changes: &mut Vec<Change>, infos: &mut Vec<Notice>) {
        let (now, config) = (input.now, input.config);
        let Some((target, extra)) = self.geyser.either else { return };
        if !self.elements.unsure {
            self.geyser.either = None;
            return;
        }
        let Some((load, before)) = fresh.zip(previous) else { return };
        let fell = before - load;
        let Some(elements) = geyser_elements(target, config) else { return };
        let fits = geyser_elements(self.powered_left(input), config) == Some(elements);
        if fell < MIN_STEP_W || (fell - extra).abs() > tolerance(extra) || !fits {
            return;
        }
        let since = self.detector.running(LoadKind::Geyser).map_or(now, |running| running.since);
        self.detector.running.insert(LoadKind::Geyser, Running { watts: target, since });
        changes.retain(|change| change.kind() != LoadKind::Geyser);
        self.geyser.either = None;
        self.geyser.unknown = false;
        self.elements.set(elements, now, format!("the other appliance went off and the load shows the geyser at {target:.0} W"));
        self.geyser.checked(now, CheckState::Confirmed, format!("The load shows it drawing {target:.0} W."));
        infos.push(Notice::info(GEYSER_TITLE, format!("The other appliance went off: the geyser is on at {target:.0} W.")));
    }

    pub(super) fn still_room(&mut self, now: NaiveDateTime, config: &AutomationConfig, notify: &mut Vec<Notice>) -> bool {
        let left = self.geyser.left_w;
        if !element_room(left, config) {
            return false;
        }
        let seems = match geyser_elements(left, config) {
            Some(elements) => {
                self.elements.set(elements, now, String::new());
                format!("{:.0} W seems still on", element_watts(elements, config))
            }
            None => "it may still be on".to_string(),
        };
        self.elements.doubt(now, format!("about {left:.0} W is still on after the press to switch it off"));
        self.detector.running.remove(&LoadKind::Geyser);
        self.geyser.pending = None;
        self.geyser.redo_off = None;
        self.geyser.idle_off = false;
        self.geyser.manual_sent = None;
        self.geyser.checked(now, CheckState::NotConfirmed, format!("About {left:.0} W is still on after the press."));
        self.geyser.asked_unsure_on = Some(now.date());
        if !self.geyser.in_day && now.hour() >= 12 {
            self.geyser.evening_asked_on = Some(now.date());
        }
        notify.push(Notice::action(
            GEYSER_TITLE,
            format!("Not confirmed off: about {left:.0} W is still on, so {seems}. Say on the Devices page, or switch it off at its panel."),
        ));
        true
    }

    pub(super) fn may_be_geyser(&self, watts: f64) -> bool {
        self.geyser.name_guard.is_some_and(|(low, high)| [low, high, low + high].into_iter().any(|level| (watts - level).abs() <= tolerance(level)))
    }

    pub(super) fn heard_remote(&mut self, heard: NaiveDateTime, button: Option<Button>, now: NaiveDateTime) -> Option<Button> {
        let same = Duration::seconds(HEARD_SAME_PRESS_SECONDS);
        let own = self.geyser.last_sent_at.is_some_and(|sent| (heard - sent).num_seconds().abs() <= 30);
        if own || self.geyser.remote_seen.is_some_and(|seen| heard <= seen + same) {
            return None;
        }
        self.geyser.remote_seen = Some(heard);
        self.geyser.redo_off = None;
        self.geyser.idle_elements = None;
        if matches!(button, Some(Button::TempUp | Button::TempDown)) {
            return None;
        }
        let late = self.elements.hot && self.elements.at.is_some_and(|at| heard <= at && at - heard <= Duration::minutes(HANDOFF_MINUTES));
        if !late && self.elements.at.is_some_and(|at| heard <= at + same) {
            return None;
        }
        self.by = Some((By::Remote, now));
        let flip = match button {
            Some(Button::W800) => Some((true, false)),
            Some(Button::W1200) => Some((false, true)),
            _ => None,
        };
        let element = button.filter(|_| flip.is_some());
        let (Some(flip), Some((low, high))) = (flip, self.elements.selected) else {
            self.geyser.remote_off = Some(heard);
            self.elements.doubt(heard, format!("a button was pressed on the remote at {}", clock_time(heard)));
            return element;
        };
        let after = (low ^ flip.0, high ^ flip.1);
        let removed = (low && flip.0) || (high && flip.1);
        let unsure = self.elements.unsure;
        if late && self.geyser_heated_at == self.elements.at {
            self.geyser_heated_at = None;
            self.last_hot_at = None;
        }
        let label = button.map_or("", |button| button.label());
        self.elements.set(after, heard, format!("{label} pressed on the remote"));
        self.elements.unsure = unsure;
        self.claim = None;
        if removed {
            self.geyser.remote_off = Some(heard);
            self.holds.retain(|hold| Some(hold.button) != button);
            if !after.0 && !after.1 && !unsure {
                self.hold_off(heard);
            }
            None
        } else {
            self.geyser.remote_off = None;
            self.release_hold();
            element
        }
    }

    pub(super) fn handed_off(&self, now: NaiveDateTime) -> bool {
        self.geyser.remote_off.is_some_and(|at| now - at <= Duration::minutes(HANDOFF_MINUTES))
    }

    pub(super) fn remote_recent(&self, now: NaiveDateTime) -> bool {
        self.geyser.remote_seen.is_some_and(|at| {
            now - at <= Duration::minutes(HANDOFF_MINUTES) && self.geyser.seen_change_at.is_none_or(|change| change < at)
        })
    }

    pub(super) fn geyser_dropped(&mut self, watts: Option<f64>, input: &LoadsInput, evening_run: bool, stale: bool) -> Option<Notice> {
        let config = input.config;
        let now = input.now;
        let at = clock_time(now);
        let night = !input.daytime || now >= input.sunset;
        let drawn = watts.and_then(|watts| geyser_elements(watts, config));
        let low = geyser_elements(config.geyser_low_watts.min(config.geyser_high_watts), config);
        let info = |body: String| Some(Notice::info(GEYSER_TITLE, body));
        if self.handed_off(now) && (self.selected_on().is_none() || self.elements.unsure) {
            self.claim = None;
            self.holds.clear();
            self.elements.set((false, false), now, "it was switched off on the remote".into());
            if self.held_until(now).is_none() {
                self.hold_off(now);
            }
            return info(format!("The geyser was switched off with the remote at {at}: the app leaves it off for an hour."));
        }
        if self.geyser_unsure() {
            return None;
        }
        if stale {
            self.elements.doubt(now, format!("it was no longer drawing at {at}, after readings that were out of date"));
            return None;
        }
        let powerless = input.grid_on == Some(false) && !input.remote_ready;
        if evening_run && (input.grid_on == Some(false) || !input.remote_ready || input.smart_load_on) {
            self.geyser.topups.evening.cut = true;
            return info(format!(
                "The geyser lost power at {at} with the grid or smart load. The evening top-up carries on when power is back and at least {} minutes remain.",
                topups::EVENING_RESUME_MINUTES
            ));
        }
        if evening_run {
            self.geyser.topups.evening.done = true;
            self.geyser.night_done = Some(night_of(now) + Duration::days(1));
            self.last_hot_at = Some(now);
            self.elements.mark_hot(drawn.or(low), now);
            return info(format!("Evening top-up done: the thermostat cut the geyser out at {at}."));
        }
        if input.smart_load_on || powerless {
            return None;
        }
        if input.daytime && self.geyser.topups.sun.since.is_some() && !self.geyser.topups.sun.ended {
            let sun = &mut self.geyser.topups.sun;
            sun.ended = true;
            sun.since = None;
            sun.weak_since = None;
            self.elements.mark_hot(drawn.or(low), now);
            return info(format!("Late top-up done: the thermostat cut the geyser out at {at}, so the water goes into the night at its top temperature."));
        }
        if self.boost.running.is_some() {
            self.elements.mark_hot(drawn.or(low), now);
            return info(format!("The thermostat cut the geyser out at {at} during the cold-night boost: the water is hot."));
        }
        let enough = self.hot_plausible(now, config);
        if night && self.geyser.night_for.is_some_and(|morning| self.geyser.night_done != Some(morning)) {
            if !enough {
                let why = self.not_hot_yet(now, config);
                self.elements.doubt(now, format!("it stopped at {at}, though {why}"));
                return info(format!("The geyser stopped at {at}, but {why}."));
            }
            let morning = if now.hour() >= 12 { now.date() + Duration::days(1) } else { now.date() };
            self.geyser.night_done = Some(morning);
            self.last_hot_at = Some(now);
            if now.date() == morning {
                self.geyser_heated_at = Some(now);
            }
            self.elements.mark_hot(drawn.or(low), now);
            return info(format!("Hot: the thermostat cut the geyser out at {at}."));
        }
        let kwh = self.geyser_delivered_wh / 1000.0;
        let told = format!(
            "The geyser went off at {at} ({kwh:.1} kWh today): taken as its thermostat, so the water is hot. If you switched it off, say what the geyser is doing on the Devices page."
        );
        if drawn.is_some() && self.geyser.burst_day && (self.geyser.burst_run.is_some() || !self.holds.is_empty()) && enough {
            if let Some(slot) = self.geyser.burst_run.and_then(|index| self.geyser.bursts.get_mut(index)) {
                slot.closed = true;
            }
            self.geyser.burst_run = None;
            self.holds.clear();
            self.last_hot_at = Some(now);
            self.elements.mark_hot(drawn, now);
            return info(told);
        }
        if !enough {
            let why = self.not_hot_yet(now, config);
            if input.daytime && watts.is_some() {
                self.elements.set((false, false), now, format!("the geyser stopped at {at} with no press from the app, and it can't be told from its thermostat"));
            }
            self.elements.doubt(now, format!("the geyser stopped at {at} with no press from the app, and it can't be told from its thermostat"));
            return info(format!(
                "The geyser went off at {at}, but {why}: taken as switched off by hand. The app isn't sure it wasn't the thermostat, so it checks again before acting on it."
            ));
        }
        let message = if self.geyser_heated_at.is_none() && input.daytime {
            self.geyser_heated_at = Some(now);
            self.last_hot_at = Some(now);
            Some(told)
        } else if self.geyser.reheat_since.take().is_some() {
            self.geyser.reheated_at = Some(now);
            Some(format!("Topped up: the thermostat cut the geyser out again at {at}, so the tank goes into the night at its top temperature."))
        } else {
            None
        };
        self.elements.mark_hot(drawn.or(low), now);
        message.and_then(info)
    }

    pub(super) fn geyser_now(&mut self, now: NaiveDateTime, running: Option<f64>, config: &AutomationConfig) -> GeyserNow {
        let selected = self.selected_on();
        let (kind, watts) = if self.geyser_unsure() {
            (NowKind::Unsure, None)
        } else if let Some(watts) = running.or_else(|| selected.map(|on| element_watts(on, config))) {
            (NowKind::On, Some(watts))
        } else {
            (NowKind::Off, None)
        };
        let hot = match kind {
            NowKind::On => running.is_none() && self.elements.hot,
            NowKind::Off => self.geyser_heated_at.is_some(),
            NowKind::Unsure => false,
        };
        let same = self.seen.as_ref().is_some_and(|seen| seen.kind == kind && seen.watts == watts && seen.hot == hot);
        if !same {
            let by = self.by.filter(|(_, at)| now - *at <= Duration::minutes(BY_FRESH_MINUTES)).map(|(by, _)| by);
            self.seen = Some(GeyserNow { kind, watts, hot, by, since: Some(now) });
        }
        self.seen.clone().unwrap_or_default()
    }
}
