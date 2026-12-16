use chrono::{Duration, NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};

use super::{clock_time, level_text, LoadPhase, Running, Verdict, GEYSER_DRAIN_ACT_W, GEYSER_SUN_DRAIN_W};
use crate::automation::config::AutomationConfig;

pub(super) const SUN_FROM: (u32, u32) = (15, 15);
pub(super) const SUN_END_BEFORE_SUNSET_MINUTES: i64 = 30;
pub(super) const SUN_MIN_START_MINUTES: i64 = 10;
pub(super) const SUN_FADE_MINUTES: i64 = 3;
pub(super) const EVENING_FROM: (u32, u32) = (21, 30);
pub(super) const EVENING_UNTIL: (u32, u32) = (22, 45);
pub(super) const EVENING_RESUME_MINUTES: i64 = 10;
pub(super) const EVENING_BACK_MINUTES: i64 = 3;
pub(super) const EVENING_GRID_UNKNOWN_MINUTES: i64 = 5;
pub(super) const WANTS_FRESH_MINUTES: i64 = 3;
pub(super) const RESOLVE_ALERTED: u8 = 9;

#[derive(Debug, Clone, Copy, Default)]
pub struct TopUpInput {
    pub sun: bool,
    pub evening: bool,
    pub mode_hold: bool,
    pub mode_settling: bool,
    pub night_probe: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeyserTopups {
    pub sun: bool,
    pub evening: bool,
}

impl GeyserTopups {
    pub fn first_run(existing_install: bool) -> Self {
        Self { sun: !existing_install, evening: false }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct SunTopUp {
    pub(super) checked_on: Option<NaiveDate>,
    pub(super) declined: bool,
    pub(super) since: Option<NaiveDateTime>,
    pub(super) weak_since: Option<NaiveDateTime>,
    pub(super) ended: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct EveningRun {
    pub(super) since: Option<NaiveDateTime>,
    pub(super) done: bool,
    pub(super) cut: bool,
    pub(super) yielded: bool,
    pub(super) back_since: Option<NaiveDateTime>,
    pub(super) wants_at: Option<NaiveDateTime>,
    pub(super) grid_unknown_since: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct TopUps {
    pub(super) sun: SunTopUp,
    pub(super) evening: EveningRun,
}

pub(super) fn at(date: NaiveDate, time: (u32, u32)) -> NaiveDateTime {
    date.and_hms_opt(time.0, time.1, 0).unwrap_or_else(|| date.and_time(chrono::NaiveTime::MIN))
}

pub(super) fn sun_end(sunset: NaiveDateTime) -> NaiveDateTime {
    sunset - Duration::minutes(SUN_END_BEFORE_SUNSET_MINUTES)
}

pub(super) struct SunFacts {
    pub spare: f64,
    pub full: bool,
    pub explained: bool,
    pub draining: bool,
    pub busy: bool,
}

pub(super) struct SunCall<'a> {
    pub now: NaiveDateTime,
    pub end: NaiveDateTime,
    pub running: Option<&'a Running>,
    pub pending: bool,
    pub enabled: bool,
    pub skipped: bool,
    pub hot: bool,
    pub reheat_open: bool,
    pub sun: SunFacts,
    pub config: &'a AutomationConfig,
}

fn verdict(phase: LoadPhase, note: String, watts: Option<f64>) -> Verdict {
    Verdict { phase, note, watts, slot: None }
}

pub(super) fn sun_topup(state: &mut SunTopUp, call: &SunCall) -> Option<Verdict> {
    let today = call.now.date();
    let from = at(today, SUN_FROM);
    let low = call.config.geyser_low_watts.min(call.config.geyser_high_watts);
    let level = level_text(low, call.config);
    let end_text = clock_time(call.end);
    if state.since.is_some() && call.running.is_some() {
        if !call.enabled {
            return None;
        }
        if call.skipped {
            state.ended = true;
            return Some(verdict(LoadPhase::Stop, "Not today: the late top-up is stopped.".into(), None));
        }
        if call.now >= call.end {
            state.ended = true;
            return Some(verdict(LoadPhase::Stop, format!("The late top-up window ended at {end_text}: geyser off."), None));
        }
        let carries = !call.sun.draining && call.running.is_some_and(|running| running.watts <= call.sun.spare + GEYSER_SUN_DRAIN_W);
        if carries {
            state.weak_since = None;
        } else {
            let weak = *state.weak_since.get_or_insert(call.now);
            if call.now - weak >= Duration::minutes(SUN_FADE_MINUTES) {
                state.ended = true;
                return Some(verdict(LoadPhase::Stop, "Late top-up stopped: the spare sun can't carry it any more.".into(), None));
            }
        }
        return Some(verdict(
            LoadPhase::Running,
            format!("Late top-up at {level} on spare sun, until about {end_text} or when the thermostat cuts out."),
            None,
        ));
    }
    if call.enabled && call.now >= from && call.now < call.end && state.checked_on != Some(today) {
        state.checked_on = Some(today);
        state.declined = call.running.is_some() || call.pending;
    }
    let open = call.enabled
        && !call.skipped
        && call.hot
        && !call.reheat_open
        && !state.declined
        && !state.ended
        && call.running.is_none()
        && !call.pending
        && call.now >= from
        && call.end - call.now >= Duration::minutes(SUN_MIN_START_MINUTES);
    let sun = &call.sun;
    (open && sun.full && sun.explained && !sun.draining && !sun.busy && sun.spare >= low).then(|| {
        verdict(
            LoadPhase::Ready,
            format!(
                "The water is hot already, and the battery is full with about {:.0} W of spare sun: topping it up at {level} until about {end_text} so it stays warmer overnight.",
                sun.spare
            ),
            Some(low),
        )
    })
}

pub(super) fn sun_hint(state: &SunTopUp, now: NaiveDateTime, end: NaiveDateTime) -> Option<String> {
    let from = at(now.date(), SUN_FROM);
    let open = !state.ended && !state.declined && now < end - Duration::minutes(SUN_MIN_START_MINUTES);
    open.then(|| format!(" From {} to {} it tops up once more on spare sun, when the battery is full.", clock_time(from.max(now)), clock_time(end)))
}

pub(super) struct EveningCall<'a> {
    pub now: NaiveDateTime,
    pub enabled: bool,
    pub running: Option<&'a Running>,
    pub grid_on: Option<bool>,
    pub solar_mode: bool,
    pub battery_w: Option<f64>,
    pub mode_hold: bool,
    pub mode_settling: bool,
    pub level_sure: bool,
    pub remote_ready: bool,
    pub config: &'a AutomationConfig,
}

pub(super) struct EveningVerdict {
    pub verdict: Verdict,
    pub stop_now: bool,
}

pub(super) fn evening_window(date: NaiveDate) -> (NaiveDateTime, NaiveDateTime) {
    (at(date, EVENING_FROM), at(date, EVENING_UNTIL))
}

pub(super) fn evening_valid(state: &EveningRun, now: NaiveDateTime, enabled: bool) -> bool {
    let (from, until) = evening_window(now.date());
    enabled
        && !state.done
        && !state.yielded
        && state.since.is_some()
        && now >= from
        && until - now >= Duration::minutes(EVENING_RESUME_MINUTES)
}

pub(super) fn evening_run(state: &mut EveningRun, call: &EveningCall) -> Option<EveningVerdict> {
    let (from, until) = evening_window(call.now.date());
    let in_window = call.now >= from && call.now < until;
    if !in_window || !call.enabled || state.done {
        return None;
    }
    if call.mode_hold {
        state.yielded = true;
    }
    let low = call.config.geyser_low_watts.min(call.config.geyser_high_watts);
    let level = level_text(low, call.config);
    let until_text = clock_time(until);
    let remaining = until - call.now;
    let stop = |note: String, watts: Option<f64>, now: bool| Some(EveningVerdict { verdict: verdict(LoadPhase::Stop, note, watts), stop_now: now });
    let say = |phase: LoadPhase, note: String, watts: Option<f64>| Some(EveningVerdict { verdict: verdict(phase, note, watts), stop_now: false });
    if state.yielded {
        return match call.running {
            Some(_) => stop("You switched the inverter's mode yourself, so the evening top-up is stopped: geyser off.".into(), None, true),
            None => say(LoadPhase::Waiting, "You took over the inverter's mode, so the app skips the evening top-up tonight.".into(), None),
        };
    }
    state.wants_at = (call.remote_ready || state.since.is_some()).then_some(call.now);
    let grid_off = call.grid_on == Some(false);
    state.grid_unknown_since = if call.running.is_some() && call.grid_on.is_none() { Some(state.grid_unknown_since.unwrap_or(call.now)) } else { None };
    let grid_lost = state.grid_unknown_since.is_some_and(|since| call.now - since >= Duration::minutes(EVENING_GRID_UNKNOWN_MINUTES));
    if state.since.is_some() && state.cut && call.running.is_none() && call.remote_ready && call.grid_on == Some(true) {
        let back = *state.back_since.get_or_insert(call.now);
        if call.now - back >= Duration::minutes(EVENING_BACK_MINUTES) {
            state.done = true;
            return None;
        }
    } else {
        state.back_since = None;
    }
    match call.running {
        Some(_) if grid_off => stop("The grid is off: geyser off so the battery isn't used. The evening top-up carries on if the grid is back with time left.".into(), None, true),
        Some(_) if grid_lost => {
            stop(format!("The grid can't be read for {EVENING_GRID_UNKNOWN_MINUTES} minutes: geyser off so the battery isn't used. The evening top-up carries on when the grid is known to be on."), None, true)
        }
        Some(_) if call.battery_w.is_some_and(|watts| watts < -GEYSER_DRAIN_ACT_W) => {
            stop("The battery is carrying the geyser: geyser off at once, the evening top-up runs on the grid only.".into(), None, true)
        }
        Some(_) if !call.solar_mode && !call.mode_settling => {
            stop("The inverter isn't in Solar mode, so the battery would carry the geyser: geyser off.".into(), None, true)
        }
        Some(running) if running.watts > low + 1.0 => stop(format!("The evening top-up heats at {level} only."), Some(low), false),
        Some(_) if state.cut && remaining < Duration::minutes(EVENING_RESUME_MINUTES) => {
            stop(format!("The power came back with less than {EVENING_RESUME_MINUTES} minutes left: geyser off."), None, true)
        }
        Some(_) => say(
            LoadPhase::Running,
            format!("Evening top-up on the grid at {level}, in Solar mode, until the thermostat cuts out or {until_text}."),
            None,
        ),
        None if grid_off => say(
            LoadPhase::Waiting,
            format!("Evening top-up waits: the grid is off (load-shedding), so the battery isn't used. It starts when the grid returns if {EVENING_RESUME_MINUTES} minutes remain before {until_text}."),
            None,
        ),
        None if state.since.is_some() && state.cut => say(
            LoadPhase::Waiting,
            "The geyser lost power with the grid: it carries on by itself when power is back, and the app checks it then.".into(),
            None,
        ),
        None if call.grid_on.is_none() => say(
            LoadPhase::Waiting,
            "Evening top-up waits: the app can't read whether the grid is on, and it only heats on the grid.".into(),
            None,
        ),
        None if !call.level_sure => say(
            LoadPhase::Waiting,
            "Evening top-up waits: the app isn't sure which of the geyser's elements are on and checks that first.".into(),
            None,
        ),
        None if !call.solar_mode => say(
            LoadPhase::Waiting,
            format!("Evening top-up: switching the inverter to Solar first so the grid, not the battery, carries the geyser (until {until_text})."),
            None,
        ),
        None if remaining < Duration::minutes(EVENING_RESUME_MINUTES) => {
            say(LoadPhase::Waiting, format!("Too little time left for the evening top-up before {until_text}."), None)
        }
        None if !call.remote_ready => say(LoadPhase::Waiting, "Evening top-up waits: the ESP32 isn't answering.".into(), None),
        None => say(
            LoadPhase::Ready,
            format!("Evening top-up: heating on the grid at {level} until the thermostat cuts out or {until_text}, so there is warm water in the morning."),
            Some(low),
        ),
    }
}
