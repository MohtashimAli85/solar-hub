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
pub mod water;
pub mod weather;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use chrono::{NaiveDate, NaiveDateTime};
use serde::Serialize;
use tauri::Manager;
use tokio::sync::{Mutex, Notify};

use config::AutomationConfig;
use history::HistoryStore;
use insights::AutomationInsights;
use loads::LoadsStatus;
use water::WaterStatus;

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
    /// Bumped whenever the family changes a load, so an AI round planned on
    /// the old state is dropped instead of making them wait for it.
    pub loads_changed: Arc<Notify>,
    pub loads_generation: Arc<std::sync::atomic::AtomicU64>,
    pub battery_source_generation: Arc<std::sync::atomic::AtomicU64>,
    /// A mode write that errored, and when: the inverter may still have taken
    /// it, so seeing that mode next isn't the family taking over.
    pub failed_mode_write: Arc<std::sync::Mutex<Option<(u32, std::time::Instant)>>>,
    pub ai_providers: Arc<AtomicUsize>,
    pub ai_providers_known: Arc<AtomicBool>,
    pub cloud_filled_at: Arc<std::sync::Mutex<Option<NaiveDateTime>>>,
    pub catching_up: Arc<AtomicBool>,
    pub mirroring_mac: Arc<AtomicBool>,
    pub phone_direct: Arc<AtomicBool>,
}

impl AutomationState {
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
            loads_changed: Arc::new(Notify::new()),
            loads_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            battery_source_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            failed_mode_write: Arc::new(std::sync::Mutex::new(None)),
            ai_providers: Arc::new(AtomicUsize::new(0)),
            ai_providers_known: Arc::new(AtomicBool::new(false)),
            cloud_filled_at: Arc::new(std::sync::Mutex::new(None)),
            catching_up: Arc::new(AtomicBool::new(false)),
            mirroring_mac: Arc::new(AtomicBool::new(false)),
            phone_direct: Arc::new(AtomicBool::new(false)),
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

    pub async fn config(&self) -> AutomationConfig {
        self.config.lock().await.clone()
    }

    pub async fn status(&self) -> AutomationStatus {
        self.status.lock().await.clone()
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
