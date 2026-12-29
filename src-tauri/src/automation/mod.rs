pub mod agent;
pub mod commands;
pub mod config;
pub mod guardrails;
pub mod history;
pub mod insights;
pub mod loads;
pub mod nowcast;
pub mod node;
pub mod runner;
pub mod solar;
pub mod sun;
pub mod telemetry;
pub mod timed;
pub mod water;
pub mod weather;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{NaiveDate, NaiveDateTime};
use serde::Serialize;
use tauri::Manager;
use tokio::sync::{Mutex, Notify};

use config::AutomationConfig;
use history::HistoryStore;
use insights::AutomationInsights;
use loads::LoadsStatus;
use water::WaterStatus;

use crate::one_controller::Hold;

const CONTROLLER_CHECK_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Idle,
    Day,
    NightDeciding,
    NightVerifying,
    NightOnBattery,
    NightReserve,
    NoBattery,
    UserHold,
    Paused,
    Blocked,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GridChargeState {
    #[default]
    Off,
    Charging,
    WaitingForGrid,
    PausedPeak,
    NotSeen,
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct GridChargeStatus {
    pub state: GridChargeState,
    pub target_soc: Option<f64>,
    pub since: Option<NaiveDateTime>,
    pub until: Option<NaiveDateTime>,
    pub rate_pct_per_hour: Option<f64>,
    pub reason: Option<String>,
    pub text: Option<String>,
    pub charger_priority: Option<u32>,
    pub simulated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LastEvent {
    pub timestamp: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UsualOutageStatus {
    pub from: String,
    pub until: String,
    pub days: usize,
    pub of_days: usize,
    pub keep_soc: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AutomationStatus {
    pub ready: bool,
    pub enabled: bool,
    pub ai_configured: bool,
    pub dry_run: bool,
    pub phase: Phase,
    pub mode_name: Option<String>,
    pub effective_mode: Option<String>,
    pub last_event: Option<LastEvent>,
    pub sunrise: Option<String>,
    pub sunset: Option<String>,
    pub blocked_reason: Option<String>,
    pub other_controller: Option<String>,
    pub ai_reason: Option<String>,
    /// The model behind `ai_reason`; none when the engine's own rule decided.
    pub ai_model: Option<String>,
    pub reserve_soc: Option<f64>,
    pub next_check_at: Option<NaiveDateTime>,
    pub boost_until: Option<NaiveDateTime>,
    pub boosts_tonight: u32,
    pub history_nights: u32,
    pub history_dir: String,
    pub water: WaterStatus,
    pub loads: LoadsStatus,
    pub grid_charge: GridChargeStatus,
    pub timed: Vec<timed::TimedControl>,
    pub timed_defaults: timed::TimedDefaults,
    pub usual_outages: Vec<UsualOutageStatus>,
    pub family_hold_until: Option<NaiveDateTime>,
}

impl Default for AutomationStatus {
    fn default() -> Self {
        Self {
            ready: false,
            enabled: false,
            ai_configured: false,
            dry_run: true,
            phase: Phase::Idle,
            mode_name: None,
            effective_mode: None,
            last_event: None,
            sunrise: None,
            sunset: None,
            blocked_reason: None,
            other_controller: None,
            ai_reason: None,
            ai_model: None,
            reserve_soc: None,
            next_check_at: None,
            boost_until: None,
            boosts_tonight: 0,
            history_nights: 0,
            history_dir: String::new(),
            water: WaterStatus::default(),
            loads: LoadsStatus::default(),
            grid_charge: GridChargeStatus::default(),
            timed: Vec::new(),
            timed_defaults: timed::TimedDefaults::default(),
            usual_outages: Vec::new(),
            family_hold_until: None,
        }
    }
}

/// The days the app remembers across restarts ("the tank was filled today").
#[derive(Debug, Clone, Default)]
pub struct SavedDays {
    pub water_done_on: Option<NaiveDate>,
    pub geyser_done_on: Option<NaiveDate>,
    pub geyser_skip_on: Option<NaiveDate>,
    pub geyser_asks: Option<loads::GeyserAsks>,
    pub ev_skip_on: Option<NaiveDate>,
    pub hotplate_on: Option<NaiveDate>,
    pub hotplate_skip_on: Option<NaiveDate>,
    pub ev_checked_on: Option<NaiveDate>,
    pub topups: loads::GeyserTopups,
    pub boost: loads::GeyserBoost,
}

pub const MODE_WRITE_TRIES: u32 = 3;
const REFUSAL_SHOWN_MINUTES: i64 = 10;
const SMART_LOAD_SET_TRUSTED: Duration = Duration::from_secs(2 * 60);
const MODE_READ_WAIT: Duration = Duration::from_secs(15 * 60);
const MODE_GIVE_UP_HOLD: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone, Copy)]
pub struct PendingMode {
    pub mode: u32,
    /// The mode read while waiting; any third mode is the family's choice.
    pub from: Option<u32>,
    pub tries: u32,
    pub written: bool,
    pub at: Instant,
    pub gave_up: Option<Instant>,
    pub safety: bool,
}

impl PendingMode {
    pub fn new(mode: u32) -> Self {
        Self { mode, from: None, tries: 0, written: false, at: Instant::now(), gave_up: None, safety: false }
    }

    pub fn retry_wait(&self) -> Duration {
        match self.tries {
            _ if self.written => MODE_READ_WAIT,
            0 | 1 => Duration::from_secs(60),
            2 => Duration::from_secs(5 * 60),
            _ => MODE_READ_WAIT,
        }
    }

    pub fn may_write(&self) -> bool {
        match self.gave_up {
            Some(_) if self.safety => self.at.elapsed() >= MODE_READ_WAIT,
            Some(since) => since.elapsed() >= MODE_GIVE_UP_HOLD,
            None => self.at.elapsed() >= self.retry_wait() && (self.tries < MODE_WRITE_TRIES || self.safety),
        }
    }
}

#[derive(Clone)]
pub struct AutomationState {
    pub config: Arc<Mutex<AutomationConfig>>,
    pub status: Arc<Mutex<AutomationStatus>>,
    pub insights: Arc<Mutex<AutomationInsights>>,
    pub history: HistoryStore,
    pub wake: Arc<Notify>,
    /// Set by "Check now": the next tick asks the agent even if nothing is due.
    pub force_check: Arc<AtomicBool>,
    pub refresh_forecast: Arc<AtomicBool>,
    pub water_done_on: Arc<Mutex<Option<NaiveDate>>>,
    pub geyser_done_on: Arc<Mutex<Option<NaiveDate>>>,
    /// The day the family said "Not today" to the geyser.
    pub geyser_skip_on: Arc<Mutex<Option<NaiveDate>>>,
    pub geyser_asks: Arc<Mutex<Option<loads::GeyserAsks>>>,
    pub ev_skip_on: Arc<Mutex<Option<NaiveDate>>>,
    /// The last day the family cooked on the hotplate.
    pub hotplate_on: Arc<Mutex<Option<NaiveDate>>>,
    pub hotplate_skip_on: Arc<Mutex<Option<NaiveDate>>>,
    /// The last day the scooter's daily live read was done.
    pub ev_checked_on: Arc<Mutex<Option<NaiveDate>>>,
    /// The family's answer to a question on the solar loads card, picked up
    /// by the next tick.
    pub loads_answer: Arc<Mutex<Option<loads::LoadsAnswer>>>,
    pub loads_edits: Arc<Mutex<Vec<loads::LoadEdit>>>,
    pub appliances: Arc<Mutex<Vec<loads::Appliance>>>,
    pub load_namings: Arc<Mutex<Vec<String>>>,
    pub geyser_request: Arc<Mutex<Option<loads::GeyserRequest>>>,
    pub geyser_jobs: Arc<crate::geyser::jobs::Jobs>,
    pub geyser_topups: Arc<Mutex<loads::GeyserTopups>>,
    pub geyser_boost: Arc<Mutex<loads::GeyserBoost>>,
    pub geyser_resume: Arc<AtomicBool>,
    /// Bumped whenever the family changes a load, so an AI round planned on
    /// the old state is dropped instead of making them wait for it.
    pub loads_changed: Arc<Notify>,
    pub loads_generation: Arc<std::sync::atomic::AtomicU64>,
    pub battery_source_generation: Arc<std::sync::atomic::AtomicU64>,
    /// A mode write that errored, and when: the inverter may still have taken
    /// it, so seeing that mode next isn't the family taking over.
    pub failed_mode_write: Arc<std::sync::Mutex<Option<(u32, std::time::Instant)>>>,
    pub pending_mode: Arc<std::sync::Mutex<Option<PendingMode>>>,
    pub mode_picked: Arc<AtomicBool>,
    pub mode_picks: Arc<std::sync::atomic::AtomicU64>,
    pub picked: Arc<std::sync::Mutex<Option<(NaiveDateTime, Option<u32>)>>>,
    pub release_mode_hold: Arc<AtomicBool>,
    pub ai_providers: Arc<AtomicUsize>,
    pub ai_providers_known: Arc<AtomicBool>,
    pub cloud_filled_at: Arc<std::sync::Mutex<Option<NaiveDateTime>>>,
    pub catching_up: Arc<AtomicBool>,
    pub mirroring_mac: Arc<AtomicBool>,
    pub phone_direct: Arc<AtomicBool>,
    /// Whether a phone on its own leaves the automation to a computer.
    pub controller: Arc<tokio::sync::watch::Sender<Hold>>,
    pub controller_check: Arc<Notify>,
    pub timed: Arc<timed::TimedBook>,
    pub mode_attempts: Arc<std::sync::atomic::AtomicU64>,
    pub battery_unread: Arc<AtomicBool>,
    pub smart_load_set: Arc<std::sync::Mutex<Option<(bool, Instant)>>>,
    /// Why the last geyser press the family asked for was refused.
    pub geyser_refusal: Arc<std::sync::Mutex<Option<loads::Refusal>>>,
    pub geyser_queued_at: Arc<std::sync::Mutex<Option<NaiveDateTime>>>,
}

impl AutomationState {
    pub fn mode_switch(&self) -> Option<PendingMode> {
        *self.pending_mode.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn pending_mode(&self) -> Option<PendingMode> {
        self.mode_switch().filter(|switch| switch.gave_up.is_none())
    }

    pub fn set_pending_mode(&self, pending: Option<PendingMode>) {
        let mut current = self.pending_mode.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let wanted = |switch: &Option<PendingMode>| switch.filter(|switch| switch.gave_up.is_none()).map(|switch| (switch.mode, switch.tries));
        let (before, after) = (wanted(&current), wanted(&pending));
        *current = pending;
        if before != after {
            let journal = after.map(|(mode, tries)| history::WantedMode { mode, tries, at: chrono::Local::now().naive_local() });
            if let Err(error) = self.history.save_wanted_mode(journal.as_ref()) {
                tracing::warn!("could not save the mode being switched to: {error}");
            }
        }
    }

    pub fn mode_waits(&self, mode: u32) -> bool {
        self.mode_switch().is_some_and(|switch| switch.mode == mode && !switch.may_write())
    }

    pub fn mode_given_up(&self, mode: u32) -> bool {
        self.mode_waits(mode) && self.pending_mode().is_none()
    }

    pub fn connection_returned(&self) {
        let Some(switch) = self.mode_switch() else { return };
        let retried = switch.gave_up.is_none().then(|| PendingMode {
            tries: 0,
            written: false,
            at: Instant::now().checked_sub(MODE_GIVE_UP_HOLD).unwrap_or_else(Instant::now),
            ..switch
        });
        self.set_pending_mode(retried);
    }

    pub fn mode_picks(&self) -> u64 {
        self.mode_picks.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn mode_attempts(&self) -> u64 {
        self.mode_attempts.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn family_writing_mode(&self) {
        self.mode_attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn family_replaced_timer(&self, setting: timed::Setting, value: u32) {
        self.timed.family_chose(setting, value, chrono::Local::now().naive_local());
        self.wake.notify_one();
    }

    pub fn smart_load_just_set(&self) -> Option<bool> {
        let set = *self.smart_load_set.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        set.filter(|(_, at)| at.elapsed() < SMART_LOAD_SET_TRUSTED).map(|(on, _)| on)
    }

    pub async fn family_set_smart_load(&self, on: bool) {
        *self.smart_load_set.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((on, Instant::now()));
        self.set_status(|status| loads::smart_load_changed(&mut status.loads.geyser, on)).await;
        self.family_replaced_timer(timed::Setting::SmartLoad, u32::from(on));
    }

    pub fn refuse_geyser(&self, text: String, at: NaiveDateTime) {
        *self.geyser_refusal.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(loads::Refusal { text, at });
    }

    pub fn clear_geyser_refusal(&self) {
        *self.geyser_refusal.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    pub fn last_refusal(&self, now: NaiveDateTime) -> Option<loads::Refusal> {
        let refusal = self.geyser_refusal.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        refusal.filter(|refusal| now - refusal.at < chrono::Duration::minutes(REFUSAL_SHOWN_MINUTES))
    }

    pub async fn queue_geyser(&self, request: loads::GeyserRequest) {
        *self.geyser_queued_at.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(chrono::Local::now().naive_local());
        *self.geyser_request.lock().await = Some(request);
    }

    pub fn family_picked_mode(&self) {
        self.set_pending_mode(None);
        *self.failed_mode_write.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        self.mode_picked.store(true, std::sync::atomic::Ordering::SeqCst);
        self.mode_picks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.release_mode_hold.store(false, std::sync::atomic::Ordering::SeqCst);
        self.wake.notify_one();
    }

    pub fn note_pick(&self, at: NaiveDateTime, mode: Option<u32>) {
        *self.picked.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((at, mode));
    }

    pub fn new(config: AutomationConfig, history: HistoryStore, days: SavedDays) -> Self {
        let status = AutomationStatus {
            enabled: config.enabled,
            dry_run: config.dry_run,
            ai_configured: true,
            history_dir: history.root().display().to_string(),
            ..AutomationStatus::default()
        };
        Self {
            config: Arc::new(Mutex::new(config)),
            status: Arc::new(Mutex::new(status)),
            insights: Arc::new(Mutex::new(AutomationInsights::default())),
            history,
            wake: Arc::new(Notify::new()),
            force_check: Arc::new(AtomicBool::new(false)),
            refresh_forecast: Arc::new(AtomicBool::new(false)),
            water_done_on: Arc::new(Mutex::new(days.water_done_on)),
            geyser_done_on: Arc::new(Mutex::new(days.geyser_done_on)),
            geyser_skip_on: Arc::new(Mutex::new(days.geyser_skip_on)),
            geyser_asks: Arc::new(Mutex::new(days.geyser_asks)),
            ev_skip_on: Arc::new(Mutex::new(days.ev_skip_on)),
            hotplate_on: Arc::new(Mutex::new(days.hotplate_on)),
            hotplate_skip_on: Arc::new(Mutex::new(days.hotplate_skip_on)),
            ev_checked_on: Arc::new(Mutex::new(days.ev_checked_on)),
            loads_answer: Arc::new(Mutex::new(None)),
            loads_edits: Arc::new(Mutex::new(Vec::new())),
            appliances: Arc::new(Mutex::new(Vec::new())),
            load_namings: Arc::new(Mutex::new(Vec::new())),
            geyser_request: Arc::new(Mutex::new(None)),
            geyser_jobs: Arc::new(crate::geyser::jobs::Jobs::default()),
            geyser_topups: Arc::new(Mutex::new(days.topups)),
            geyser_boost: Arc::new(Mutex::new(days.boost)),
            geyser_resume: Arc::new(AtomicBool::new(false)),
            loads_changed: Arc::new(Notify::new()),
            loads_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            battery_source_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            failed_mode_write: Arc::new(std::sync::Mutex::new(None)),
            pending_mode: Arc::new(std::sync::Mutex::new(None)),
            mode_picked: Arc::new(AtomicBool::new(false)),
            mode_picks: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            picked: Arc::new(std::sync::Mutex::new(None)),
            release_mode_hold: Arc::new(AtomicBool::new(false)),
            ai_providers: Arc::new(AtomicUsize::new(0)),
            ai_providers_known: Arc::new(AtomicBool::new(false)),
            cloud_filled_at: Arc::new(std::sync::Mutex::new(None)),
            catching_up: Arc::new(AtomicBool::new(false)),
            mirroring_mac: Arc::new(AtomicBool::new(false)),
            phone_direct: Arc::new(AtomicBool::new(false)),
            controller: Arc::new(tokio::sync::watch::Sender::new(Hold::Clear)),
            controller_check: Arc::new(Notify::new()),
            timed: Arc::new(timed::TimedBook::default()),
            mode_attempts: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            battery_unread: Arc::new(AtomicBool::new(false)),
            smart_load_set: Arc::new(std::sync::Mutex::new(None)),
            geyser_refusal: Arc::new(std::sync::Mutex::new(None)),
            geyser_queued_at: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    pub fn cloud_filled(&self) -> Option<NaiveDateTime> {
        *self.cloud_filled_at.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn mark_cloud_filled(&self, at: NaiveDateTime) {
        *self.cloud_filled_at.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(at);
        if self.catching_up.load(Ordering::SeqCst) {
            self.wake.notify_one();
        }
    }

    pub fn ai_provider_count(&self) -> usize {
        self.ai_providers.load(Ordering::SeqCst)
    }

    pub fn ai_providers_known(&self) -> bool {
        self.ai_providers_known.load(Ordering::SeqCst)
    }

    pub fn ai_configured(&self) -> bool {
        !self.ai_providers_known() || self.ai_provider_count() > 0
    }

    pub fn init_ai_providers(&self, count: usize) {
        self.ai_providers.store(count, Ordering::SeqCst);
        self.ai_providers_known.store(true, Ordering::SeqCst);
        if let Ok(mut status) = self.status.try_lock() {
            status.ai_configured = count > 0;
        }
    }

    pub async fn set_ai_providers(&self, count: usize) {
        let previous = self.ai_providers.swap(count, Ordering::SeqCst);
        let was_known = self.ai_providers_known.swap(true, Ordering::SeqCst);
        self.set_status(|status| status.ai_configured = count > 0).await;
        if previous != count || !was_known {
            self.wake.notify_one();
        }
    }

    /// What the engine runs on: switched off while a computer has the automation.
    pub async fn config(&self) -> AutomationConfig {
        let held = self.held().await;
        let mut config = self.saved_config().await;
        config.enabled &= !held;
        config
    }

    /// What the family set, which is what gets shown and saved.
    pub async fn saved_config(&self) -> AutomationConfig {
        self.config.lock().await.clone()
    }

    async fn held(&self) -> bool {
        let mut hold = self.controller.subscribe();
        let checked = tokio::time::timeout(CONTROLLER_CHECK_WAIT, hold.wait_for(|hold| *hold != Hold::Checking)).await;
        match checked {
            Ok(Ok(hold)) => matches!(*hold, Hold::Held(_)),
            _ => true,
        }
    }

    pub async fn status(&self) -> AutomationStatus {
        let mut status = self.status.lock().await.clone();
        if let Hold::Held(reason) = *self.controller.borrow() {
            status.other_controller = Some(reason.to_string());
        }
        let now = chrono::Local::now().naive_local();
        status.timed = self.timed.views(now);
        status.loads.geyser.last_refusal = self.last_refusal(now);
        status.timed_defaults = self.timed.defaults();
        status
    }

    pub async fn insights(&self) -> AutomationInsights {
        self.insights.lock().await.clone()
    }

    pub async fn set_insights(&self, insights: AutomationInsights) {
        let mut current = self.insights.lock().await;
        let ready = current.ready;
        *current = AutomationInsights { ready, ..insights };
    }

    pub async fn mark_ready(&self) {
        self.status.lock().await.ready = true;
        self.insights.lock().await.ready = true;
    }

    pub fn loads_touched(&self) {
        self.loads_generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.loads_changed.notify_waiters();
        self.wake.notify_one();
    }

    pub fn battery_source_changed(&self) {
        self.battery_source_generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.wake.notify_one();
    }

    pub fn battery_source_generation(&self) -> u64 {
        self.battery_source_generation.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub async fn set_status(&self, update: impl FnOnce(&mut AutomationStatus)) {
        let mut status = self.status.lock().await;
        update(&mut status);
    }

    pub async fn water_done_on(&self) -> Option<NaiveDate> {
        *self.water_done_on.lock().await
    }

    pub async fn geyser_done_on(&self) -> Option<NaiveDate> {
        *self.geyser_done_on.lock().await
    }

    pub async fn geyser_topups(&self) -> loads::GeyserTopups {
        *self.geyser_topups.lock().await
    }

    pub async fn geyser_boost(&self) -> loads::GeyserBoost {
        *self.geyser_boost.lock().await
    }

    pub async fn geyser_skip_on(&self) -> Option<NaiveDate> {
        *self.geyser_skip_on.lock().await
    }

    pub async fn geyser_asks(&self) -> Option<loads::GeyserAsks> {
        *self.geyser_asks.lock().await
    }

    pub async fn ev_skip_on(&self) -> Option<NaiveDate> {
        *self.ev_skip_on.lock().await
    }

    pub async fn hotplate_on(&self) -> Option<NaiveDate> {
        *self.hotplate_on.lock().await
    }

    pub async fn hotplate_skip_on(&self) -> Option<NaiveDate> {
        *self.hotplate_skip_on.lock().await
    }

    pub async fn ev_checked_on(&self) -> Option<NaiveDate> {
        *self.ev_checked_on.lock().await
    }

    pub async fn notify_event(&self, message: impl Into<String>) {
        let message = message.into();
        self.set_status(|status| {
            status.last_event = Some(LastEvent {
                timestamp: chrono::Local::now().to_rfc3339(),
                message,
            });
        })
        .await;
    }

    pub async fn apply_config(
        &self,
        app: &tauri::AppHandle,
        mut config: AutomationConfig,
    ) -> Result<AutomationConfig, String> {
        config.clamp_for_ui();
        let (household, ()) = crate::storage::update_household(app, |household| {
            household.absorb(&config);
            Ok(())
        })?;
        let config = household.apply(config);
        *self.config.lock().await = config.clone();
        crate::storage::save_automation_config(app, &config)?;
        self.set_status(|status| {
            status.enabled = config.enabled;
            status.dry_run = config.dry_run;
        })
        .await;
        if let Some(notifier) = app.try_state::<crate::notifications::Notifier>() {
            notifier.set_enabled(config.notifications_enabled);
        }
        self.wake.notify_one();
        Ok(config)
    }
}
