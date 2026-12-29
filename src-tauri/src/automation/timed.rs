use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use chrono::{Duration, NaiveDateTime};
use serde::{Deserialize, Serialize};

pub const DEFAULT_GRID_SOC: f64 = 80.0;
pub const DEFAULT_GRID_MINUTES: u32 = 180;
const MAX_MINUTES: u32 = 24 * 60;
const GAP_SECONDS: i64 = 5 * 60;
const DROPPED_KEEP_MINUTES: i64 = 30;
const MEASURE_SECONDS: i64 = 20 * 60;
const MEASURE_GAIN_PTS: f64 = 2.0;

const CHARGER_SOLAR: u32 = 0;
const CHARGER_UTILITY: u32 = 1;
pub const SOLAR_OUTPUT: u32 = 0;
pub const SBG_OUTPUT: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    GridCharge,
    OutputMode,
    SmartLoad,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Setting {
    OutputMode,
    ChargerPriority,
    SmartLoad,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TimedRequest {
    pub control: Control,
    pub value: String,
    #[serde(default)]
    pub minutes: Option<u32>,
    #[serde(default)]
    pub soc: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunPhase {
    #[default]
    Starting,
    Running,
    Ending,
    EndFailed,
    Dropped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cause {
    Time,
    Soc,
    Backstop,
    ReadingLost,
    Floor,
    Stopped,
    SwitchedOff,
    ModeChanged,
    FamilyChoice,
    StartFailed,
    BatteryUnread,
}

impl Cause {
    pub fn forces_solar(self) -> bool {
        matches!(self, Cause::Floor | Cause::BatteryUnread)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    pub id: u64,
    pub control: Option<Control>,
    pub value: u32,
    pub started_at: NaiveDateTime,
    pub minutes: Option<u32>,
    pub soc: Option<f64>,
    pub left_s: Option<i64>,
    pub seen_at: NaiveDateTime,
    pub grid_off: bool,
    pub charged_s: i64,
    pub start_soc: Option<f64>,
    pub soc_now: Option<f64>,
    pub history_rate: Option<f64>,
    pub phase: RunPhase,
    pub before: Option<u32>,
    pub wrote: bool,
    pub step: usize,
    pub tries: u32,
    pub tried_at: Option<NaiveDateTime>,
    pub confirmed_at: Option<NaiveDateTime>,
    pub cause: Option<Cause>,
    pub writes: Vec<(Setting, u32)>,
    pub ending_at: Option<NaiveDateTime>,
    pub missing_since: Option<NaiveDateTime>,
    pub blind_since: Option<NaiveDateTime>,
    pub doubted: bool,
    pub agreed: bool,
    pub message: Option<String>,
    pub alerted: bool,
    pub dropped_at: Option<NaiveDateTime>,
}

impl Run {
    pub fn control(&self) -> Control {
        self.control.unwrap_or(Control::GridCharge)
    }

    pub fn live(&self) -> bool {
        self.phase != RunPhase::Dropped
    }

    fn counting(&self) -> bool {
        matches!(self.phase, RunPhase::Starting | RunPhase::Running)
    }

    fn holding(&self) -> bool {
        self.counting() || (self.phase == RunPhase::Ending && self.tries == 0)
    }

    fn still_writes(&self, setting: Setting) -> bool {
        self.writes.iter().skip(self.step).any(|write| write.0 == setting)
    }

    pub fn paused(&self) -> bool {
        self.control() == Control::GridCharge && self.grid_off && self.counting()
    }

    pub fn setting(&self) -> Setting {
        match self.control() {
            Control::GridCharge => Setting::ChargerPriority,
            Control::OutputMode => Setting::OutputMode,
            Control::SmartLoad => Setting::SmartLoad,
        }
    }

    pub fn start_writes(&self) -> Vec<(Setting, u32)> {
        match self.control() {
            Control::GridCharge => vec![(Setting::OutputMode, SOLAR_OUTPUT), (Setting::ChargerPriority, CHARGER_UTILITY)],
            _ => vec![(self.setting(), self.value)],
        }
    }

    pub fn account(&mut self, now: NaiveDateTime, grid_on: Option<bool>) {
        let elapsed = (now - self.seen_at).num_seconds().max(0);
        let away = elapsed > GAP_SECONDS;
        if away {
            self.blind_since = None;
        }
        let paused = self.control() == Control::GridCharge && self.grid_off && !away;
        if !paused && self.counting() {
            self.left_s = self.left_s.map(|left| left - elapsed);
            self.charged_s += elapsed;
        }
        self.seen_at = now;
        if let Some(on) = grid_on {
            self.grid_off = !on;
        }
    }

    pub fn begin_end(&mut self, cause: Cause, writes: Vec<(Setting, u32)>, now: NaiveDateTime) {
        self.phase = RunPhase::Ending;
        self.cause = Some(cause);
        self.writes = writes;
        self.step = 0;
        self.tries = 0;
        self.tried_at = None;
        self.doubted = false;
        self.ending_at = Some(now);
        self.alerted = false;
        self.message = None;
    }

    pub fn end_writes(&self, hand_back: bool, floor: bool) -> Vec<(Setting, u32)> {
        match self.control() {
            _ if !self.wrote => Vec::new(),
            Control::GridCharge => {
                let mut writes = vec![(Setting::ChargerPriority, CHARGER_SOLAR)];
                writes.extend(self.restore_mode());
                writes
            }
            Control::OutputMode if floor => vec![(Setting::OutputMode, SOLAR_OUTPUT)],
            Control::OutputMode if hand_back => Vec::new(),
            _ => self.before.map(|before| (self.setting(), before)).into_iter().collect(),
        }
    }

    pub fn restore_mode(&self) -> Option<(Setting, u32)> {
        self.before.filter(|mode| *mode != SOLAR_OUTPUT && self.wrote).map(|mode| (Setting::OutputMode, mode))
    }

    pub fn rate_pct_per_hour(&self) -> Option<f64> {
        let measured = self
            .start_soc
            .zip(self.soc_now)
            .filter(|(start, now)| self.charged_s >= MEASURE_SECONDS && now - start >= MEASURE_GAIN_PTS)
            .map(|(start, now)| (now - start) / (self.charged_s as f64 / 3600.0));
        measured.or(self.history_rate).filter(|rate| *rate > 0.0)
    }

    fn view(&self, now: NaiveDateTime) -> TimedControl {
        let counted = if self.paused() || !self.counting() { 0 } else { (now - self.seen_at).num_seconds().max(0) };
        let left = self.left_s.map(|left| (left - counted).max(0));
        let paused = self.paused().then_some("grid_off");
        let running = self.counting() && paused.is_none();
        let estimate_at = self
            .soc
            .zip(self.soc_now)
            .zip(self.rate_pct_per_hour())
            .filter(|_| self.control() == Control::GridCharge && running)
            .map(|((target, soc), rate)| now + Duration::seconds(((target - soc).max(0.0) / rate * 3600.0) as i64));
        let failed_start = self.cause == Some(Cause::StartFailed);
        TimedControl {
            control: self.control(),
            value: value_text(self.control(), self.value),
            started_at: self.started_at,
            minutes: self.minutes,
            minutes_left: left.map(|left| (left as u64).div_ceil(60) as u32),
            ends_at: left.filter(|_| running).map(|left| now + Duration::seconds(left)),
            soc: self.soc,
            estimate_at,
            paused,
            restartable: matches!(self.cause, None | Some(Cause::StartFailed)),
            state: match self.phase {
                RunPhase::EndFailed | RunPhase::Dropped => "failed",
                _ if failed_start => "failed",
                RunPhase::Starting => "starting",
                RunPhase::Running => "running",
                RunPhase::Ending => "ending",
            },
            message: self.message.clone(),
        }
    }
}

pub fn value_text(control: Control, value: u32) -> String {
    match control {
        Control::SmartLoad => if value == 1 { "on" } else { "off" }.to_string(),
        _ => value.to_string(),
    }
}

fn parse_value(control: Control, value: &str) -> Result<u32, String> {
    let value = value.trim().to_ascii_lowercase();
    let parsed = match (control, value.as_str()) {
        (Control::GridCharge, "1") => Some(CHARGER_UTILITY),
        (Control::OutputMode, "0") => Some(0),
        (Control::OutputMode, "1") => Some(1),
        (Control::OutputMode, "2") => Some(2),
        (Control::SmartLoad, "on") => Some(1),
        (Control::SmartLoad, "off") => Some(0),
        _ => None,
    };
    parsed.ok_or_else(|| format!("\"{value}\" isn't a value this control can be set to."))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TimedControl {
    pub control: Control,
    pub value: String,
    pub started_at: NaiveDateTime,
    pub minutes: Option<u32>,
    pub minutes_left: Option<u32>,
    pub ends_at: Option<NaiveDateTime>,
    pub soc: Option<f64>,
    pub estimate_at: Option<NaiveDateTime>,
    pub paused: Option<&'static str>,
    pub restartable: bool,
    pub state: &'static str,
    pub message: Option<String>,
}

impl crate::automation::AutomationState {
    pub async fn timer_live(&self) -> bool {
        let now = chrono::Local::now().naive_local();
        self.timed.active() || self.status.lock().await.loads.geyser.run_until.is_some_and(|until| until > now)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct TimedDefaults {
    pub grid_soc: f64,
    pub grid_minutes: u32,
}

impl Default for TimedDefaults {
    fn default() -> Self {
        Self { grid_soc: DEFAULT_GRID_SOC, grid_minutes: DEFAULT_GRID_MINUTES }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    runs: Vec<Run>,
    grid_soc: Option<f64>,
    grid_minutes: Option<u32>,
    rate_pct_per_hour: Option<f64>,
    next_id: u64,
}

impl Saved {
    fn find(&self, control: Control) -> Option<&Run> {
        self.runs.iter().find(|run| run.control() == control)
    }

    fn remove(&mut self, control: Control) -> Option<Run> {
        let index = self.runs.iter().position(|run| run.control() == control)?;
        Some(self.runs.remove(index))
    }

    fn fresh_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LastSeen {
    pub mode: Option<u32>,
    pub charger: Option<u32>,
}

#[derive(Default)]
struct Inner {
    saved: Saved,
    path: Option<PathBuf>,
    seen: LastSeen,
}

impl Inner {
    fn see(&mut self, setting: Setting, value: u32) {
        match setting {
            Setting::OutputMode => self.seen.mode = Some(value),
            Setting::ChargerPriority => self.seen.charger = Some(value),
            Setting::SmartLoad => {}
        }
    }

    fn drop_pending(&mut self, setting: Setting) {
        let before = self.saved.runs.len();
        let mut changed = false;
        self.saved.runs.retain_mut(|run| {
            if !run.live() || run.counting() || !run.still_writes(setting) {
                return true;
            }
            let done = run.step.min(run.writes.len());
            let mut index = 0;
            run.writes.retain(|write| {
                index += 1;
                index <= done || write.0 != setting
            });
            changed = true;
            run.step < run.writes.len() || run.cause == Some(Cause::StartFailed)
        });
        if changed || self.saved.runs.len() != before {
            self.persist();
        }
    }

    fn persist(&self) {
        let Some(path) = &self.path else { return };
        let written = serde_json::to_vec_pretty(&self.saved).map_err(|error| error.to_string()).and_then(|bytes| {
            let temporary = path.with_extension("json.tmp");
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
            }
            std::fs::write(&temporary, bytes).and_then(|()| std::fs::rename(&temporary, path)).map_err(|error| error.to_string())
        });
        if let Err(error) = written {
            tracing::warn!("could not save the timed controls: {error}");
        }
    }
}

pub struct StartFacts {
    pub now: NaiveDateTime,
    pub has_battery: bool,
    pub soc: Option<f64>,
    pub min_soc: f64,
}

#[derive(Default)]
pub struct TimedBook {
    inner: Mutex<Inner>,
    quitting: AtomicBool,
    hand_back_due: AtomicBool,
    probing: AtomicBool,
}

impl TimedBook {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn open(&self, path: PathBuf) {
        let mut inner = self.lock();
        inner.saved = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                tracing::warn!("could not read the timed controls: {error}");
                Saved::default()
            }),
            Err(_) => Saved::default(),
        };
        inner.path = Some(path);
    }

    pub fn start(&self, request: &TimedRequest, facts: &StartFacts) -> Result<TimedControl, String> {
        if self.quitting() {
            return Err("The app is closing, so nothing was started.".into());
        }
        let control = request.control;
        let value = parse_value(control, &request.value)?;
        validate(request, value, facts)?;
        let now = facts.now;
        let mut inner = self.lock();
        let saved = &mut inner.saved;
        let left_s = request.minutes.map(|minutes| i64::from(minutes) * 60);
        let same = saved.find(control).is_some_and(|run| run.counting() && run.value == value);
        if control == Control::GridCharge {
            saved.grid_soc = request.soc.or(saved.grid_soc);
            saved.grid_minutes = request.minutes.or(saved.grid_minutes);
        }
        if same {
            let id = saved.fresh_id();
            if let Some(run) = saved.runs.iter_mut().find(|run| run.control() == control) {
                run.account(now, None);
                run.id = id;
                run.minutes = request.minutes;
                run.left_s = left_s;
                run.soc = request.soc;
                run.missing_since = None;
                run.blind_since = None;
            }
        } else {
            let mut before = saved.remove(control).filter(|old| old.wrote).and_then(|old| old.before);
            let mut wrote = before.is_some();
            let replaced = match control {
                Control::GridCharge => saved.remove(Control::OutputMode),
                _ => None,
            };
            if let Some(old) = replaced.filter(|old| old.wrote && old.live()) {
                before = before.or(old.before);
                wrote = before.is_some();
            }
            if control == Control::OutputMode {
                let id = saved.fresh_id();
                if let Some(grid) = saved.runs.iter_mut().find(|run| run.control() == Control::GridCharge && run.live()) {
                    let original = grid.before.filter(|_| grid.wrote);
                    before = before.or(original);
                    wrote = before.is_some();
                    grid.id = id;
                    grid.before = None;
                    if value != SOLAR_OUTPUT {
                        grid.begin_end(Cause::FamilyChoice, vec![(Setting::ChargerPriority, CHARGER_SOLAR)], now);
                    }
                }
            }
            let run = Run {
                id: saved.fresh_id(),
                control: Some(control),
                value,
                started_at: now,
                minutes: request.minutes,
                soc: request.soc,
                left_s,
                seen_at: now,
                soc_now: facts.soc,
                history_rate: saved.rate_pct_per_hour,
                before,
                wrote,
                ..Run::default()
            };
            saved.runs.push(run);
        }
        let view = saved.find(control).map(|run| run.view(now));
        inner.persist();
        view.ok_or_else(|| "The timer could not be set.".to_string())
    }

    pub fn stop(&self, control: Control, now: NaiveDateTime, hand_back: bool) {
        let mut inner = self.lock();
        let saved = &mut inner.saved;
        let id = saved.fresh_id();
        let Some(run) = saved.runs.iter_mut().find(|run| run.control() == control) else { return };
        let mode_left_only = run.phase == RunPhase::EndFailed && control == Control::GridCharge && !run.still_writes(Setting::ChargerPriority);
        if !run.live() || mode_left_only {
            saved.remove(control);
        } else {
            run.account(now, None);
            run.id = id;
            let to_solar = !run.counting() && run.writes == [(Setting::OutputMode, SOLAR_OUTPUT)];
            let writes = if to_solar { run.writes.clone() } else { run.end_writes(hand_back, false) };
            let cause = run.cause.filter(|_| to_solar).unwrap_or(Cause::Stopped);
            run.begin_end(cause, writes, now);
        }
        inner.persist();
    }

    pub fn family_chose(&self, setting: Setting, value: u32, now: NaiveDateTime) {
        let mut inner = self.lock();
        inner.see(setting, value);
        inner.drop_pending(setting);
        let saved = &mut inner.saved;
        match setting {
            Setting::SmartLoad => {
                saved.remove(Control::SmartLoad);
            }
            Setting::OutputMode => {
                saved.remove(Control::OutputMode);
                let id = saved.fresh_id();
                if let Some(grid) = saved.runs.iter_mut().find(|run| run.control() == Control::GridCharge && run.live()) {
                    grid.id = id;
                    grid.before = None;
                    if value != SOLAR_OUTPUT {
                        grid.begin_end(Cause::FamilyChoice, vec![(Setting::ChargerPriority, CHARGER_SOLAR)], now);
                        grid.message = Some("Grid charging stops: you changed the output mode, and charging needs Solar.".into());
                    }
                }
            }
            Setting::ChargerPriority => {
                let Some(mut grid) = saved.remove(Control::GridCharge) else { return inner.persist() };
                let restore = grid.restore_mode().filter(|_| value != CHARGER_UTILITY && grid.live());
                if let Some(restore) = restore {
                    grid.id = saved.fresh_id();
                    grid.begin_end(Cause::FamilyChoice, vec![restore], now);
                    saved.runs.push(grid);
                }
            }
        }
        inner.persist();
    }

    pub fn runs(&self) -> Vec<Run> {
        self.lock().saved.runs.clone()
    }

    pub fn commit(&self, run: &Run) -> bool {
        let mut inner = self.lock();
        let Some(slot) = inner.saved.runs.iter_mut().find(|old| old.id == run.id && old.control == run.control) else { return false };
        if slot != run {
            *slot = run.clone();
            inner.persist();
        }
        true
    }

    pub fn finish(&self, run: &Run) -> bool {
        let mut inner = self.lock();
        let before = inner.saved.runs.len();
        inner.saved.runs.retain(|old| old.id != run.id || old.control != run.control);
        if run.control() == Control::GridCharge {
            let measured = Run { history_rate: None, ..run.clone() }.rate_pct_per_hour();
            inner.saved.rate_pct_per_hour = measured.or(inner.saved.rate_pct_per_hour);
        }
        let removed = inner.saved.runs.len() != before;
        inner.persist();
        removed
    }

    pub fn expire_dropped(&self, now: NaiveDateTime) {
        let mut inner = self.lock();
        let before = inner.saved.runs.len();
        inner
            .saved
            .runs
            .retain(|run| run.live() || run.dropped_at.is_some_and(|at| now - at < Duration::minutes(DROPPED_KEEP_MINUTES)));
        if inner.saved.runs.len() != before {
            inner.persist();
        }
    }

    pub fn active(&self) -> bool {
        self.lock().saved.runs.iter().any(Run::live)
    }

    pub fn pins_mode(&self) -> bool {
        self.quitting()
            || self.lock().saved.runs.iter().any(|run| run.holding() && matches!(run.control(), Control::GridCharge | Control::OutputMode))
    }

    pub fn holds_charger(&self) -> bool {
        self.quitting()
            || self
                .lock()
                .saved
                .runs
                .iter()
                .any(|run| run.live() && run.control() == Control::GridCharge && (run.counting() || run.still_writes(Setting::ChargerPriority)))
    }

    pub fn smart_load_hold(&self) -> Option<bool> {
        self.lock().saved.runs.iter().find(|run| run.holding() && run.control() == Control::SmartLoad).map(|run| run.value == 1)
    }

    pub fn saw(&self, mode: Option<u32>, charger: Option<u32>) {
        let mut inner = self.lock();
        inner.seen.mode = mode.or(inner.seen.mode);
        inner.seen.charger = charger.or(inner.seen.charger);
    }

    pub fn last_seen(&self) -> LastSeen {
        self.lock().seen
    }

    pub fn wrote(&self, setting: Setting, value: u32) {
        let mut inner = self.lock();
        inner.see(setting, value);
        inner.drop_pending(setting);
    }

    pub fn make_safe(&self, now: NaiveDateTime) {
        let mut inner = self.lock();
        let saved = &mut inner.saved;
        let mut id = saved.next_id;
        saved.runs.retain_mut(|run| {
            if !run.live() {
                return true;
            }
            run.account(now, None);
            id += 1;
            run.id = id;
            let writes = match run.control() {
                _ if !run.wrote => Vec::new(),
                Control::GridCharge => vec![(Setting::ChargerPriority, CHARGER_SOLAR), (Setting::OutputMode, SOLAR_OUTPUT)],
                Control::OutputMode => vec![(Setting::OutputMode, SOLAR_OUTPUT)],
                Control::SmartLoad => run.end_writes(false, false),
            };
            let pending = !writes.is_empty();
            run.begin_end(Cause::Stopped, writes, now);
            pending
        });
        saved.next_id = id;
        inner.persist();
    }

    pub fn set_quitting(&self, quitting: bool) {
        self.quitting.store(quitting, Ordering::SeqCst);
    }

    pub fn quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }

    pub fn set_probing(&self, probing: bool) {
        self.probing.store(probing, Ordering::SeqCst);
    }

    pub fn probing(&self) -> bool {
        self.probing.load(Ordering::SeqCst)
    }

    pub fn puts_back_while_quitting(&self, mode: u32) -> bool {
        mode != SBG_OUTPUT && self.quitting() && self.probing()
    }

    pub fn hand_back_on_quit(&self) {
        self.hand_back_due.store(true, Ordering::SeqCst);
    }

    pub fn take_quit_hand_back(&self) -> bool {
        self.hand_back_due.swap(false, Ordering::SeqCst)
    }

    pub fn views(&self, now: NaiveDateTime) -> Vec<TimedControl> {
        self.lock().saved.runs.iter().map(|run| run.view(now)).collect()
    }

    pub fn defaults(&self) -> TimedDefaults {
        let inner = self.lock();
        TimedDefaults {
            grid_soc: inner.saved.grid_soc.unwrap_or(DEFAULT_GRID_SOC),
            grid_minutes: inner.saved.grid_minutes.unwrap_or(DEFAULT_GRID_MINUTES),
        }
    }
}

fn validate(request: &TimedRequest, value: u32, facts: &StartFacts) -> Result<(), String> {
    if request.minutes.is_none() && request.soc.is_none() {
        return Err("Set a time or a battery % to stop at.".into());
    }
    if request.minutes.is_some_and(|minutes| !(1..=MAX_MINUTES).contains(&minutes)) {
        return Err("Set a time between 1 minute and 24 hours.".into());
    }
    if request.control == Control::GridCharge && !facts.has_battery {
        return Err("There is no battery set up, so there is nothing to charge.".into());
    }
    let Some(target) = request.soc else { return Ok(()) };
    if request.control == Control::SmartLoad {
        return Err("Smart load can only be timed, not stopped at a battery %.".into());
    }
    if !facts.has_battery {
        return Err("There is no battery set up, so set a time instead.".into());
    }
    if !(0.0..=100.0).contains(&target) {
        return Err("Set a battery % between 0 and 100.".into());
    }
    let falling = request.control == Control::OutputMode && value == SBG_OUTPUT;
    if falling && target < facts.min_soc {
        return Err(format!("Your minimum battery is {:.0}%, so pick that or higher.", facts.min_soc));
    }
    let Some(soc) = facts.soc else {
        return match request.minutes {
            Some(_) => Ok(()),
            None => Err("The battery % can't be read right now, so set a time instead.".into()),
        };
    };
    if falling && target >= soc {
        return Err(format!("The battery is at {soc:.0}%, so pick a lower % to stop at."));
    }
    if !falling && target <= soc {
        return Err(format!("The battery is at {soc:.0}%, so pick a higher % to stop at."));
    }
    Ok(())
}
