use chrono::{Duration, NaiveDate, NaiveDateTime, Timelike};
use serde::{Deserialize, Serialize};

use super::*;
use crate::automation::history;

pub(super) const BOOST_MINUTES: i64 = 15;
const START_WINDOW_MINUTES: i64 = 20;
const FIRST_DEFAULT: (u32, u32) = (4, 0);
pub(super) const SECOND_AT: (u32, u32) = (6, 0);
const SECOND_LATEST: (u32, u32) = (7, 0);
const HISTORY_NIGHTS: i64 = 14;
const MIN_HISTORY_NIGHTS: usize = 4;
const USUAL_NIGHTS: usize = 7;
const BEFORE_OUTAGE_MINUTES: i64 = BOOST_MINUTES + 20;
const EVENING_SKIP_MINUTES: i64 = 120;
const NEAR_MINUTES: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GeyserBoost {
    pub enabled: bool,
    pub below_c: f64,
}

impl Default for GeyserBoost {
    fn default() -> Self {
        Self { enabled: false, below_c: 10.0 }
    }
}

impl GeyserBoost {
    pub fn first_run(existing_install: bool) -> Self {
        Self { enabled: !existing_install, ..Self::default() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct BoostState {
    pub(super) night: Option<NaiveDate>,
    pub(super) done: [bool; 2],
    pub(super) running: Option<(usize, NaiveDateTime)>,
    pub(super) wants_at: Option<NaiveDateTime>,
    pub(super) waited_grid: bool,
    pub(super) evening_finished: Option<NaiveDateTime>,
}

impl BoostState {
    pub(super) fn stop(&mut self) {
        self.running = None;
        self.wants_at = None;
    }

    pub(super) fn until(&self) -> Option<NaiveDateTime> {
        self.running.map(|(_, since)| since + Duration::minutes(BOOST_MINUTES))
    }

    fn turn_to(&mut self, night: NaiveDate) {
        if self.night != Some(night) && self.running.is_none() {
            *self = BoostState { night: Some(night), evening_finished: self.evening_finished, ..BoostState::default() };
        }
    }
}

fn clock(date: NaiveDate, time: (u32, u32)) -> NaiveDateTime {
    topups::at(date, time)
}

/// Four in the morning, or just before the grid usually goes when it is
/// usually off by then. `night` is the date of the evening before.
pub(super) fn first_boost_at(night: NaiveDate, samples: &[Sample]) -> NaiveDateTime {
    let default = clock(night + Duration::days(1), FIRST_DEFAULT);
    let since = clock(night - Duration::days(HISTORY_NIGHTS), (12, 0));
    let near = Duration::minutes(NEAR_MINUTES);
    let outages = history::outages(samples, since);
    let (mut known, mut off) = (0, 0);
    let mut starts: Vec<i64> = Vec::new();
    for back in 1..=HISTORY_NIGHTS {
        let evening = night - Duration::days(back);
        let four = clock(evening + Duration::days(1), FIRST_DEFAULT);
        let from = samples.partition_point(|sample| sample.at < four - near);
        let grid: Vec<bool> = samples[from..].iter().take_while(|sample| sample.at <= four + near).filter_map(|sample| sample.grid_on).collect();
        if grid.is_empty() {
            continue;
        }
        known += 1;
        if grid.iter().filter(|on| !**on).count() * 2 < grid.len() {
            continue;
        }
        off += 1;
        let midnight = (evening + Duration::days(1)).and_time(chrono::NaiveTime::MIN);
        let outage = outages.iter().find(|outage| {
            let end = outage.start + Duration::minutes(outage.minutes.round() as i64);
            outage.start >= clock(evening, (20, 0)) && outage.start <= four && end >= four
        });
        if let Some(outage) = outage.filter(|_| starts.len() < USUAL_NIGHTS) {
            starts.push((outage.start - midnight).num_minutes());
        }
    }
    if known < MIN_HISTORY_NIGHTS || off * 2 < known || starts.is_empty() {
        return default;
    }
    starts.sort_unstable();
    let median = starts[starts.len() / 2];
    (night + Duration::days(1)).and_time(chrono::NaiveTime::MIN) + Duration::minutes(median - BEFORE_OUTAGE_MINUTES)
}

pub(super) struct BoostCall<'a> {
    pub input: &'a LoadsInput<'a>,
    pub running: Option<&'a Running>,
    pub free: bool,
    pub allowed: bool,
    pub held: bool,
    pub hot: bool,
}

pub(super) fn boost_call(state: &mut BoostState, call: &BoostCall) -> Option<Verdict> {
    let input = call.input;
    let config = input.config;
    let now = input.now;
    let today = now.date();
    let night = if now.hour() >= 12 { today } else { today - Duration::days(1) };
    state.turn_to(night);
    state.wants_at = None;
    let low = config.geyser_low_watts.min(config.geyser_high_watts);
    let skipped = input.geyser_skip_on == Some(night) || input.geyser_skip_on == Some(today) || call.held;
    let verdict = |phase: LoadPhase, note: String, watts: Option<f64>| Some(Verdict { phase, note, watts, slot: None });
    if let Some((_, since)) = state.running {
        let until = since + Duration::minutes(BOOST_MINUTES);
        if input.grid_on == Some(false) {
            return verdict(LoadPhase::Stop, "The grid went off: the cold-night boost stops, so the battery isn't used.".into(), None);
        }
        if !input.solar_mode {
            return verdict(LoadPhase::Stop, "The inverter went back to the battery: the cold-night boost stops.".into(), None);
        }
        if now >= until {
            return verdict(LoadPhase::Stop, format!("The {BOOST_MINUTES} minute cold-night boost is over: geyser off."), None);
        }
        if skipped || !input.boost.enabled || !call.allowed {
            return verdict(LoadPhase::Stop, "The cold-night boost is stopped: geyser off.".into(), None);
        }
        state.wants_at = Some(now);
        return verdict(LoadPhase::Running, format!("Very cold night: warming on the grid until {}.", clock_time(until)), None);
    }
    let cold = input.forecast.and_then(|forecast| forecast.night_min_temp(night)).is_some_and(|min| min <= input.boost.below_c);
    if !input.boost.enabled || !call.allowed || !cold {
        return None;
    }
    let six = clock(night + Duration::days(1), SECOND_AT);
    if now >= six && now < six + Duration::minutes(START_WINDOW_MINUTES) && input.grid_on == Some(false) {
        state.waited_grid = true;
    }
    let second_until = if state.waited_grid { clock(night + Duration::days(1), SECOND_LATEST) } else { six + Duration::minutes(START_WINDOW_MINUTES) };
    let first = first_boost_at(night, input.history);
    let due = if !state.done[1] && now >= six && now <= second_until {
        1
    } else if !state.done[0] && now >= first && now < first + Duration::minutes(START_WINDOW_MINUTES) {
        0
    } else {
        return None;
    };
    if call.hot {
        state.done[due] = true;
        return None;
    }
    if due == 0 && state.evening_finished.is_some_and(|at| at <= now && first - at <= Duration::minutes(EVENING_SKIP_MINUTES)) {
        state.done[0] = true;
        return None;
    }
    if skipped || !call.free || call.running.is_some() || input.grid_on != Some(true) || !input.remote_ready {
        return None;
    }
    state.wants_at = Some(now);
    if !input.solar_mode {
        return verdict(LoadPhase::Waiting, "Cold-night boost: switching the inverter to Solar first so the grid carries the geyser.".into(), None);
    }
    verdict(LoadPhase::Ready, format!("Very cold night: warming the water on the grid for {BOOST_MINUTES} minutes."), Some(low))
}

pub(super) fn started(state: &mut BoostState, now: NaiveDateTime) {
    let six = state.night.map(|night| clock(night + Duration::days(1), SECOND_AT));
    let slot = usize::from(six.is_some_and(|six| now >= six));
    state.done[slot] = true;
    state.running = Some((slot, now));
}
