use std::collections::VecDeque;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, Timelike, Utc};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::automation::agent::{
    self, AgentError, AgentRunner, DayHistoryRow, DayInput, DaySwitchRow, HourLoadRow, HourOutlookRow, NextDayRow,
    NightInput, NightOutcomeRow, OutageReturnRow, OutageRow, PreviousPlan, RecentDayRow, RefillCheck, RefillSummary, SmartLoadBrief, SocRow, SunInfo, SunInput,
    WeatherBrief,
};
use crate::automation::config::{AutomationConfig, BatterySource};
use crate::automation::guardrails;
use crate::automation::history::{self, DecisionRow, NightProfile, Outage, Sample};
use crate::automation::insights::{AutomationInsights, RecordsInfo, RoutineInsight, SmartLoadInsight};
use crate::automation::timed::Setting;
use crate::one_controller::{self, Hold};
use crate::automation::telemetry::{
    estimate_discharge_a, first_at_or_below, project_day, soc_per_ah, soc_per_hour_at, soc_trajectory, DayProjection,
    DayProjectionInput, EngineReading, SocPoint, FULL_SOC,
};
use crate::automation::solar;
use crate::automation::sun::{part_of_day, with_part_of_day};
use crate::automation::loads::{self, GeyserCommand, LoadsInput, LoadsMemory};
use crate::automation::water::{self, WaterInput, WaterMemory};
use crate::automation::nowcast;
use crate::automation::weather::{self, Forecast, SummaryInput, WeatherSummary};
use crate::site::{same_place, SiteWeather};
use crate::automation::{AutomationState, PendingMode, Phase, UsualOutageStatus, MODE_WRITE_TRIES};
use crate::battery::reading::BatteryReading;
use crate::battery::types::BatterySnapshot;
use crate::battery::BatteryState;
use crate::geyser::jobs::{failure_text, step_text, JobPhase};
use crate::geyser::press::{landing, press_reliably, Landing, End, AUTOMATIC_PLAN, MANUAL_PLAN};
use crate::geyser::lease;
use crate::geyser::{Button, GeyserRemote, RemoteStatus};
use crate::inverter::client::SolarClient;
use crate::inverter::types::{output_mode_name, InverterSnapshot};
use crate::notifications::{Importance, NotificationSink, Notifier, Reading as NotifyReading};
use crate::scooter::ScooterState;
use crate::storage::AppSettings;

mod gridcharge;
mod modes;
mod timed;

use modes::{connection_read, enter_window, follow_mode_write, hold_for_family_pick, offline_checks, probe_to_sbg, settle_probe, ModePort};
pub(crate) use modes::{write_and_read_back, SettingPort};
pub use gridcharge::SavedGridCharge;
use gridcharge::{grid_charge_problems, grid_charge_release, grid_charge_step, grid_charge_stop_offline, grid_night_brief, store_ai_grid_plan};

const SBG_MODE: u32 = 1;
const SOLAR_MODE: u32 = 0;
/// After the family changes the output mode by day, the app keeps it this long before deciding again.
const USER_HOLD_MINUTES: i64 = 60;
const NIGHT_USER_HOLD_MINUTES: i64 = 10;
/// Below this the panels can't carry a solar-only load, so SBG wouldn't help.
const SUN_LOAD_MIN_PV_W: f64 = 300.0;
const STUCK_SBG_SHORTFALL_W: f64 = 300.0;
const STUCK_SBG_MINUTES: i64 = 3;
const STUCK_SBG_COOLDOWN: Duration = Duration::from_secs(600);
const STUCK_SBG_SETTLE: Duration = Duration::from_secs(5);
const VERIFY_SETTLE: chrono::Duration = chrono::Duration::seconds(150);
const VERIFY_SAMPLE_INTERVAL: Duration = Duration::from_secs(60);
const VERIFY_SAMPLES_NEEDED: usize = 5;
const QUEUED_PRESS_MINUTES: i64 = 2;
const QUEUED_PRESS_TICK: Duration = Duration::from_secs(30);
const TIMED_TICK: Duration = Duration::from_secs(60);
const FAST_TICK: Duration = Duration::from_secs(60);
const NEAR_RESERVE_TICK: Duration = Duration::from_secs(300);
const NEAR_RESERVE_MARGIN: f64 = 5.0;
/// This close to the floor the battery can't run the house, so the AI isn't asked.
const NEAR_FLOOR_MARGIN: f64 = 3.0;
/// In Solar mode the inverter still draws about this much from the battery
/// until enough samples say otherwise; the reserve covers it until sunrise.
const STANDBY_DRAIN_FALLBACK_A: f64 = 1.0;
const DRAW_RATIO_FALLBACK: f64 = 1.1;
const DRAW_RATIO_RANGE: (f64, f64) = (1.0, 1.5);
const MAX_AI_FAILURES: u32 = 3;
const AI_RETRY_MINUTES: i64 = 15;
const SAMPLE_EVERY: Duration = Duration::from_secs(290);
/// A failed read right after a wake is usually Wi-Fi still reconnecting, so
/// it is retried soon instead of waiting the whole check interval.
const READ_RETRY: [Duration; 4] = [
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(120),
    Duration::from_secs(300),
];
const MIN_RECHECK_MINUTES: f64 = 15.0;
const MAX_RECHECK_MINUTES: f64 = 120.0;
const MAX_RESERVE_SOC: f64 = 95.0;
const OUTAGE_RETURN_SOC: f64 = 30.0;
const OUTAGE_RETURN_MAX_SOC: f64 = 70.0;
const HISTORY_NIGHTS: usize = 7;
const RECENT_DAYS: i64 = 7;
const OUTAGE_WINDOW_DAYS: i64 = 14;
const NIGHT_AI_ATTEMPTS: usize = 2;
const NIGHT_FALLBACK_RECHECK_MINUTES: u32 = 60;
const NIGHT_REFILL_TARGET_SOC: f64 = 95.0;
const DARK_DAY_RADIATION_KWH_M2: f64 = 1.0;
const DARK_DAY_RAIN_PCT: f64 = 70.0;
const DARK_DAY_MIN_REFILL_PTS: f64 = 5.0;
const DAY_LOAD_FALLBACK_W: f64 = 400.0;
const PV_SHAPE_DAYS: i64 = 21;
const INVERTER_EFFICIENCY: f64 = 0.9;
/// Smart load goes on once the battery drain has been at or above its
/// trigger for this share of the window, so a few minutes of oven or kettle
/// don't count.
const SMART_LOAD_HIGH_SHARE: f64 = 0.8;
const SMART_LOAD_POLL: Duration = Duration::from_secs(60);
/// A longer gap between drain readings starts the window over.
const SMART_LOAD_MAX_GAP_MINUTES: i64 = 5;
const HEAVY_LOAD_FALLBACK_W: f64 = 1000.0;
const DAY_DRAIN_A: f64 = 1.0;
/// By day SBG stays unless the sun is gone (see `day_switch_after`). In SBG a
/// new load is first taken from the battery while the panels ramp up, so
/// short drains are normal. PV under NO_SUN_PV_W is dark, under SUN_PV_W grey.
const NO_SUN_PV_W: f64 = 150.0;
const SUN_PV_W: f64 = 300.0;
/// Back on SBG once PV holds SUN_PV_W for SUN_BACK_MINUTES.
const SUN_BACK_MINUTES: i64 = 15;
/// The sky is judged on this many minutes of readings, so one bright reading
/// or a moment the battery rests doesn't restart the dim clock.
const SKY_WINDOW_MINUTES: i64 = 10;
/// Back on SBG from Solar only once the sun left today could refill this
/// many points, so a thin margin doesn't flip the mode back and forth.
const SUSTAINED_WINDOW_MINUTES: i64 = 16;
const SUSTAINED_MIN_READINGS: usize = 3;
const SUSTAINED_ABOVE_W: f64 = 500.0;
const SUSTAINED_HOLD_MINUTES: i64 = 60;
const LEND_BACK_PTS: f64 = 5.0;
const LEND_STEP_MINUTES: i64 = 15;
/// The house may draw the battery this far above the floor by day, when the
/// sun left today refills it.
const LEND_FLOOR_MARGIN_PTS: f64 = 5.0;
/// The forecast looks this many hours ahead (this hour included); its peak
/// radiation says whether the sun is coming.
const OUTLOOK_HOURS: i64 = 3;
const DARK_W_M2: f64 = 150.0;
const SUNNY_W_M2: f64 = 350.0;
/// The AI is only asked once the sky has been dim this long, and its hard
/// limits: no reversing within MIN_DAY_DWELL_MINUTES of a switch, at most
/// MAX_DAY_SWITCHES a day.
const DIM_ASK_MINUTES: i64 = 15;
const MIN_DAY_DWELL_MINUTES: i64 = 30;
const MAX_DAY_SWITCHES: u32 = 4;
const DAY_RECHECK_RANGE: (f64, f64) = (15.0, 60.0);
/// While the sky is dim on SBG the day tick is this short, so the last 90
/// minutes of samples handed to the AI are dense.
const DIM_TICK: Duration = Duration::from_secs(300);
const DAY_HISTORY_MINUTES: i64 = 90;
const DAY_HISTORY_STEP_MINUTES: i64 = 5;
const SUN_GONE_PV_W: f64 = 50.0;
/// On SBG, PV under NO_SUN_PV_W with the battery draining this long sends a
/// low-solar alert; it re-arms once PV is back to SUN_PV_W.
const LOW_PV_ALERT_MINUTES: i64 = 30;
const SUN_GONE_BEFORE_SUNSET_MINUTES: i64 = 60;
const BOOST_MINUTES: i64 = 3;
const BOOST_GAP_MINUTES: i64 = 5;
const MAX_BOOSTS_PER_NIGHT: u32 = 4;
const BOOST_RESERVE_MARGIN: f64 = 2.0;
const BOOST_POLL: Duration = Duration::from_secs(30);
const STARTUP_BATTERY_WAIT: Duration = Duration::from_secs(60);
const STARTUP_RECHECK: Duration = Duration::from_secs(10);
/// Before the usual night start the agent is only asked about starting the
/// battery early when it holds at least this much.
const EARLY_START_MIN_SOC: f64 = 60.0;
const GEYSER_REMOTE_RECHECK: Duration = Duration::from_secs(600);
const GEYSER_REMOTE_RETRY: Duration = Duration::from_secs(30);
const GEYSER_PRESS_GAP: Duration = Duration::from_millis(1500);
const UNSURE_PRESS_EXPIRY: Duration = Duration::from_secs(30 * 60);
const BATTERY_CHECK_SETTLE: Duration = Duration::from_secs(12);
const BATTERY_SAMPLES: usize = 5;
const BATTERY_SAMPLE_GAP: Duration = Duration::from_secs(2);
const MODE_SWITCH_SETTLE: Duration = Duration::from_secs(20);
/// After the app flips the mode for a geyser check, the cloud may still show
/// SBG for a while; that isn't the family taking over.
const MODE_PROBE_QUIET: Duration = Duration::from_secs(15 * 60);
const GEYSER_HOLD_WRITE_GAP: Duration = Duration::from_secs(3 * 60);
const LATE_WRITE_WINDOW: Duration = Duration::from_secs(60 * 60);
const LOADS_AI_ATTEMPTS: usize = 2;
const LOADS_RECENT_MINUTES: i64 = 90;

pub fn spawn(
    state: AutomationState,
    client: SolarClient,
    battery: BatteryState,
    scooter: ScooterState,
    notifier: Notifier,
    weather: SiteWeather,
    app: AppHandle,
) {
    tauri::async_runtime::spawn(async move {
        let agent = crate::ai::RustAgent::new(app.clone());
        let mut memory = EngineMemory::default();
        loop {
            let listening = !gate_open(&state).await;
            let may_act = !listening && matches!(*state.controller.borrow(), Hold::Clear);
            let mut config = state.saved_config().await;
            config.enabled &= state.ai_configured();
            let settings = crate::storage::load_app_settings(&app);
            let services = Services {
                app: &app,
                client: &client,
                battery: &battery,
                scooter: &scooter,
                notifier: &notifier,
                agent: &agent,
                weather: &weather,
            };
            let sleep_for = tick(&state, &services, &config, &settings, &mut memory, may_act).await;
            let sleep_for = capped(sleep_for, timed_pace(&state).await);
            let sleep_for = capped(sleep_for, memory.loads.family_run().then_some(TIMED_TICK));
            if !memory.settling {
                state.mark_ready().await;
            }
            let status = state.status().await;
            let now = Local::now().naive_local();
            let geyser_timed = status.loads.geyser.run_until.is_some_and(|until| until > now);
            crate::keep_awake::hold(state.timed.active() || geyser_timed);
            crate::events::emit(&app, crate::events::AUTOMATION_STATUS, status);
            tokio::select! {
                _ = tokio::time::sleep(sleep_for) => {}
                _ = state.wake.notified() => {}
                _ = gate_opens(&state), if listening => {}
            }
        }
    });
}

struct Services<'a> {
    app: &'a AppHandle,
    client: &'a SolarClient,
    battery: &'a BatteryState,
    scooter: &'a ScooterState,
    notifier: &'a Notifier,
    agent: &'a dyn AgentRunner,
    weather: &'a SiteWeather,
}

/// The collaborators a decision needs; split out so tests can run the state
/// machine without a network or an `AppHandle`.
struct Engine<'a> {
    state: &'a AutomationState,
    client: &'a SolarClient,
    modes: &'a dyn ModePort,
    notifier: &'a dyn NotificationSink,
    agent: &'a dyn AgentRunner,
    config: &'a AutomationConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Window {
    Day,
    Night,
}

impl Window {
    fn label(self) -> &'static str {
        match self {
            Window::Day => "day",
            Window::Night => "night",
        }
    }
}

struct Clock {
    now: NaiveDateTime,
    sunrise_today: NaiveDateTime,
    sunset_today: NaiveDateTime,
    sunrise_tomorrow: NaiveDateTime,
    night_start_hour: u32,
    /// The sunrise buffer: the night plan runs until the panels can carry
    /// the house, not just until the sun is up.
    morning_buffer: chrono::Duration,
}

impl Clock {
    /// Pins sunrise/sunset to today's and tomorrow's calendar dates. The sun
    /// times only move a minute or so a day, but a stale day (yesterday's
    /// sunrise just after midnight) would make the whole night look like day.
    fn for_today(
        now: NaiveDateTime,
        sunrise: NaiveDateTime,
        sunset: NaiveDateTime,
        next_sunrise: NaiveDateTime,
        night_start_hour: u32,
        sunrise_buffer_hours: f64,
    ) -> Self {
        let today = now.date();
        let tomorrow = today.succ_opt().unwrap_or(today);
        Self {
            now,
            sunrise_today: today.and_time(sunrise.time()),
            sunset_today: today.and_time(sunset.time()),
            sunrise_tomorrow: tomorrow.and_time(next_sunrise.time()),
            night_start_hour,
            morning_buffer: chrono::Duration::minutes((sunrise_buffer_hours * 60.0).round() as i64),
        }
    }

    /// When the day check takes over: sunrise plus the buffer.
    fn day_start(&self) -> NaiveDateTime {
        self.sunrise_today + self.morning_buffer
    }

    fn night_start_on(&self, date: NaiveDate) -> NaiveDateTime {
        date.and_hms_opt(self.night_start_hour, 0, 0).unwrap_or(self.now)
    }

    /// The night plan may begin at sunset (never later than the usual night
    /// start); before the usual start it only goes on battery early when the
    /// battery is high enough to carry the evening and the night.
    fn evening_start_on(&self, date: NaiveDate) -> NaiveDateTime {
        date.and_time(self.sunset_today.time()).min(self.night_start_on(date))
    }

    fn evening_start(&self) -> NaiveDateTime {
        self.evening_start_on(self.night())
    }

    /// Day runs from sunrise + buffer to sunset; the night plan then keeps the
    /// house on battery (or not) until the panels can take over.
    fn window(&self) -> Window {
        if self.now >= self.day_start() && self.now < self.evening_start_on(self.now.date()) {
            Window::Day
        } else {
            Window::Night
        }
    }

    fn next_sunrise(&self) -> NaiveDateTime {
        if self.now < self.day_start() {
            self.sunrise_today
        } else {
            self.sunrise_tomorrow
        }
    }

    /// The night that is running now, or the one coming up this evening.
    fn night(&self) -> NaiveDate {
        if self.now < self.day_start() {
            self.now.date().pred_opt().unwrap_or(self.now.date())
        } else {
            self.now.date()
        }
    }

    fn night_start(&self) -> NaiveDateTime {
        self.night_start_on(self.night())
    }

    fn next_solar_day(&self) -> NaiveDate {
        if self.now < self.day_start() {
            self.now.date()
        } else {
            self.now.date().succ_opt().unwrap_or(self.now.date())
        }
    }
}

struct Context {
    clock: Clock,
    latitude: f64,
    samples: Vec<Sample>,
    profile: NightProfile,
    day_profile: Vec<history::HourLoad>,
    day_base: Vec<history::HourLoad>,
    outages: Vec<Outage>,
    long_outages: Vec<Outage>,
    outcomes: Vec<history::NightOutcome>,
    solar_days: Vec<history::DaySolar>,
    forecast: Option<Forecast>,
    weather: Option<WeatherSummary>,
    standby_drain_a: f64,
    draw_ratio: f64,
    pv_ratio: f64,
    /// Today's expected panel output, pulled towards the last readings.
    today_pv: Vec<solar::PvPoint>,
    /// The last half hour's panels against the forecast (1.0 = as forecast).
    sky_factor: Option<f64>,
    reality: nowcast::Reality,
}

impl Context {
    #[cfg(test)]
    fn build(clock: Clock, latitude: f64, samples: Vec<Sample>, forecast: Option<Forecast>, config: &AutomationConfig) -> Self {
        Self::build_with(clock, latitude, samples, forecast, config, &[])
    }

    fn build_with(
        clock: Clock,
        latitude: f64,
        samples: Vec<Sample>,
        forecast: Option<Forecast>,
        config: &AutomationConfig,
        saved_errors: &[history::ForecastDay],
    ) -> Self {
        let profile = history::night_profile(&samples, clock.night(), HISTORY_NIGHTS);
        let day_profile = history::day_profile(&samples, clock.now.date(), RECENT_DAYS);
        let day_base = history::day_base_profile(&samples, clock.now.date(), RECENT_DAYS);
        let outages = history::outages(&samples, clock.now - chrono::Duration::days(RECENT_DAYS));
        let long_outages = history::outages(&samples, clock.now - chrono::Duration::days(OUTAGE_WINDOW_DAYS));
        let solar_days = history::daily_solar(&samples, clock.now.date(), RECENT_DAYS + 1);
        let outcomes = history::night_outcomes(&samples, clock.night(), HISTORY_NIGHTS);
        let standby_drain_a = history::standby_drain_a(&samples, clock.now - chrono::Duration::days(RECENT_DAYS))
            .unwrap_or(STANDBY_DRAIN_FALLBACK_A);
        let draw_ratio = history::draw_ratio(&samples, clock.now - chrono::Duration::days(RECENT_DAYS))
            .unwrap_or(DRAW_RATIO_FALLBACK)
            .clamp(DRAW_RATIO_RANGE.0, DRAW_RATIO_RANGE.1);
        let pv_samples = history::panel_samples(&samples, clock.now - chrono::Duration::days(PV_SHAPE_DAYS));
        let pv_ratio = forecast
            .as_ref()
            .and_then(|forecast| {
                loads::pv_ratio(&pv_samples, forecast, config.pv_array_watts, clock.now - chrono::Duration::days(RECENT_DAYS))
            })
            .unwrap_or_else(loads::default_pv_ratio);
        let mut today_pv = Vec::new();
        let mut sky_factor = None;
        let mut reality = nowcast::Reality::default();
        let mut corrected = None;
        let weather = forecast.as_ref().map(|forecast| {
            let shape = solar::PvShape::learn(
                &pv_samples,
                forecast,
                config.pv_array_watts,
                pv_ratio,
                clock.now - chrono::Duration::days(PV_SHAPE_DAYS),
                clock.sunrise_today,
                clock.sunset_today,
            );
            sky_factor = solar::live_factor(&shape, forecast, config.pv_array_watts, &pv_samples, clock.now);
            reality = nowcast::assess(&nowcast::Input {
                shape: &shape,
                forecast,
                samples: &pv_samples,
                pv_array_watts: config.pv_array_watts,
                now: clock.now,
                next_solar_day: clock.next_solar_day(),
                live_factor: sky_factor,
                saved: saved_errors,
            });
            let adjusted = nowcast::adjust(forecast, &reality, clock.now);
            today_pv = solar::expected_today(&shape, &adjusted, config.pv_array_watts, None, clock.now);
            let raw_today_pv = solar::expected_today(&shape, forecast, config.pv_array_watts, None, clock.now);
            let summary = weather::summarize(
                &adjusted,
                SummaryInput {
                    now: clock.now,
                    next_solar_day: clock.next_solar_day(),
                    night: clock.night(),
                    sunset: clock.sunset_today,
                    pv_array_watts: config.pv_array_watts,
                    pv_ratio,
                    solar_history: &solar_days,
                    today_pv: today_pv.clone(),
                    today_measured: solar::measured_today(&samples, clock.now),
                    forecast_check: Some(reality.check(raw_today_pv)),
                },
            );
            corrected = Some(adjusted);
            summary
        });
        let forecast = corrected.or(forecast);
        Self {
            clock,
            latitude,
            samples,
            profile,
            day_profile,
            day_base,
            outages,
            long_outages,
            outcomes,
            solar_days,
            forecast,
            weather,
            standby_drain_a,
            draw_ratio,
            pv_ratio,
            today_pv,
            sky_factor,
            reality,
        }
    }
}

fn normal_interval(config: &AutomationConfig) -> Duration {
    Duration::from_secs(config.check_interval_minutes.saturating_mul(60).max(60))
}

fn until(now: NaiveDateTime, next: Option<NaiveDateTime>, cap: Duration) -> Duration {
    match next {
        Some(next) if next > now => (next - now).to_std().unwrap_or(cap).min(cap).max(Duration::from_secs(30)),
        Some(_) => Duration::from_secs(30),
        None => cap,
    }
}

fn parse_local(iso: &str) -> Option<NaiveDateTime> {
    chrono::DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|dt| dt.with_timezone(&Local).naive_local())
}

fn capitalize(body: &str) -> String {
    let mut chars = body.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn hhmm(at: NaiveDateTime) -> String {
    at.format("%H:%M").to_string()
}

fn clock_time(at: NaiveDateTime) -> String {
    at.format("%-I:%M %p").to_string()
}

fn mode_label(mode: Option<u32>) -> Option<String> {
    mode.map(output_mode_name)
}

impl Engine<'_> {
    async fn notify_action(&self, body: &str) {
        let message = if self.config.dry_run {
            format!("[Dry run] Would {body}")
        } else {
            capitalize(body)
        };
        self.state.notify_event(message.clone()).await;
        self.notifier.send(Importance::Info, "Automation", &message);
    }

    async fn notify_info(&self, body: &str) {
        let message = if self.config.dry_run { format!("[Dry run] {body}") } else { body.to_string() };
        self.state.notify_event(message.clone()).await;
        self.notifier.send(Importance::Info, "Automation", &message);
    }

    async fn notify_alert(&self, body: &str) {
        let message = if self.config.dry_run { format!("[Dry run] {body}") } else { body.to_string() };
        self.state.notify_event(message.clone()).await;
        self.notifier.send(Importance::Alert, "Automation", &message);
    }

    async fn notify_family(&self, body: &str) {
        let message = if self.config.dry_run { format!("[Dry run] {body}") } else { body.to_string() };
        self.state.notify_event(message.clone()).await;
        self.notifier.send(Importance::Action, "Automation", &message);
    }

    async fn set_phase(&self, phase: Phase) {
        self.state.set_status(|status| status.phase = phase).await;
    }

    async fn set_reason(&self, reason: &str) {
        self.set_agent_reason(reason, None).await;
    }

    async fn set_agent_reason(&self, reason: &str, model: Option<&str>) {
        let reason = reason.to_string();
        let model = model.map(str::to_owned);
        self.state
            .set_status(|status| {
                status.ai_reason = Some(reason);
                status.ai_model = model;
            })
            .await;
    }

    #[allow(clippy::too_many_arguments)]
    fn record(
        &self,
        at: NaiveDateTime,
        window: Window,
        mode: &str,
        reserve_soc: Option<f64>,
        recheck_minutes: Option<u32>,
        confidence: Option<f64>,
        applied: bool,
        reason: &str,
    ) {
        self.record_by(None, at, window, mode, reserve_soc, recheck_minutes, confidence, applied, reason);
    }

    #[allow(clippy::too_many_arguments)]
    fn record_by(
        &self,
        model: Option<&str>,
        at: NaiveDateTime,
        window: Window,
        mode: &str,
        reserve_soc: Option<f64>,
        recheck_minutes: Option<u32>,
        confidence: Option<f64>,
        applied: bool,
        reason: &str,
    ) {
        let row = DecisionRow {
            at,
            window: window.label().into(),
            mode: mode.into(),
            reserve_soc,
            recheck_minutes,
            confidence,
            dry_run: self.config.dry_run,
            applied,
            reason: reason.into(),
            model: model.map(str::to_owned),
        };
        if let Err(error) = self.state.history.append_decision(&row) {
            tracing::warn!("could not record automation decision: {error}");
        }
    }

    /// Dry run never touches the inverter but reports success, so the engine
    /// follows the same path it would for real.
    async fn write_mode(&self, mode: u32) -> bool {
        if mode == SBG_MODE && self.state.battery_unread.load(std::sync::atomic::Ordering::SeqCst) {
            return false;
        }
        if self.config.dry_run {
            return true;
        }
        if self.state.timed.pins_mode() && !self.state.timed.puts_back_while_quitting(mode) {
            return false;
        }
        let earlier = self.state.mode_switch().filter(|switch| switch.mode == mode);
        if earlier.is_some_and(|switch| !switch.may_write()) {
            return false;
        }
        let mut switch = earlier.filter(|switch| switch.gave_up.is_none() || switch.safety).unwrap_or_else(|| PendingMode::new(mode));
        switch = PendingMode { tries: switch.tries + 1, written: false, at: Instant::now(), gave_up: None, ..switch };
        let picks = (self.state.mode_picks(), self.state.mode_attempts());
        self.state.set_pending_mode(Some(switch));
        let result = self.modes.write_output_mode(mode).await;
        if (self.state.mode_picks(), self.state.mode_attempts()) != picks {
            return false;
        }
        switch.written = result.is_ok();
        self.state.set_pending_mode(Some(switch));
        let mut failed = self.state.failed_mode_write.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match result {
            Ok(_) => {
                *failed = None;
                self.state.timed.wrote(Setting::OutputMode, mode);
                true
            }
            Err(error) => {
                tracing::warn!("automation could not write output mode {mode}: {error}");
                *failed = Some((mode, Instant::now()));
                false
            }
        }
    }

    async fn ai_failure(&self, already_notified: &mut bool, error: AgentError, holding: &str) {
        let why = error.user_reason();
        tracing::warn!("automation agent call failed: {error}");
        if !*already_notified {
            *already_notified = true;
            self.notify_info(&format!("AI unavailable ({why}) — keeping {holding}, retrying at the next check")).await;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NightPhase {
    Deciding,
    Verifying,
    OnBattery,
    ReserveKept,
    UserHold,
    Paused,
}

#[derive(Debug, Clone, PartialEq)]
struct ActivePlan {
    reserve_soc: f64,
    reason: String,
}

struct NightMemory {
    phase: NightPhase,
    /// The engine's own view of the output mode. In dry run it follows the
    /// writes the engine *would* have made, not the physical inverter.
    effective_mode: Option<u32>,
    sim_soc: Option<f64>,
    sim_updated_at: Option<NaiveDateTime>,
    est_soc: Option<f64>,
    est_updated_at: Option<NaiveDateTime>,
    est_notified: bool,
    plan: Option<ActivePlan>,
    next_check_at: Option<NaiveDateTime>,
    on_battery_since: Option<NaiveDateTime>,
    verify_started_at: Option<NaiveDateTime>,
    verify_samples: Vec<f64>,
    ai_failures: u32,
    ai_failure_notified: bool,
    engagements: u32,
    last_write_at: Option<Instant>,
    last_written_mode: Option<u32>,
    drain_samples: VecDeque<(NaiveDateTime, f64)>,
    smart_load_applied: Option<bool>,
    smart_load_released: bool,
    last_reserve_soc: Option<f64>,
    boost: Option<Boost>,
    boosts: u32,
    last_boost_end: Option<NaiveDateTime>,
    user_hold_until: Option<NaiveDateTime>,
    geyser_hold: bool,
    held_from_sbg: bool,
    geyser_write_at: Option<Instant>,
}

#[derive(Debug, Clone, PartialEq)]
struct Boost {
    until: NaiveDateTime,
    smart_load_was_on: bool,
}

impl Default for NightMemory {
    fn default() -> Self {
        Self {
            phase: NightPhase::Deciding,
            effective_mode: None,
            sim_soc: None,
            sim_updated_at: None,
            est_soc: None,
            est_updated_at: None,
            est_notified: false,
            plan: None,
            next_check_at: None,
            on_battery_since: None,
            verify_started_at: None,
            verify_samples: Vec::new(),
            ai_failures: 0,
            ai_failure_notified: false,
            engagements: 0,
            last_write_at: None,
            last_written_mode: None,
            drain_samples: VecDeque::new(),
            smart_load_applied: None,
            smart_load_released: false,
            last_reserve_soc: None,
            boost: None,
            boosts: 0,
            last_boost_end: None,
            user_hold_until: None,
            geyser_hold: false,
            held_from_sbg: false,
            geyser_write_at: None,
        }
    }
}

#[derive(Default)]
struct DayMemory {
    budget_spent: bool,
    effective_mode: Option<u32>,
    /// The family changed the output mode: the app keeps their choice until then.
    user_hold_until: Option<NaiveDateTime>,
    next_check_at: Option<NaiveDateTime>,
    last_write_at: Option<Instant>,
    last_written_mode: Option<u32>,
    smart_load_applied: Option<bool>,
    /// What the sky looks like and since when, for the sustained-sun rule.
    sky: Option<(Sky, NaiveDateTime)>,
    last_switch_at: Option<NaiveDateTime>,
    switches_today: u32,
    /// When the AI may be asked again: its own recheck time, or a retry after
    /// a failure.
    ai_next_at: Option<NaiveDateTime>,
    ai_failure_notified: bool,
    low_pv_since: Option<NaiveDateTime>,
    low_pv_notified: bool,
    /// Battery drain while the grid is off, for the outage warning.
    outage_drain: VecDeque<(NaiveDateTime, f64)>,
    outage_warned_at: Option<NaiveDateTime>,
    /// Since when, on Solar, the sun left today could refill enough to lend.
    lend_since: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sky {
    Sun,
    /// Some sun, but the battery is draining.
    Grey,
    /// No real sun and the battery is draining.
    Dark,
}

/// The forecast's peak radiation over the next few hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outlook {
    Dark,
    Mixed,
    Sunny,
}

struct SunCache {
    date: NaiveDate,
    latitude: f64,
    longitude: f64,
    info: SunInfo,
}

#[derive(Default)]
pub struct EngineMemory {
    window: Option<Window>,
    night: NightMemory,
    day: DayMemory,
    sun_cache: Option<SunCache>,
    blocked_notified: Option<String>,
    last_sample_at: Option<Instant>,
    last_mode: Option<u32>,
    dry_run: Option<bool>,
    started_at: Option<Instant>,
    settling: bool,
    read_failures: usize,
    water: WaterMemory,
    stuck_sbg_since: Option<Instant>,
    last_sbg_kick_at: Option<Instant>,
    loads: LoadsMemory,
    loads_restored: bool,
    loads_saved: Option<loads::SavedLoads>,
    geyser_remote: Option<(String, Instant, bool)>,
    lease: lease::LeaseState,
    standing_by: bool,
    sight: modes::BatterySight,
    mode_probe_at: Option<Instant>,
    probe_restore: Option<u32>,
    unconfirmed: Option<u32>,
    mode_asked: Option<u32>,
    seen_picks: u64,
    family_hold: Option<FamilyHold>,
    source_generation: Option<u64>,
    modes_loaded: bool,
    restored_modes: Option<SavedModes>,
    modes_saved: Option<SavedModes>,
    day_saved: Option<loads::SavedDay>,
    grid: gridcharge::GridMemory,
}

/// What the app switched on the inverter, kept across a restart so it can
/// still undo it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedModes {
    pub at: NaiveDateTime,
    #[serde(default)]
    day_smart_load: Option<bool>,
    #[serde(default)]
    night_smart_load: Option<bool>,
    #[serde(default)]
    day_written_mode: Option<u32>,
    #[serde(default)]
    night_written_mode: Option<u32>,
    #[serde(default)]
    probe_restore: Option<u32>,
    #[serde(default)]
    family_hold: Option<FamilyHold>,
}

/// A mode picked in the app, which nothing but the minimum battery overrides.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct FamilyHold {
    at: NaiveDateTime,
    until: NaiveDateTime,
    mode: Option<u32>,
}

const MODES_FRESH_HOURS: i64 = 12;
const WANTED_RETRY_MINUTES: i64 = 60;

impl SavedModes {
    fn empty(&self) -> bool {
        self.day_smart_load.is_none()
            && self.night_smart_load.is_none()
            && self.day_written_mode.is_none()
            && self.night_written_mode.is_none()
            && self.probe_restore.is_none()
            && self.family_hold.is_none()
    }

    pub(crate) fn unwritten(self) -> Self {
        Self { day_written_mode: None, night_written_mode: None, probe_restore: None, ..self }
    }

    fn differs(&self, other: &SavedModes) -> bool {
        let mut same_time = self.clone();
        same_time.at = other.at;
        same_time != *other
    }

    fn usable(&self, now: NaiveDateTime) -> bool {
        now >= self.at && (self.at.date() == now.date() || now - self.at <= chrono::Duration::hours(MODES_FRESH_HOURS))
    }
}

impl EngineMemory {
    fn saved_modes(&self, now: NaiveDateTime) -> SavedModes {
        SavedModes {
            at: now,
            day_smart_load: self.day.smart_load_applied,
            night_smart_load: self.night.smart_load_applied,
            day_written_mode: self.day.last_written_mode,
            night_written_mode: self.night.last_written_mode,
            probe_restore: self.probe_restore,
            family_hold: self.family_hold,
        }
    }

    fn load_modes(&mut self, saved: Option<SavedModes>, now: NaiveDateTime) {
        self.modes_loaded = true;
        self.probe_restore = saved.as_ref().filter(|saved| saved.usable(now)).and_then(|saved| saved.probe_restore);
        self.family_hold = saved.as_ref().and_then(|saved| saved.family_hold).filter(|hold| hold.until > now);
        if self.family_hold.is_some() {
            self.probe_restore = None;
        }
        self.restored_modes = saved.clone().filter(|saved| !saved.empty());
        self.modes_saved = saved;
    }

    fn restore_wanted_mode(&mut self, state: &AutomationState, now: NaiveDateTime) {
        let Some(wanted) = state.history.wanted_mode() else { return };
        let age = now - wanted.at;
        if age < chrono::Duration::zero() || age > chrono::Duration::hours(MODES_FRESH_HOURS) {
            return;
        }
        self.unconfirmed = Some(wanted.mode);
        if age <= chrono::Duration::minutes(WANTED_RETRY_MINUTES) {
            state.set_pending_mode(Some(PendingMode { tries: wanted.tries, written: true, ..PendingMode::new(wanted.mode) }));
        }
    }

    fn trust_only_what_is_seen(&mut self, seen: Option<u32>) {
        let Some(seen) = seen else { return };
        let (Some(wanted), Some(saved)) = (self.unconfirmed.take(), self.restored_modes.as_mut()) else { return };
        for written in [&mut saved.day_written_mode, &mut saved.night_written_mode] {
            *written = if wanted == seen { Some(seen) } else { written.and(Some(seen)) };
        }
    }

    fn apply_restored_modes(&mut self, now: NaiveDateTime) {
        let Some(saved) = self.restored_modes.take().filter(|saved| saved.usable(now)) else { return };
        self.day.smart_load_applied = self.day.smart_load_applied.or(saved.day_smart_load);
        self.night.smart_load_applied = self.night.smart_load_applied.or(saved.night_smart_load);
        self.day.last_written_mode = self.day.last_written_mode.or(saved.day_written_mode);
        self.night.last_written_mode = self.night.last_written_mode.or(saved.night_written_mode);
    }

    fn battery_source_changed(&mut self) {
        let night = NightMemory {
            last_written_mode: self.night.last_written_mode,
            smart_load_applied: self.night.smart_load_applied,
            ..NightMemory::default()
        };
        self.night = night;
        let day = &mut self.day;
        day.outage_drain.clear();
        day.outage_warned_at = None;
        day.lend_since = None;
        day.sky = None;
        day.low_pv_since = None;
        day.low_pv_notified = false;
        day.ai_next_at = None;
        day.ai_failure_notified = false;
        self.stuck_sbg_since = None;
        self.sight = modes::BatterySight::default();
        self.grid.source_changed();
    }

    fn reset_automation(&mut self) {
        self.restored_modes = None;
        self.window = None;
        self.night = NightMemory::default();
        self.day = DayMemory::default();
        self.sight = modes::BatterySight::default();
        self.blocked_notified = None;
        self.grid.reset_runtime();
    }
}

fn read_retry(memory: &mut EngineMemory, config: &AutomationConfig) -> Duration {
    let wait = READ_RETRY[memory.read_failures.min(READ_RETRY.len() - 1)];
    memory.read_failures += 1;
    wait.min(normal_interval(config))
}

async fn ensure_sun(memory: &mut EngineMemory, agent: &dyn AgentRunner, latitude: f64, longitude: f64) -> Result<SunInfo, AgentError> {
    let today = Local::now().date_naive();
    if let Some(cache) = &memory.sun_cache {
        if cache.date == today && same_place((cache.latitude, cache.longitude), (latitude, longitude)) {
            return Ok(cache.info.clone());
        }
    }
    let info = agent.run_sun(SunInput { latitude, longitude }).await?;
    memory.sun_cache = Some(SunCache {
        date: today,
        latitude,
        longitude,
        info: info.clone(),
    });
    Ok(info)
}

fn sample_source(battery: BatterySource, reading: &EngineReading) -> &'static str {
    match battery {
        BatterySource::Ble => match (reading.source, reading.battery_a.is_some()) {
            ("bms_only", _) => "bms_only",
            (_, true) => "inverter+bms",
            _ => "inverter",
        },
        BatterySource::Inverter => "inverter_battery",
        BatterySource::None | BatterySource::Unset => "no_battery",
    }
}

fn record_sample(state: &AutomationState, memory: &mut EngineMemory, reading: &EngineReading, battery: BatterySource, now: NaiveDateTime) {
    if memory.last_sample_at.is_some_and(|at| at.elapsed() < SAMPLE_EVERY) {
        return;
    }
    memory.last_sample_at = Some(Instant::now());
    let source = sample_source(battery, reading);
    let sample = Sample {
        at: now,
        soc: reading.soc,
        load_w: reading.load_w,
        pv_w: reading.pv_w,
        battery_a: reading.battery_a,
        battery_v: reading.batt_v,
        grid_on: reading.grid_on(),
        grid_basis: reading.grid_basis().as_str().into(),
        mode: reading.mode_name(),
        source: source.into(),
    };
    if let Err(error) = state.history.append_sample(&sample) {
        tracing::warn!("could not record sample to {}: {error}", state.history.root().display());
    }
}

async fn enter_blocked(state: &AutomationState, notifier: &dyn NotificationSink, memory: &mut EngineMemory, reason: &str) -> Duration {
    state
        .set_status(|status| {
            status.phase = Phase::Blocked;
            status.blocked_reason = Some(reason.to_string());
        })
        .await;
    if memory.blocked_notified.as_deref() != Some(reason) {
        memory.blocked_notified = Some(reason.to_string());
        state.notify_event(reason.to_string()).await;
        notifier.send(Importance::Alert, "Automation", reason);
    }
    Duration::from_secs(60)
}

async fn tick(
    state: &AutomationState,
    services: &Services<'_>,
    config: &AutomationConfig,
    settings: &AppSettings,
    memory: &mut EngineMemory,
    may_act: bool,
) -> Duration {
    if !memory.grid.loaded {
        memory.grid.loaded = true;
        memory.grid.saved = crate::storage::load_grid_charge(services.app);
        memory.grid.real = memory.grid.saved.clone().unwrap_or_default();
    }
    let sleep_for = tick_inner(state, services, config, settings, memory, may_act).await;
    memory.grid.startup_pending = false;
    state.timed.set_probing(memory.probe_restore.is_some());
    persist_grid(services, memory);
    sleep_for
}

async fn gate_open(state: &AutomationState) -> bool {
    tokio::time::timeout(Duration::ZERO, one_controller::settled(state)).await.unwrap_or(false)
}

async fn gate_opens(state: &AutomationState) {
    while !one_controller::settled(state).await {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

async fn stand_by(engine: &Engine<'_>) -> Duration {
    let reason = match &*engine.state.controller.borrow() {
        Hold::Held(reason) => reason,
        _ => "Making sure no other Solar Hub is running the automation before it acts",
    };
    engine.set_phase(Phase::Idle).await;
    engine.set_reason(reason).await;
    engine.state.set_status(|status| status.next_check_at = None).await;
    normal_interval(engine.config)
}

async fn rest(engine: &Engine<'_>, memory: &mut EngineMemory, standing_by: bool) -> Duration {
    if standing_by {
        stand_by(engine).await
    } else {
        idle(engine, memory).await
    }
}

async fn release_when_off(
    engine: &Engine<'_>,
    memory: &mut EngineMemory,
    reading: &EngineReading,
    now: NaiveDateTime,
    port: &dyn gridcharge::ChargerPort,
    standing_by: bool,
) -> Option<Duration> {
    if engine.config.enabled || standing_by {
        return None;
    }
    grid_charge_release(engine, memory, reading, now, port).await
}

/// A press the engine couldn't get to in time is dropped, so it never fires much later.
async fn expire_queued_press(state: &AutomationState, now: NaiveDateTime) {
    let queued = *state.geyser_queued_at.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if queued.is_none_or(|at| now - at <= chrono::Duration::minutes(QUEUED_PRESS_MINUTES)) {
        return;
    }
    let Some(request) = state.geyser_request.lock().await.take() else { return };
    let message = "Your geyser press waited more than 2 minutes because the app couldn't get to it, so it was dropped. Press again.";
    let key = request_key(request);
    if let Some(id) = state.geyser_jobs.id_of(key) {
        state.geyser_jobs.update(key, id, JobPhase::Failed, message);
    }
    state.refuse_geyser(message.into(), now);
}

async fn timed_pace(state: &AutomationState) -> Option<Duration> {
    if state.mirroring_mac.load(std::sync::atomic::Ordering::SeqCst) {
        return None;
    }
    if state.geyser_request.lock().await.is_some() {
        return Some(QUEUED_PRESS_TICK);
    }
    state.timed.active().then_some(TIMED_TICK)
}

fn live_soc(battery: &BatteryReading, config: &AutomationConfig) -> Option<f64> {
    battery.soc.filter(|_| config.battery_source.reads_battery() && battery.is_live())
}

async fn run_timed(
    engine: &Engine<'_>,
    services: &Services<'_>,
    settings: &AppSettings,
    memory: &mut EngineMemory,
    observed: timed::Observed,
    now: NaiveDateTime,
) -> Vec<(Setting, u32)> {
    let config = engine.config;
    let managed = config.enabled
        && !config.dry_run
        && config.battery_source.reads_battery()
        && settings.latitude.is_some()
        && settings.longitude.is_some()
        && agent::unavailable_reason(services.app).is_none();
    timed::step(engine, memory, timed::Call { port: services.client, observed, now, managed }).await
}

fn capped(wait: Duration, cap: Option<Duration>) -> Duration {
    cap.map_or(wait, |cap| wait.min(cap))
}

async fn tick_inner(
    state: &AutomationState,
    services: &Services<'_>,
    config: &AutomationConfig,
    settings: &AppSettings,
    memory: &mut EngineMemory,
    may_act: bool,
) -> Duration {
    if state.mirroring_mac.load(std::sync::atomic::Ordering::SeqCst) {
        let reason = if state.phone_direct.load(std::sync::atomic::Ordering::SeqCst) {
            "The Mac is out of reach, so this phone only shows values."
        } else {
            "This phone is mirroring the Mac."
        };
        state
            .set_status(|status| {
                status.phase = Phase::Paused;
                status.blocked_reason = Some(reason.into());
            })
            .await;
        return Duration::from_secs(30);
    }
    let standing_by = !may_act && config.enabled;
    memory.standing_by = standing_by;
    let observing;
    let config = if standing_by {
        observing = AutomationConfig { enabled: false, ..config.clone() };
        &observing
    } else {
        config
    };
    let now = Local::now().naive_local().with_nanosecond(0).unwrap_or_else(|| Local::now().naive_local());
    expire_queued_press(state, now).await;
    let started = *memory.started_at.get_or_insert_with(Instant::now);
    memory.settling = false;
    let source = config.battery_source;
    if !memory.modes_loaded {
        memory.load_modes(crate::storage::load_saved_modes(services.app), now);
        memory.restore_wanted_mode(state, now);
    }
    watch_source(memory, state.battery_source_generation());
    services.notifier.set_battery_source(source);
    let connection = services.battery.connection_status().await;
    let bms = if source == BatterySource::Ble && connection.connected {
        services.battery.latest_snapshot().await
    } else {
        None
    };
    // Right after launch the saved battery takes a few seconds to reconnect;
    // deciding before that means deciding without the battery %.
    if source == BatterySource::Ble && bms.is_none() && connection.reconnecting && started.elapsed() < STARTUP_BATTERY_WAIT {
        memory.settling = true;
        return STARTUP_RECHECK;
    }

    let (mut reading, soc) = match services.client.read_inverter_snapshot(None).await {
        Ok(snapshot) => {
            connection_read(state, memory);
            memory.last_mode = snapshot.output_mode().or(memory.last_mode);
            services.battery.record_inverter_snapshot(&snapshot, Some(true)).await;
            let battery = services.battery.resolve_reading(source, config, Utc::now()).await;
            services.battery.publish(services.app, battery.clone()).await;
            let soc = live_soc(&battery, config);
            (engine_reading(source, &snapshot, bms.as_ref(), &battery, config), soc)
        }
        Err(error) => {
            tracing::warn!("automation could not read inverter snapshot: {error}");
            let battery = services.battery.resolve_reading(source, config, Utc::now()).await;
            services.battery.publish(services.app, battery.clone()).await;
            let bms = bms.as_ref().filter(|_| source == BatterySource::Ble);
            let mut reading = bms.map(|bms| EngineReading::from_bms_only(bms, memory.last_mode, config));
            let engine = Engine {
                state,
                client: services.client,
                modes: services.client,
                notifier: services.notifier,
                agent: services.agent,
                config,
            };
            let observed = timed::Observed {
                soc: live_soc(&battery, config),
                reading_soc: reading.as_ref().and_then(|reading| reading.soc),
                grid_on: reading.as_ref().and_then(EngineReading::grid_on),
                rated_ah: reading.as_ref().map_or(0.0, |reading| reading.rated_capacity_ah),
                ..timed::Observed::default()
            };
            let writes = run_timed(&engine, services, settings, memory, observed, now).await;
            if let Some(reading) = reading.as_mut() {
                timed::patch(reading, &writes);
            }
            if source.reads_battery() {
                memory.sight.see(reading.as_ref().is_some_and(|reading| reading.soc.is_some()), now);
            }
            let Some(reading) = reading else {
                return read_retry(memory, config);
            };
            services.notifier.observe(NotifyReading { grid_on: reading.grid_on(), ..NotifyReading::default() }).await;
            record_sample(state, memory, &reading, source, now);
            state
                .set_status(|status| status.blocked_reason = Some("Inverter cloud unreachable — recording from the battery only".into()))
                .await;
            if config.enabled && agent::unavailable_reason(services.app).is_none() {
                offline_checks(&engine, memory, &reading, now, services.client).await;
                persist_modes(services, memory, now, state.timed.quitting());
            }
            return read_retry(memory, config);
        }
    };

    services.notifier.observe(notice_reading(source, &reading)).await;
    record_sample(state, memory, &reading, source, now);
    state
        .set_status(|status| {
            status.mode_name = reading.mode_name();
            status.blocked_reason = None;
        })
        .await;

    let engine = Engine {
        state,
        client: services.client,
        modes: services.client,
        notifier: services.notifier,
        agent: services.agent,
        config,
    };

    let observed = timed::Observed::of(&reading, soc);
    let writes = run_timed(&engine, services, settings, memory, observed, now).await;
    timed::patch(&mut reading, &writes);
    memory.trust_only_what_is_seen(reading.mode);
    if !standing_by {
        settle_probe(&engine, memory, &reading).await;
    }

    if !standing_by && !memory.grid.startup_seen {
        memory.grid.startup_seen = true;
        memory.grid.startup_pending = true;
    }
    let grid_cap = release_when_off(&engine, memory, &reading, now, services.client, standing_by).await;

    let (Some(latitude), Some(longitude)) = (settings.latitude, settings.longitude) else {
        if config.enabled {
            let cap = grid_charge_release(&engine, memory, &reading, now, services.client).await;
            return capped(enter_blocked(state, services.notifier, memory, "Set your location in Settings").await, cap);
        }
        return capped(rest(&engine, memory, standing_by).await, grid_cap);
    };

    let sun = match ensure_sun(memory, services.agent, latitude, longitude).await {
        Ok(sun) => sun,
        Err(error) if config.enabled => {
            let reason = format!("Could not read sun times: {}", error.user_reason());
            let cap = grid_charge_release(&engine, memory, &reading, now, services.client).await;
            return capped(enter_blocked(state, services.notifier, memory, &reason).await, cap);
        }
        Err(_) => return capped(rest(&engine, memory, standing_by).await, grid_cap),
    };
    let (Some(sunrise_today), Some(sunset_today), Some(sunrise_tomorrow)) = (
        parse_local(&sun.today.sunrise),
        parse_local(&sun.today.sunset),
        parse_local(&sun.tomorrow.sunrise),
    ) else {
        return normal_interval(config);
    };
    state
        .set_status(|status| {
            status.sunrise = Some(sun.today.sunrise.clone());
            status.sunset = Some(sun.today.sunset.clone());
        })
        .await;

    let force_weather = state.refresh_forecast.swap(false, std::sync::atomic::Ordering::SeqCst);
    let forecast = services.weather.forecast(latitude, longitude, force_weather).await;
    let weather_fetched_at = services.weather.fetched_at().await;
    let clock = Clock::for_today(
        now,
        sunrise_today,
        sunset_today,
        sunrise_tomorrow,
        config.night_start_hour,
        config.sunrise_buffer_hours,
    );
    let samples = state.history.recent_samples(now.date());
    let saved_errors = state.history.recent_forecast_days(now.date(), nowcast::HISTORY_DAYS);
    let ctx = Context::build_with(clock, latitude, samples, forecast, config, &saved_errors);
    for day in &ctx.reality.days {
        if let Err(error) = state.history.save_forecast_day(day) {
            tracing::warn!("couldn't save the forecast error: {error}");
        }
    }

    // Dry run's simulated state (e.g. "already on battery") doesn't match the
    // real inverter, so switching dry run on or off starts the window over.
    if memory.dry_run.is_some_and(|previous| previous != config.dry_run) {
        memory.reset_automation();
        state.set_pending_mode(None);
    }
    memory.dry_run = Some(config.dry_run);

    let sleep_for = if !config.enabled {
        capped(rest(&engine, memory, standing_by).await, grid_cap)
    } else if let Some(reason) = agent::unavailable_reason(services.app).filter(|_| config.battery_source.reads_battery()) {
        let cap = grid_charge_release(&engine, memory, &reading, now, services.client).await;
        capped(enter_blocked(state, services.notifier, memory, &reason).await, cap)
    } else {
        memory.blocked_notified = None;
        automate(&engine, memory, &reading, &ctx).await
    };

    sync_plan_status(&engine, memory, &ctx).await;
    let usual_outages = usual_outage_status(&ctx, &reading, config);
    state.set_status(|status| status.usual_outages = usual_outages).await;
    state.set_insights(build_insights(state, config, memory, weather_fetched_at, &reading, &ctx)).await;
    let water_next = water_reminder(state, services.notifier, memory, &reading, &ctx, config).await;
    let loads_next = loads_reminder(state, services, memory, &reading, &ctx, config, standing_by).await;
    if !standing_by {
        persist_modes(services, memory, now, state.timed.quitting());
    }
    let sleep_for = if memory.probe_restore.is_some() { sleep_for.min(FAST_TICK) } else { sleep_for };
    until(now, water_next.into_iter().chain(loads_next).min(), sleep_for)
}

fn persist_day(services: &Services<'_>, memory: &mut EngineMemory, now: NaiveDateTime) {
    let Some(saved) = memory.loads.saved_day(now) else { return };
    if memory.day_saved.as_ref().is_none_or(|last| saved.differs(last)) {
        match crate::storage::save_saved_day(services.app, &saved) {
            Ok(()) => memory.day_saved = Some(saved),
            Err(error) => tracing::warn!("could not save today's state: {error}"),
        }
    }
}

fn persist_grid(services: &Services<'_>, memory: &mut EngineMemory) {
    let grid = &mut memory.grid;
    if grid.saved.as_ref() == Some(&grid.real) || (grid.saved.is_none() && grid.real == SavedGridCharge::default()) {
        return;
    }
    match crate::storage::save_grid_charge(services.app, &grid.real) {
        Ok(()) => grid.saved = Some(grid.real.clone()),
        Err(error) => tracing::warn!("could not save the grid charging state: {error}"),
    }
}

fn persist_modes(services: &Services<'_>, memory: &mut EngineMemory, now: NaiveDateTime, quitting: bool) {
    let saved = match &memory.restored_modes {
        Some(restored) => SavedModes { probe_restore: memory.probe_restore, family_hold: memory.family_hold, ..restored.clone() },
        None => memory.saved_modes(now),
    };
    let saved = if quitting { saved.unwritten() } else { saved };
    if memory.modes_saved.as_ref().is_none_or(|last| saved.differs(last)) && !(memory.modes_saved.is_none() && saved.empty()) {
        match crate::storage::save_saved_modes(services.app, &saved) {
            Ok(()) => memory.modes_saved = Some(saved),
            Err(error) => tracing::warn!("could not save the modes the app set: {error}"),
        }
    }
}

fn engine_reading(
    source: BatterySource,
    snapshot: &InverterSnapshot,
    bms: Option<&BatterySnapshot>,
    battery: &BatteryReading,
    config: &AutomationConfig,
) -> EngineReading {
    let mut reading = match source {
        BatterySource::Ble => EngineReading::from_snapshot(snapshot, bms, config),
        _ => EngineReading::from_reading(battery, snapshot, config),
    };
    reading.estimates_draw = source == BatterySource::Inverter && !battery.has_current;
    reading
}

fn notice_reading(source: BatterySource, reading: &EngineReading) -> NotifyReading {
    match source {
        BatterySource::Ble => {
            let from_inverter = reading.source == "inverter";
            NotifyReading {
                grid_on: reading.grid_on(),
                soc: from_inverter.then_some(reading.soc).flatten(),
                current_a: from_inverter.then_some(reading.charge_a.or(Some(-reading.discharge_a))).flatten(),
                ..NotifyReading::default()
            }
        }
        BatterySource::Inverter => NotifyReading {
            grid_on: reading.grid_on(),
            soc: reading.soc,
            current_a: reading.battery_a,
            ..NotifyReading::default()
        },
        BatterySource::None | BatterySource::Unset => NotifyReading { grid_on: reading.grid_on(), ..NotifyReading::default() },
    }
}

fn battery_watts(source: BatterySource, reading: &EngineReading) -> Option<f64> {
    match source {
        BatterySource::Ble => reading
            .battery_a
            .or(reading.charge_a)
            .or(Some(-reading.discharge_a))
            .map(|amps| amps * pack_volts(reading)),
        BatterySource::Inverter => reading.battery_a.map(|amps| amps * pack_volts(reading)).or_else(|| {
            reading
                .load_w
                .filter(|_| reading.grid_on() == Some(false))
                .map(|load| -(load - reading.pv_w.unwrap_or(0.0)).max(0.0))
        }),
        BatterySource::None | BatterySource::Unset => None,
    }
}

fn watch_source(memory: &mut EngineMemory, generation: u64) -> bool {
    let changed = memory.source_generation.is_some_and(|seen| seen != generation);
    if changed {
        memory.battery_source_changed();
    }
    memory.source_generation = Some(generation);
    changed
}

fn smart_load_allowed(source: BatterySource, reading: &EngineReading) -> bool {
    match source {
        BatterySource::Ble => true,
        BatterySource::Inverter => reading.battery_a.is_some(),
        BatterySource::None | BatterySource::Unset => false,
    }
}

async fn automate(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading, ctx: &Context) -> Duration {
    let config = engine.config;
    let window = ctx.clock.window();
    enter_window(engine.state, memory, window);
    memory.apply_restored_modes(ctx.clock.now);
    if engine.state.force_check.swap(false, std::sync::atomic::Ordering::SeqCst) {
        memory.night.next_check_at = None;
        memory.loads.ask_ai_now();
    }
    let unread = config.battery_source.reads_battery() && memory.sight.see(reading.soc.is_some(), ctx.clock.now);
    engine.state.battery_unread.store(unread, std::sync::atomic::Ordering::SeqCst);
    let pinned = engine.state.timed.pins_mode();
    hold_for_family_pick(engine, memory, reading, ctx).await;
    let held = modes::family_hold_step(engine, memory, reading, ctx).await.filter(|_| !pinned);
    if pinned {
        engine.set_phase(Phase::UserHold).await;
        engine.set_reason("Holding what you set until your timer ends").await;
    } else if held.is_none() {
        follow_mode_write(engine, memory, reading, ctx).await;
    }
    if !config.battery_source.reads_battery() {
        let cap = undo_app_changes(engine, memory, reading, ctx.clock.now).await;
        let grid_cap = grid_charge_release(engine, memory, reading, ctx.clock.now, engine.client).await;
        engine.set_phase(Phase::NoBattery).await;
        engine.set_reason("No battery: the loads run on spare sun only").await;
        let cap = cap.into_iter().chain(grid_cap).min();
        return cap.map_or(normal_interval(config), |cap| normal_interval(config).min(cap));
    }
    let sleep_for = match window {
        _ if pinned => normal_interval(config),
        _ if held.is_some() => until(ctx.clock.now, held, normal_interval(config)),
        _ if unread => modes::hold_unread(engine, memory, reading, ctx).await,
        Window::Night => night_tick(engine, memory, reading, ctx).await,
        Window::Day => day_tick(engine, memory, reading, ctx).await,
    };
    let grid_cap = if config.grid_charge_enabled {
        grid_charge_step(engine, memory, reading, ctx, engine.client).await
    } else {
        grid_charge_release(engine, memory, reading, ctx.clock.now, engine.client).await
    };
    let sleep_for = capped(sleep_for, grid_cap);
    let smart_load_cap = if smart_load_allowed(config.battery_source, reading) {
        apply_smart_load(engine, memory, reading, ctx).await
    } else {
        release_smart_load(engine, memory, reading, ctx.clock.now).await
    };
    let sleep_for = smart_load_cap.map_or(sleep_for, |cap| sleep_for.min(cap));
    let stuck = if pinned || held.is_some() || unread { None } else { recover_stuck_sbg(engine, memory, reading).await };
    let sleep_for = capped(capped(sleep_for, stuck), memory.sight.due_in(ctx.clock.now));
    if engine.state.pending_mode().is_some() || memory.probe_restore.is_some() {
        sleep_for.min(FAST_TICK)
    } else {
        sleep_for
    }
}

async fn undo_app_changes(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading, now: NaiveDateTime) -> Option<Duration> {
    let smart_load = release_smart_load(engine, memory, reading, now).await;
    let mode = restore_app_mode(engine, memory, reading, now).await;
    match (smart_load, mode) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (left, right) => left.or(right),
    }
}

async fn release_smart_load(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading, now: NaiveDateTime) -> Option<Duration> {
    if engine.state.timed.smart_load_hold().is_some() {
        return None;
    }
    let ours = memory.day.smart_load_applied == Some(true) || memory.night.smart_load_applied == Some(true);
    if !ours || reading.grid_on() == Some(false) {
        return None;
    }
    let already_off = reading.smart_load == Some(false);
    if !already_off && !engine.config.dry_run {
        if let Err(error) = engine.client.write_smart_load(None, false).await {
            tracing::warn!("automation could not release smart load: {error}");
            return Some(FAST_TICK);
        }
        engine.state.timed.wrote(Setting::SmartLoad, 0);
    }
    for applied in [&mut memory.day.smart_load_applied, &mut memory.night.smart_load_applied] {
        if *applied == Some(true) {
            *applied = Some(false);
        }
    }
    if !already_off {
        let reason = "disable smart load — the app no longer manages it, so everything can run";
        let window = memory.window.unwrap_or(Window::Night);
        engine.record(now, window, "smart_load_off", None, None, None, true, &capitalize(reason));
        engine.notify_action(reason).await;
    }
    None
}

async fn restore_app_mode(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading, now: NaiveDateTime) -> Option<Duration> {
    if memory.night.last_written_mode != Some(SBG_MODE) && memory.day.last_written_mode != Some(SBG_MODE) {
        return None;
    }
    match reading.mode {
        Some(SBG_MODE) => {}
        Some(_) => {
            memory.night.last_written_mode = None;
            memory.day.last_written_mode = None;
            return None;
        }
        None => return None,
    }
    if reading.grid_on() == Some(false) {
        return None;
    }
    if !engine.write_mode(SOLAR_MODE).await {
        return Some(FAST_TICK);
    }
    let written = (!engine.config.dry_run).then_some(SOLAR_MODE);
    memory.night.last_written_mode = written;
    memory.day.last_written_mode = written;
    memory.night.effective_mode = Some(SOLAR_MODE);
    memory.day.effective_mode = Some(SOLAR_MODE);
    let reason = "switch to Solar — the app no longer manages the output mode";
    let window = memory.window.unwrap_or(Window::Night);
    engine.record(now, window, "solar", None, None, None, true, &capitalize(reason));
    engine.notify_action(reason).await;
    None
}

async fn water_reminder(
    state: &AutomationState,
    notifier: &dyn NotificationSink,
    memory: &mut EngineMemory,
    reading: &EngineReading,
    ctx: &Context,
    config: &AutomationConfig,
) -> Option<NaiveDateTime> {
    let done_on = state.water_done_on().await;
    let step = water::step(
        &mut memory.water,
        &WaterInput {
            now: ctx.clock.now,
            soc: reading.soc,
            pv_w: reading.pv_w,
            load_w: reading.load_w,
            forecast: ctx.forecast.as_ref(),
            pv_ratio: ctx.pv_ratio,
            config,
            done_on,
            no_battery: !config.battery_source.reads_battery(),
        },
    );
    if let Some(body) = step.notify.as_ref().filter(|_| !memory.loads.ai_live(ctx.clock.now)) {
        notifier.send(Importance::Action, water::TITLE, body);
    }
    state.set_status(|status| status.water = step.status).await;
    step.next_at
}

/// The geyser, scooter and water motor share the spare sun; see `loads`.
async fn loads_reminder(
    state: &AutomationState,
    services: &Services<'_>,
    memory: &mut EngineMemory,
    reading: &EngineReading,
    ctx: &Context,
    config: &AutomationConfig,
    standing_by: bool,
) -> Option<NaiveDateTime> {
    let now = ctx.clock.now;
    let today = now.date();
    let source = config.battery_source;
    let no_battery = !source.reads_battery();
    let scooter = services.scooter;
    let ev_reading = scooter
        .latest()
        .await
        .and_then(|read| read.soc.map(|soc| loads::EvReading { soc, at: read.read_at, live: read.power_cycled }));
    let watching_run = memory.loads.evening_active(now);
    let remote_ready = config.enabled && geyser_remote_ready(memory, config, watching_run).await;
    let family_run = memory.loads.family_run();
    let end_ready = family_run && geyser_answers(memory, config, false).await;
    let topup_settings = state.geyser_topups().await;
    let ble_connected = source == BatterySource::Ble && services.battery.connection_status().await.connected;
    let mode_hold = memory.night.phase == NightPhase::UserHold
        || memory.night.user_hold_until.is_some_and(|hold| now < hold)
        || memory.family_hold.is_some_and(|hold| now < hold.until)
        || state.timed.pins_mode();
    let mode_settling = memory.mode_probe_at.is_some_and(|at| at.elapsed() < MODE_PROBE_QUIET);
    let tonight_start = ctx.clock.night_start_on(today);
    let tonight_needs_soc = reading.soc.and_then(|_| {
        night_trajectory(ctx, reading, config, tonight_start, 100.0, None)
            .0
            .last()
            .map(|point| (100.0 - point.soc).max(0.0))
    });
    let typical = |hour: u32| base_day_load(ctx, hour).or_else(|| typical_day_load(ctx, hour));
    let water_pending =
        config.water_reminder_enabled && state.water_done_on().await != Some(today) && now.hour() < config.water_end_hour;
    let geyser_done_on = state.geyser_done_on().await;
    let geyser_skip_on = state.geyser_skip_on().await;
    let geyser_asks = state.geyser_asks().await;
    let ev_skip_on = state.ev_skip_on().await;
    let hotplate_on = state.hotplate_on().await;
    let hotplate_skip_on = state.hotplate_skip_on().await;
    let ev_checked_on = state.ev_checked_on().await;
    let generation = state.loads_generation.load(std::sync::atomic::Ordering::SeqCst);
    let answer = state.loads_answer.lock().await.take();
    let corrections = state.geyser_jobs.corrections();
    let edits = std::mem::take(&mut *state.loads_edits.lock().await);
    let namings = std::mem::take(&mut *state.load_namings.lock().await);
    let appliances = state.appliances.lock().await.clone();
    expire_queued_press(state, now).await;
    let geyser_request = state.geyser_request.lock().await.take();
    let resume = state.geyser_resume.swap(false, std::sync::atomic::Ordering::SeqCst);
    let boost = state.geyser_boost().await;
    let request_key = geyser_request.map(request_key);
    let board = geyser_board(config, family_run).await;
    let (geyser_heard_at, geyser_heard_button) = board.as_ref().and_then(|status| heard_from(status, now)).unzip();
    if !memory.lease.handled_loaded {
        memory.lease.handled_loaded = true;
        memory.lease.handled = crate::storage::load_auto_off_handled(services.app);
    }
    let leased = |family_run: bool| config.enabled && geyser_remote_wanted(config) || family_run && !config.geyser_esp32_host.is_empty();
    let controlled = leased(family_run);
    let auto_off = board.as_ref().filter(|_| controlled).and_then(|status| lease::fired(status, now, memory.lease.handled.as_ref()));
    if !memory.loads_restored {
        memory.loads_restored = true;
        if let Some(saved) = crate::storage::load_saved_loads(services.app) {
            if memory.loads.restore(saved, now) {
                tracing::info!("loads: picked up what was on before the restart");
            }
        }
        if let Some(saved) = crate::storage::load_saved_day(services.app) {
            if memory.loads.restore_day(saved.clone(), now) {
                tracing::info!("loads: picked up today's state from before the restart");
                memory.day_saved = Some(saved);
            }
        }
    }
    memory.loads.mark_gap(now);
    let catch_up_ready = memory.loads.catch_up_ready(state.cloud_filled(), now);
    state.catching_up.store(memory.loads.gap().is_some() && !catch_up_ready, std::sync::atomic::Ordering::SeqCst);
    if catch_up_ready {
        let caught = memory.loads.catch_up(&loads::CatchUp {
            samples: &ctx.samples,
            now,
            config,
            appliances: &appliances,
            sunrise: ctx.clock.sunrise_today,
            sunset: ctx.clock.sunset_today,
            hotplate_open: hotplate_on != Some(today) && hotplate_skip_on != Some(today),
        });
        tracing::info!("loads: caught up on the time the app wasn't watching");
        if caught.hotplate_cooked {
            match crate::storage::save_hotplate_on(services.app, today) {
                Ok(()) => *state.hotplate_on.lock().await = Some(today),
                Err(error) => tracing::warn!("could not save today's cooking day: {error}"),
            }
        }
    }
    let recent_from = ctx.samples.partition_point(|sample| sample.at < now - chrono::Duration::minutes(LOADS_RECENT_MINUTES));
    let ev_reader_busy = scooter.busy().await;
    let grid_before = memory.loads.grid_now().is_some();
    let automatic = state.ai_configured() && !standing_by;
    let mut step = loads::step(
        &mut memory.loads,
        &LoadsInput {
            now,
            daytime: ctx.clock.window() == Window::Day,
            sunset: ctx.clock.sunset_today,
            soc: reading.soc,
            rated_ah: if no_battery { 0.0 } else { reading.rated_capacity_ah },
            volts: pack_volts(reading),
            max_charge_a: reading.max_charge_a,
            charge_a: reading.charge_a,
            battery_w: battery_watts(source, reading),
            pv_w: reading.pv_w,
            load_w: reading.load_w,
            forecast: ctx.forecast.as_ref(),
            pv_ratio: ctx.pv_ratio,
            pv_curve: &ctx.today_pv,
            sky_factor: ctx.sky_factor,
            typical_load: &typical,
            tonight_needs_soc,
            config,
            water_pending,
            geyser_done_on,
            geyser_skip_on,
            geyser_asks,
            ev_skip_on,
            hotplate_on,
            hotplate_skip_on,
            ev_checked_on,
            answer,
            edits: &edits,
            ai_available: agent::unavailable_reason(services.app).is_none() && !no_battery,
            recent: &ctx.samples[recent_from..],
            ev_reading,
            ev_reader_busy,
            remote_ready,
            end_ready,
            geyser_request,
            geyser_heard_at,
            geyser_heard_button: geyser_heard_button.flatten(),
            appliances: &appliances,
            namings: &namings,
            grid_on: reading.grid_on(),
            solar_mode: reading.mode == Some(SOLAR_MODE),
            no_battery,
            press_on_load: source != BatterySource::Ble,
            automatic,
            topups: loads::TopUpInput { sun: topup_settings.sun, evening: topup_settings.evening, mode_hold, mode_settling },
            auto_off,
            smart_load_on: state.smart_load_just_set().unwrap_or(reading.smart_load == Some(true)),
            resume,
            boost,
            history: &ctx.samples,
        },
    );
    if state.geyser_jobs.corrections() != corrections {
        step.geyser_command = None;
    }
    match step.refused.take() {
        Some(reason) => state.refuse_geyser(reason, now),
        None if step.accepted => state.clear_geyser_refusal(),
        None => {}
    }
    if let Some(fired) = auto_off {
        memory.lease.handled = Some(fired);
        if let Err(error) = crate::storage::save_auto_off_handled(services.app, &fired) {
            tracing::warn!("could not save the handled auto-off: {error}");
        }
    }
    if !automatic {
        step.asks.clear();
        step.ai_request = None;
        step.ev_read = None;
        step.notify.retain(|notice| (family_run || notice.importance == Importance::Info) && notice.title == loads::GEYSER_TITLE);
    }
    if !step.learned.is_empty() {
        let mut known = state.appliances.lock().await;
        for learned in &step.learned {
            match known.iter_mut().find(|appliance| appliance.name.trim().eq_ignore_ascii_case(learned.name.trim())) {
                Some(appliance) => *appliance = learned.clone(),
                None => known.push(learned.clone()),
            }
        }
        if let Err(error) = crate::storage::save_appliances(services.app, &known) {
            tracing::warn!("could not save the appliances: {error}");
        }
    }
    for notice in &step.notify {
        if notice.importance == Importance::Info {
            state.notify_event(format!("{}: {}", notice.title, notice.body)).await;
        }
        services.notifier.send(notice.importance, notice.title, &notice.body);
    }
    for ask in &step.asks {
        ask_family(state, services, ask, today);
        if ask.about == loads::AskAbout::Geyser {
            if let Some(asks) = memory.loads.geyser_asks() {
                match crate::storage::save_geyser_asks(services.app, &asks) {
                    Ok(()) => *state.geyser_asks.lock().await = Some(asks),
                    Err(error) => tracing::warn!("could not save the geyser asks: {error}"),
                }
            }
        }
    }
    let saved = memory.loads.saved(now);
    if memory.loads_saved.as_ref().is_none_or(|last| saved.differs(last)) {
        match crate::storage::save_saved_loads(services.app, &saved) {
            Ok(()) => memory.loads_saved = Some(saved),
            Err(error) => tracing::warn!("could not save the loads: {error}"),
        }
    }
    if let Some(line) = &step.log {
        loads_log(state, now, line);
    }
    if let Some(key) = request_key.filter(|_| step.geyser_command.is_none()) {
        if let Some(id) = state.geyser_jobs.id_of(key) {
            let note = step.notify.iter().rev().find(|notice| notice.importance == Importance::Info && notice.title == loads::GEYSER_TITLE);
            let message = note.map_or_else(|| "Nothing to press.".to_string(), |notice| notice.body.clone());
            state.geyser_jobs.update(key, id, JobPhase::Note, message);
        }
    }
    let pressed_now = step.geyser_command.is_some();
    if let Some(command) = step.geyser_command {
        tracing::info!("geyser: pressing {:?} for {:?} — {}", command.buttons, command.intent, step.status.geyser.row.note.as_deref().unwrap_or(""));
        let night = ctx.clock.window() != Window::Day || now >= ctx.clock.sunset_today;
        let quiet = memory.loads.take_quiet_press();
        let probe = match press_check(source, night, config.dry_run, reading.mode, ble_connected) {
            PressCheck::NightProbe if !quiet => battery_probe(state, services, memory, reading, config, now).await,
            PressCheck::NightProbe => None,
            PressCheck::DaySbg => Some(None),
            PressCheck::HouseLoad => None,
        };
        let before = match probe {
            Some(_) => battery_draw_w(services.battery).await,
            None => None,
        };
        let sent = press_and_record(state, services, memory, &command, now, config, request_key).await;
        if let Some(before_w) = before.filter(|_| sent.is_some_and(|sent| sent != loads::Sent::Failed)) {
            tokio::time::sleep(BATTERY_CHECK_SETTLE).await;
            if let Some(after_w) = battery_draw_w(services.battery).await {
                let check = loads::BatteryCheck { before_w, after_w };
                let grid_after = grid_read(services, config).await;
                let steady = grid_steady(reading.grid_on(), grid_after);
                loads_log(state, now, &serde_json::json!({ "at": now, "battery_check": { "before_w": before_w, "after_w": after_w, "grid_after": grid_after } }));
                if !night {
                    memory.loads.geyser_battery_hint(&command, check, config);
                } else if !steady {
                    memory.loads.geyser_battery_waits(&command, check, config);
                } else if let Some(message) = memory.loads.geyser_battery_checked(&command, check, now, config) {
                    if memory.loads.geyser_check_failed() {
                        services.notifier.send(Importance::Alert, loads::GEYSER_TITLE, &message);
                    } else {
                        state.notify_event(format!("{}: {message}", loads::GEYSER_TITLE)).await;
                        services.notifier.send(Importance::Info, loads::GEYSER_TITLE, &message);
                    }
                }
            }
        }
        if let Some(restore) = probe.flatten() {
            restore_mode(&press_engine(state, services, config), memory, restore).await;
        }
    }
    if let Some(power_cycle) = step.ev_read {
        spawn_scooter_read(state, services, config, power_cycle);
    }
    if step.ev_checked {
        match crate::storage::save_day(services.app, "ev_checked_on", Some(today)) {
            Ok(()) => *state.ev_checked_on.lock().await = Some(today),
            Err(error) => tracing::warn!("could not save today's scooter check: {error}"),
        }
    }
    if step.hotplate_cooked {
        match crate::storage::save_hotplate_on(services.app, today) {
            Ok(()) => *state.hotplate_on.lock().await = Some(today),
            Err(error) => tracing::warn!("could not save today's cooking day: {error}"),
        }
    }
    let night = ctx.clock.window() != Window::Day || now >= ctx.clock.sunset_today;
    let belief = memory.loads.lease_belief(now, config);
    let evening_run = memory.loads.evening_active(now);
    let ending = family_run || memory.loads.family_run();
    let lease_next = if standing_by && !ending {
        None
    } else {
        let controlled = leased(ending);
        let call = lease::Sync { host: &config.geyser_esp32_host, controlled, now, night, board, pressed: pressed_now, belief, evening_run };
        memory.lease.sync(call).await
    };
    let mut next_at = step.next_at.into_iter().chain(lease_next).min();
    if memory.loads.grid_now().is_some() != grid_before {
        next_at = Some(now);
    }
    let mut status = step.status;
    finish_checked_jobs(state, status.geyser.check.as_ref());
    status.ev.reading = scooter.busy().await;
    status.ev.read_error = scooter.last_error().await;
    state.set_status(|current| current.loads = status).await;
    state.mark_ready().await;
    if let Some((mut input, checker)) = step.ai_request {
        input.now = with_part_of_day(
            now.format("%A %d %b %Y, %H:%M").to_string(),
            now.time(),
            ctx.clock.sunrise_today.time(),
            ctx.clock.sunset_today.time(),
        );
        crate::events::emit(services.app, crate::events::AUTOMATION_STATUS, state.status().await);
        ask_loads(state, services.agent, &mut memory.loads, input, checker, reading.load_w, now, generation).await;
        next_at = Some(now);
    }
    persist_day(services, memory, now);
    next_at
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PressCheck {
    NightProbe,
    DaySbg,
    HouseLoad,
}

fn press_check(source: BatterySource, night: bool, dry_run: bool, mode: Option<u32>, ble_connected: bool) -> PressCheck {
    if source != BatterySource::Ble || dry_run {
        return PressCheck::HouseLoad;
    }
    if night {
        return PressCheck::NightProbe;
    }
    if mode == Some(SBG_MODE) && ble_connected {
        return PressCheck::DaySbg;
    }
    PressCheck::HouseLoad
}

/// When a geyser button last went out: the family's own remote heard by the
/// ESP32's receiver, or a press on the ESP32's web page. The app's own presses
/// show up here too, which is harmless: they count as recent already.
async fn geyser_board(config: &AutomationConfig, ending: bool) -> Option<RemoteStatus> {
    if !geyser_remote_wanted(config) && !(ending && !config.geyser_esp32_host.is_empty()) {
        return None;
    }
    GeyserRemote::new(&config.geyser_esp32_host).status().await.ok()
}

fn heard_from(status: &RemoteStatus, now: NaiveDateTime) -> Option<(NaiveDateTime, Option<Button>)> {
    let heard = status.last_heard.as_deref().filter(|name| !name.is_empty()).zip(status.last_heard_s_ago);
    let pressed = status.last_button.as_deref().filter(|name| !name.is_empty()).zip(status.last_pressed_s_ago);
    let (name, ago) = heard.into_iter().chain(pressed).min_by_key(|(_, ago)| *ago)?;
    Some((now - chrono::Duration::seconds(ago as i64), Button::parse(name)))
}

/// Sends a question with Yes and No buttons; the answer goes where the
/// dashboard's own buttons would send it.
fn ask_family(state: &AutomationState, services: &Services<'_>, ask: &loads::Ask, today: chrono::NaiveDate) {
    let (state, app, about) = (state.clone(), services.app.clone(), ask.about);
    services.notifier.ask(ask.title, &ask.body, about.buttons(), move |reply| {
        let Some(yes) = reply else { return };
        tauri::async_runtime::spawn(async move {
            match about {
                loads::AskAbout::Loads => {
                    *state.loads_answer.lock().await = Some(if yes { loads::LoadsAnswer::Yes } else { loads::LoadsAnswer::No });
                    state.set_status(|status| status.loads.question = None).await;
                }
                loads::AskAbout::Geyser => {
                    if let Err(error) = super::commands::apply_geyser_cloudy(&app, &state, yes).await {
                        tracing::warn!("could not save the geyser answer: {error}");
                    }
                }
                loads::AskAbout::Tank => {
                    if yes {
                        match crate::storage::save_day(&app, "water_done_on", Some(today)) {
                            Ok(()) => *state.water_done_on.lock().await = Some(today),
                            Err(error) => tracing::warn!("could not save the filled tank: {error}"),
                        }
                    }
                    state.loads_edits.lock().await.push(loads::LoadEdit {
                        load: loads::LoadKind::Water,
                        state: if yes { loads::EditState::Done } else { loads::EditState::Off },
                        watts: None,
                        kwh: None,
                        soc: None,
                    });
                }
            }
            tracing::info!("loads: answered {} from the notification", if yes { "yes" } else { "no" });
            state.loads_touched();
        });
    });
}

fn geyser_remote_wanted(config: &AutomationConfig) -> bool {
    config.geyser_enabled && !config.dry_run && config.geyser_auto_control && !config.geyser_esp32_host.is_empty()
}

async fn geyser_remote_ready(memory: &mut EngineMemory, config: &AutomationConfig, fresh: bool) -> bool {
    if config.dry_run || !config.geyser_auto_control {
        return false;
    }
    geyser_answers(memory, config, fresh).await
}

async fn geyser_answers(memory: &mut EngineMemory, config: &AutomationConfig, fresh: bool) -> bool {
    let host = &config.geyser_esp32_host;
    if host.is_empty() {
        return false;
    }
    if let Some((checked_host, at, ready)) = &memory.geyser_remote {
        let wait = if *ready { GEYSER_REMOTE_RECHECK } else { GEYSER_REMOTE_RETRY };
        if checked_host == host && at.elapsed() < wait && !fresh {
            return *ready;
        }
    }
    let ready = match GeyserRemote::new(host).status().await {
        Ok(_) => true,
        Err(error) => {
            tracing::warn!("geyser remote unavailable: {error}");
            false
        }
    };
    memory.geyser_remote = Some((host.clone(), Instant::now(), ready));
    ready
}

/// A mode write that errored (often the Mac half-asleep) may still have
/// reached the inverter. When the mode it asked for shows up, that was the
/// app's own change, so it is taken as written instead of as the family
/// taking over.
fn adopt_late_write(engine: &Engine<'_>, written: &mut Option<u32>, effective: &mut Option<u32>, reading: &EngineReading) {
    let mut failed = engine.state.failed_mode_write.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((mode, at)) = *failed else { return };
    if at.elapsed() > LATE_WRITE_WINDOW {
        *failed = None;
    } else if reading.mode == Some(mode) {
        tracing::info!("output mode {mode} showed up after a write that errored: taken as the app's own");
        *written = Some(mode);
        *effective = Some(mode);
        *failed = None;
    }
}

fn request_key(request: loads::GeyserRequest) -> &'static str {
    match request {
        loads::GeyserRequest::Toggle(button) => button.as_str(),
        loads::GeyserRequest::Switch(loads::GeyserIntent::Off) => "off",
        loads::GeyserRequest::Switch(loads::GeyserIntent::On(_)) | loads::GeyserRequest::For { .. } => "on",
    }
}

fn button_names(command: &GeyserCommand) -> String {
    command.buttons.iter().map(|button| button.label()).collect::<Vec<_>>().join(" and ")
}

const JOB_CHECK_PATIENCE: Duration = Duration::from_secs(15 * 60);

fn finish_checked_jobs(state: &AutomationState, check: Option<&loads::GeyserCheck>) {
    let jobs = &state.geyser_jobs;
    for (key, id, waited) in jobs.awaiting_check() {
        match check {
            Some(check) if check.state == loads::CheckState::Confirmed => jobs.update(&key, id, JobPhase::Done, "Confirmed on the load."),
            Some(check) if check.state == loads::CheckState::NotConfirmed => {
                let message = if key == "on" {
                    format!("{} It may also be switched off at its own Power button, or the remote isn't reaching it. The app never presses Power.", check.note)
                } else {
                    check.note.clone()
                };
                jobs.update(&key, id, JobPhase::Failed, message);
            }
            _ if waited > JOB_CHECK_PATIENCE => jobs.update(&key, id, JobPhase::Note, "Pressed; the load hasn't shown it yet."),
            _ => {}
        }
    }
}

async fn press_and_record(
    state: &AutomationState,
    services: &Services<'_>,
    memory: &mut EngineMemory,
    command: &GeyserCommand,
    now: NaiveDateTime,
    config: &AutomationConfig,
    job_key: Option<&'static str>,
) -> Option<loads::Sent> {
    let buttons: Vec<&str> = command.buttons.iter().map(|button| button.as_str()).collect();
    let job = job_key.and_then(|key| state.geyser_jobs.id_of(key).map(|id| (key, id)));
    if job.is_none() && !clear_to_press(memory, config, now).await {
        loads_log(state, now, &serde_json::json!({ "at": now, "pressed": buttons, "held": "an earlier press was never confirmed and may have gone out" }));
        return None;
    }
    let Some(sent) = press_geyser(state, config, command, job).await else {
        memory.loads.geyser_cancelled();
        loads_log(state, now, &serde_json::json!({ "at": now, "pressed": buttons, "dropped": "a newer press replaced it" }));
        return None;
    };
    loads_log(state, now, &serde_json::json!({ "at": now, "pressed": buttons, "ok": sent == loads::Sent::Pressed, "sent": format!("{sent:?}") }));
    if sent == loads::Sent::Failed {
        let message = match command.intent {
            loads::GeyserIntent::Off => "The ESP32 geyser remote didn't answer, so nothing was pressed and the geyser's elements are still on. Switch them off on the panel.",
            loads::GeyserIntent::On(_) if job.is_some() => "The ESP32 geyser remote didn't answer, so nothing was pressed. Try again from the panel.",
            loads::GeyserIntent::On(_) => "The ESP32 geyser remote didn't answer, so nothing was pressed. Back to reminders for today.",
        };
        services.notifier.send(Importance::Alert, loads::GEYSER_TITLE, message);
    } else {
        services.notifier.clear_alerts(loads::GEYSER_TITLE);
    }
    if sent != loads::Sent::Failed {
        memory.lease.own_pressed = memory.lease.own_pressed.or(lease::Mask::from_buttons(&command.buttons));
    }
    memory.loads.geyser_sent(command, now, sent);
    if sent == loads::Sent::Failed && job.is_some() {
        state.refuse_geyser("The ESP32 geyser remote didn't answer, so nothing was pressed.".into(), now);
    }
    if let Some((key, id)) = job {
        match sent {
            loads::Sent::Pressed => state.geyser_jobs.await_check(key, id, format!("Pressed {}, checking the load…", button_names(command))),
            loads::Sent::Unsure => state.geyser_jobs.await_check(key, id, format!("Sent {}, but the geyser remote never confirmed it. Checking the load to see if it went through…", button_names(command))),
            loads::Sent::Failed => {}
        }
    }
    Some(sent)
}

/// The app's own presses wait while an earlier press that never got a reply
/// is still unaccounted for: the ESP32's status says whether it took effect,
/// and a second press on a guess would undo it.
async fn clear_to_press(memory: &mut EngineMemory, config: &AutomationConfig, now: NaiveDateTime) -> bool {
    let Some((earlier, at)) = memory.loads.unsure_press() else { return true };
    let ago = (now - at).to_std().unwrap_or_default();
    if ago > UNSURE_PRESS_EXPIRY {
        memory.loads.clear_unsure_press();
        return true;
    }
    let Some(button) = earlier.buttons.last().copied() else {
        memory.loads.clear_unsure_press();
        return true;
    };
    match GeyserRemote::new(&config.geyser_esp32_host).status().await {
        Ok(status) => match landing(&status, button, ago) {
            Landing::NotLanded => {
                tracing::info!("geyser: the unanswered {} press never took effect: pressing is clear", button.as_str());
                memory.loads.clear_unsure_press();
                true
            }
            Landing::Landed => {
                tracing::info!("geyser: the unanswered {} press did take effect: not pressing again", button.as_str());
                memory.loads.geyser_sent(&earlier, at, loads::Sent::Pressed);
                false
            }
            Landing::Unverifiable => false,
        },
        Err(error) => {
            tracing::warn!("geyser: can't check the unanswered press ({error}): not pressing");
            false
        }
    }
}

fn press_engine<'a>(state: &'a AutomationState, services: &Services<'a>, config: &'a AutomationConfig) -> Engine<'a> {
    Engine {
        state,
        client: services.client,
        modes: services.client,
        notifier: services.notifier,
        agent: services.agent,
        config,
    }
}

/// At night a press is read on the live battery, which needs the battery to
/// carry the house: with the grid on and the inverter not in SBG, it goes to
/// SBG for the check. `Some(restore)` means the check can run; `restore`
/// holds the mode to put back afterwards, if one was changed.
async fn battery_probe(
    state: &AutomationState,
    services: &Services<'_>,
    memory: &mut EngineMemory,
    reading: &EngineReading,
    config: &AutomationConfig,
    now: NaiveDateTime,
) -> Option<Option<u32>> {
    if !services.battery.connection_status().await.connected {
        return None;
    }
    let mode = if memory.night.geyser_hold { memory.night.effective_mode } else { reading.mode };
    let allowed = config.enabled && !state.timed.pins_mode() && memory.family_hold.is_none_or(|hold| now >= hold.until) && agent::unavailable_reason(services.app).is_none();
    if let Some(previous) = mode.filter(|mode| allowed && *mode != SBG_MODE && reading.grid_on() != Some(false)) {
        memory.probe_restore = Some(previous);
        state.timed.set_probing(true);
        persist_modes(services, memory, now, state.timed.quitting());
    }
    let probe = probe_to_sbg(services.client, memory, mode, reading.grid_on(), allowed).await;
    if let Some(previous) = memory.probe_restore.filter(|_| probe.is_none()) {
        restore_mode(&press_engine(state, services, config), memory, previous).await;
    }
    if matches!(probe, Some(Some(_))) {
        tokio::time::sleep(MODE_SWITCH_SETTLE).await;
    }
    probe
}

async fn restore_mode(engine: &Engine<'_>, memory: &mut EngineMemory, mode: u32) {
    engine.state.set_pending_mode(None);
    if engine.write_mode(mode).await {
        memory.mode_probe_at = Some(Instant::now());
    }
}

/// The battery's draw in watts (discharge positive), averaged over a few
/// BMS frames so one fridge compressor kick doesn't decide it.
async fn battery_draw_w(battery: &BatteryState) -> Option<f64> {
    let mut samples = Vec::new();
    for index in 0..BATTERY_SAMPLES {
        if index > 0 {
            tokio::time::sleep(BATTERY_SAMPLE_GAP).await;
        }
        if let Some(bms) = battery.latest_snapshot().await.filter(|bms| bms.voltage > 0.0) {
            samples.push(-bms.current * bms.voltage);
        }
    }
    (samples.len() >= 3).then(|| samples.iter().sum::<f64>() / samples.len() as f64)
}

fn grid_steady(before: Option<bool>, after: Option<bool>) -> bool {
    before.is_some() && before == after
}

async fn grid_read(services: &Services<'_>, config: &AutomationConfig) -> Option<bool> {
    let snapshot = services.client.read_inverter_snapshot(None).await.ok()?;
    let bms = services.battery.latest_snapshot().await;
    EngineReading::from_snapshot(&snapshot, bms.as_ref(), config).grid_on()
}

/// `None` means a newer press from the panel replaced this one before
/// anything went out.
async fn press_geyser(state: &AutomationState, config: &AutomationConfig, command: &GeyserCommand, job: Option<(&'static str, u64)>) -> Option<loads::Sent> {
    let remote = GeyserRemote::new(&config.geyser_esp32_host);
    let jobs = &state.geyser_jobs;
    let epoch = jobs.engine_epoch();
    let plan = if job.is_some() { &MANUAL_PLAN } else { &AUTOMATIC_PLAN };
    let corrections = jobs.corrections();
    let cancelled = || jobs.corrections() != corrections || (job.is_some() && jobs.engine_epoch() != epoch);
    for (index, button) in command.buttons.iter().enumerate() {
        if index > 0 {
            tokio::time::sleep(GEYSER_PRESS_GAP).await;
        }
        let end = press_reliably(&remote, *button, plan, &cancelled, &mut |step| {
            if let Some((key, id)) = job {
                jobs.update(key, id, JobPhase::Working, step_text(step));
            }
        })
        .await;
        let first = index == 0;
        match &end {
            End::Pressed { checked } => {
                if *checked {
                    tracing::info!("geyser remote gave no reply to {} but its status shows the press", button.as_str());
                }
            }
            End::Unverified(error) => {
                tracing::warn!("geyser remote may have pressed {} (no reply, can't check): {error}", button.as_str());
                return Some(loads::Sent::Unsure);
            }
            End::Rejected(error) | End::NotPressed(error) => {
                tracing::warn!("geyser remote could not press {}: {error}", button.as_str());
                if let (Some((key, id)), true) = (job, first) {
                    jobs.update(key, id, JobPhase::Failed, failure_text(&end));
                }
                return Some(if first { loads::Sent::Failed } else { loads::Sent::Unsure });
            }
            End::Cancelled { may_have_gone } => {
                if first && !may_have_gone {
                    if let Some((key, id)) = job {
                        jobs.update(key, id, JobPhase::Note, failure_text(&end));
                    }
                    return None;
                }
                return Some(loads::Sent::Unsure);
            }
        }
    }
    Some(loads::Sent::Pressed)
}

/// Bluetooth reads take a while, so they run beside the engine and the
/// next tick picks the result up.
fn spawn_scooter_read(state: &AutomationState, services: &Services<'_>, config: &AutomationConfig, power_cycle: bool) {
    let scooter = services.scooter.clone();
    let notifier = services.notifier.clone();
    let wake = state.wake.clone();
    let name = config.ev_ble_name.clone();
    let mac = config.ev_ble_mac.clone();
    tauri::async_runtime::spawn(async move {
        let mac = Some(mac.as_str()).filter(|mac| !mac.is_empty());
        match scooter.read(&name, mac, power_cycle).await {
            Ok(_) => wake.notify_one(),
            Err(error) if error.contains("may still be ON") => {
                notifier.send(Importance::Alert, loads::EV_TITLE, "Couldn't switch the scooter off after reading its charge — check it and switch it off by hand.");
            }
            Err(_) => {}
        }
    });
}

/// Asks the AI for the loads, checks the answer, and sends it back once with
/// the problems before falling back to the app's own plan.
async fn ask_loads(
    state: &AutomationState,
    agent: &dyn AgentRunner,
    memory: &mut LoadsMemory,
    mut input: agent::LoadsAiInput,
    checker: loads::Checker,
    load_w: Option<f64>,
    now: NaiveDateTime,
    generation: u64,
) {
    let first_today = !memory.ai_decided_today(now);
    let mut rejected = None;
    for attempt in 1..=LOADS_AI_ATTEMPTS {
        let changed = state.loads_changed.notified();
        if state.loads_generation.load(std::sync::atomic::Ordering::SeqCst) != generation {
            return;
        }
        let answer = tokio::select! {
            answer = agent.run_loads(input.clone()) => answer,
            _ = changed => {
                tracing::info!("loads AI round dropped: the family changed a load");
                return;
            }
        };
        let decision = match answer {
            Ok(decision) => decision,
            Err(error) => {
                tracing::warn!("loads AI failed: {error}");
                memory.ai_failed(now);
                return;
            }
        };
        let checked = checker.check(&decision);
        loads_log(
            state,
            now,
            &serde_json::json!({
                "at": now,
                "ai_attempt": attempt,
                "model": decision.model,
                "running": decision.running.iter().map(|r| format!("{} {:.0} W since {}", r.load, r.watts, r.since)).collect::<Vec<_>>(),
                "reason": decision.reason,
                "problems": checked.as_ref().err(),
            }),
        );
        match checked {
            Ok(verified) => {
                let scooter_changed = memory.scooter_first_today(now) != Some(decision.scooter_first);
                memory.apply_ai(verified, &decision, load_w, now);
                if first_today || scooter_changed {
                    let mode = if decision.scooter_first { "loads_scooter_first" } else { "loads" };
                    record_loads_decision(state, now, mode, &decision.reason, decision.model.clone());
                }
                return;
            }
            Err(problems) => {
                tracing::warn!("loads AI answer {attempt} failed the checks: {}", problems.join(" | "));
                input.problems = problems.clone();
                rejected = Some((decision, problems));
            }
        }
    }
    if let Some((decision, problems)) = rejected {
        record_loads_decision(state, now, "loads_fallback", &problems.join(" "), decision.model.clone());
        memory.ai_rejected(now, problems, decision.reason, decision.model);
    }
}

fn loads_log(state: &AutomationState, now: NaiveDateTime, line: &serde_json::Value) {
    if let Err(error) = state.history.append_loads_log(now, line) {
        tracing::warn!("could not write the loads log: {error}");
    }
}

fn record_loads_decision(state: &AutomationState, now: NaiveDateTime, mode: &str, reason: &str, model: Option<String>) {
    let row = DecisionRow {
        at: now,
        window: Window::Day.label().into(),
        mode: mode.into(),
        reserve_soc: None,
        recheck_minutes: None,
        confidence: None,
        dry_run: false,
        applied: false,
        reason: reason.into(),
        model,
    };
    if let Err(error) = state.history.append_decision(&row) {
        tracing::warn!("could not record the loads decision: {error}");
    }
}

async fn idle(engine: &Engine<'_>, memory: &mut EngineMemory) -> Duration {
    memory.reset_automation();
    memory.seen_picks = engine.state.mode_picks();
    memory.family_hold = None;
    engine.state.battery_unread.store(false, std::sync::atomic::Ordering::SeqCst);
    if memory.probe_restore.is_none() {
        engine.state.set_pending_mode(None);
    }
    engine
        .state
        .set_status(|status| {
            status.phase = Phase::Idle;
            status.reserve_soc = None;
            status.next_check_at = None;
            status.effective_mode = None;
            status.family_hold_until = None;
        })
        .await;
    normal_interval(engine.config)
}

async fn sync_plan_status(engine: &Engine<'_>, memory: &EngineMemory, ctx: &Context) {
    let (effective, reserve, next_check) = match memory.window {
        Some(Window::Night) => (
            memory.night.effective_mode,
            matches!(memory.night.phase, NightPhase::Verifying | NightPhase::OnBattery)
                .then(|| memory.night.plan.as_ref().map(|plan| plan.reserve_soc))
                .flatten(),
            memory.night.next_check_at,
        ),
        Some(Window::Day) => (memory.day.effective_mode, None, memory.day.next_check_at),
        None => (None, None, None),
    };
    let nights = ctx.profile.nights_with_data;
    let night = (memory.window == Some(Window::Night)).then_some(&memory.night);
    let boost_until = night.and_then(|night| night.boost.as_ref().map(|boost| boost.until));
    let boosts = night.map_or(0, |night| night.boosts);
    engine
        .state
        .set_status(|status| {
            status.effective_mode = mode_label(effective);
            status.reserve_soc = reserve;
            status.next_check_at = next_check;
            status.history_nights = nights;
            status.boost_until = boost_until;
            status.boosts_tonight = boosts;
        })
        .await;
}

#[derive(Clone)]
struct ClampedPlan {
    on_battery: bool,
    reserve_soc: f64,
    recheck_minutes: u32,
    confidence: f64,
    reason: String,
    model: Option<String>,
    grid_charge: Option<agent::GridChargeAnswer>,
}

/// The lowest reserve that still keeps the battery at the floor by morning:
/// after the switch to Solar the inverter keeps drawing its standby current
/// from the battery until the panels take over.
fn standby_reserve(ctx: &Context, reading: &EngineReading, config: &AutomationConfig) -> f64 {
    standby_reserve_from(ctx, reading, config, ctx.clock.now)
}

fn standby_reserve_from(ctx: &Context, reading: &EngineReading, config: &AutomationConfig, from: NaiveDateTime) -> f64 {
    let end = ctx.clock.next_sunrise() + ctx.clock.morning_buffer;
    let end = if end < from { end + chrono::Duration::days(1) } else { end };
    let hours = ((end - from).num_minutes().max(0) as f64) / 60.0;
    let rated_ah = if reading.rated_capacity_ah > 0.0 { reading.rated_capacity_ah } else { config.capacity_ah };
    let drain_pct = ctx.standby_drain_a * soc_per_ah(rated_ah) * hours;
    (config.min_soc_percent + drain_pct).ceil().min(MAX_RESERVE_SOC)
}

fn clamp_night_plan(plan: agent::NightPlan, min_reserve: f64) -> ClampedPlan {
    let reserve = if plan.reserve_soc.is_finite() { plan.reserve_soc } else { MAX_RESERVE_SOC };
    ClampedPlan {
        on_battery: plan.mode.eq_ignore_ascii_case("sbg"),
        reserve_soc: reserve.round().clamp(min_reserve, MAX_RESERVE_SOC),
        recheck_minutes: clamp_recheck(plan.recheck_minutes),
        confidence: plan.confidence,
        reason: plan.reason,
        model: plan.model,
        grid_charge: plan.grid_charge,
    }
}

#[derive(Debug, Clone, PartialEq)]
struct RefillOutlook {
    radiation_kwh_m2: f64,
    rain_prob_pct: Option<f64>,
    expected_pv_kwh: f64,
    refill_pts: f64,
}

impl RefillOutlook {
    fn dark_day(&self) -> bool {
        self.radiation_kwh_m2 < DARK_DAY_RADIATION_KWH_M2 || self.rain_prob_pct.is_some_and(|rain| rain >= DARK_DAY_RAIN_PCT)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct NightRequirement {
    min_reserve: f64,
    stay_solar: bool,
}

/// How many battery points the coming day's sun puts back after the house's
/// own daytime load (the geyser, scooter, motor and hotplate go on the grid
/// when the sun can't carry them), from the forecast hour by hour and what the panels
/// have really given per forecast radiation. `None` without a forecast for
/// that day, the panel size or the battery size.
fn refill_outlook(ctx: &Context, reading: &EngineReading, config: &AutomationConfig) -> Option<RefillOutlook> {
    if config.pv_array_watts <= 0.0 || reading.rated_capacity_ah <= 0.0 {
        return None;
    }
    let forecast = ctx.forecast.as_ref()?;
    let date = ctx.clock.next_solar_day();
    let day = forecast.day(date)?;
    let radiation = day.radiation_kwh_m2?;
    let volts = pack_volts(reading);
    let per_ah = soc_per_ah(reading.rated_capacity_ah);
    let fallback_w = if ctx.day_base.is_empty() {
        DAY_LOAD_FALLBACK_W
    } else {
        ctx.day_base.iter().map(|hour| hour.load_w).sum::<f64>() / ctx.day_base.len() as f64
    };
    let mut points = 0.0;
    for hour in 0..24 {
        let at = date.and_hms_opt(hour, 30, 0)?;
        let pv = forecast.radiation_during(at).unwrap_or(0.0) * config.pv_array_watts / 1000.0 * ctx.pv_ratio;
        let net = pv - base_day_load(ctx, hour).unwrap_or(fallback_w);
        if net > 0.0 {
            let amps = reading.max_charge_a.map_or(net / volts, |max| (net / volts).min(max));
            points += amps * per_ah;
        }
    }
    Some(RefillOutlook {
        radiation_kwh_m2: radiation,
        rain_prob_pct: day.rain_prob_pct,
        expected_pv_kwh: radiation * config.pv_array_watts / 1000.0 * ctx.pv_ratio,
        refill_pts: points.min(100.0),
    })
}

/// The lowest reserve from which the coming day's sun still brings the
/// battery back to full. On a dark day the evening spend (SOC now down to the
/// reserve) is also capped by the refill, and with next to no refill the
/// house stays on Solar.
fn night_requirement(outlook: Option<&RefillOutlook>, standby_reserve: f64, soc: f64) -> NightRequirement {
    let Some(outlook) = outlook else {
        return NightRequirement { min_reserve: standby_reserve, stay_solar: false };
    };
    let dark = outlook.dark_day();
    let mut min_reserve = standby_reserve.max((NIGHT_REFILL_TARGET_SOC - outlook.refill_pts).ceil());
    if dark {
        min_reserve = min_reserve.max((soc - outlook.refill_pts).ceil());
    }
    NightRequirement {
        min_reserve: min_reserve.min(MAX_RESERVE_SOC),
        stay_solar: dark && outlook.refill_pts < DARK_DAY_MIN_REFILL_PTS,
    }
}

fn outlook_text(outlook: &RefillOutlook, coming_day: &str) -> String {
    let rain = outlook.rain_prob_pct.map_or(String::new(), |rain| format!(", {rain:.0}% rain chance"));
    format!(
        "{coming_day}'s sun ({:.1} kWh/m²{rain}) is expected to put back only about {:.0}% of the battery after the house's daytime load",
        outlook.radiation_kwh_m2, outlook.refill_pts
    )
}

fn night_plan_problems(
    plan: &ClampedPlan,
    outlook: Option<&RefillOutlook>,
    requirement: NightRequirement,
    soc: f64,
    coming_day: &str,
) -> Vec<String> {
    let Some(outlook) = outlook else {
        return Vec::new();
    };
    if !plan.on_battery || soc <= plan.reserve_soc {
        return Vec::new();
    }
    let facts = outlook_text(outlook, coming_day);
    if requirement.stay_solar {
        return vec![format!(
            "{facts}, so don't run the house on battery tonight: choose \"solar\" with a reserve of at least {:.0}%.",
            requirement.min_reserve
        )];
    }
    if plan.reserve_soc < requirement.min_reserve {
        return vec![format!(
            "A {:.0}% reserve can't be back to {NIGHT_REFILL_TARGET_SOC:.0}% by sunset: {facts}. Use a reserve of at least {:.0}%.",
            plan.reserve_soc, requirement.min_reserve
        )];
    }
    Vec::new()
}

fn night_fallback_plan(outlook: Option<&RefillOutlook>, requirement: NightRequirement, coming_day: &str) -> ClampedPlan {
    let facts = outlook.map_or_else(String::new, |outlook| format!("{} — ", outlook_text(outlook, coming_day)));
    ClampedPlan {
        on_battery: false,
        reserve_soc: requirement.min_reserve,
        recheck_minutes: NIGHT_FALLBACK_RECHECK_MINUTES,
        confidence: 0.0,
        reason: format!(
            "Solar mode — {facts}so the battery is kept, with a {:.0}% reserve.",
            requirement.min_reserve
        ),
        model: None,
        grid_charge: None,
    }
}

/// Asks the AI for the night plan, checks its reserve against the refill
/// estimate, and sends it back once with the problem before falling back to
/// Solar mode with a reserve the check accepts.
async fn ask_night(
    engine: &Engine<'_>,
    ctx: &Context,
    reading: &EngineReading,
    mut input: NightInput,
    soc: f64,
) -> Result<ClampedPlan, AgentError> {
    let config = engine.config;
    let standby = standby_reserve(ctx, reading, config);
    let outlook = refill_outlook(ctx, reading, config);
    let requirement = night_requirement(outlook.as_ref(), standby, soc);
    let coming_day = input.coming_day.clone();
    let brief = input.grid_charge.clone();
    let cut = input.outage_return.clone();
    let cut_reserve = cut.as_ref().map_or(0.0, |cut| cut.reserve_soc);
    let mut rejected: Vec<String> = Vec::new();
    let mut chosen = None;
    let mut raised = None;
    for attempt in 1..=NIGHT_AI_ATTEMPTS {
        let answer = match engine.agent.run_night(input.clone()).await {
            Ok(answer) => answer,
            Err(error) if rejected.is_empty() => return Err(error),
            Err(error) => {
                tracing::warn!("night AI retry failed after a rejected answer: {error}");
                break;
            }
        };
        let mut plan = clamp_night_plan(answer, standby);
        let mut problems = night_plan_problems(&plan, outlook.as_ref(), requirement, soc, &coming_day);
        match &brief {
            Some(brief) => {
                problems.extend(grid_charge_problems(plan.grid_charge.as_ref(), brief, soc, plan.on_battery, plan.reserve_soc, attempt > 1));
                plan.grid_charge.get_or_insert(agent::GridChargeAnswer { on: false, target_soc: 0.0 });
            }
            None => plan.grid_charge = None,
        }
        let reserve = plan.reserve_soc.max(requirement.min_reserve).max(cut_reserve);
        if let Some(cut) = cut.as_ref().filter(|cut| plan.on_battery && soc > plan.reserve_soc && plan.reserve_soc < cut.reserve_soc) {
            if problems.is_empty() {
                raised = Some((attempt, ClampedPlan { reserve_soc: reserve, ..plan.clone() }));
            }
            problems.push(format!(
                "reserve_soc {}% is too low: the grid is usually off {}–{}, so with \"sbg\" the reserve must be at least {}% to leave about {}% when it returns.",
                plan.reserve_soc, cut.from, cut.until, cut.reserve_soc, cut.return_soc
            ));
        }
        if problems.is_empty() {
            chosen = Some((attempt, ClampedPlan { reserve_soc: reserve, ..plan }));
            break;
        }
        tracing::warn!("night AI answer {attempt} was rejected: {}", problems.join(" | "));
        rejected = problems.clone();
        input.problems = problems;
    }
    let (attempts, plan, fallback) = match chosen.or(raised) {
        Some((attempts, plan)) => (attempts, plan, false),
        None => {
            let mut plan = night_fallback_plan(outlook.as_ref(), requirement, &coming_day);
            plan.reserve_soc = plan.reserve_soc.max(cut_reserve);
            (NIGHT_AI_ATTEMPTS, plan, true)
        }
    };
    log_night_decision(engine, ctx, &input, &plan, attempts, fallback, &rejected, outlook.as_ref(), requirement, soc);
    Ok(plan)
}

#[allow(clippy::too_many_arguments)]
fn log_night_decision(
    engine: &Engine<'_>,
    ctx: &Context,
    input: &NightInput,
    plan: &ClampedPlan,
    attempts: usize,
    fallback: bool,
    problems: &[String],
    outlook: Option<&RefillOutlook>,
    requirement: NightRequirement,
    soc: f64,
) {
    let now = ctx.clock.now;
    let line = serde_json::json!({
        "at": now,
        "soc": soc.round(),
        "mode": if plan.on_battery { "sbg" } else { "solar" },
        "reserve_soc": plan.reserve_soc,
        "model": plan.model,
        "ai_attempts": attempts,
        "fallback": fallback,
        "problems": problems,
        "radiation_kwh_m2": outlook.map(|o| round1(o.radiation_kwh_m2)),
        "rain_prob_pct": outlook.and_then(|o| o.rain_prob_pct),
        "expected_pv_kwh": outlook.map(|o| round1(o.expected_pv_kwh)),
        "refill_soc_points": outlook.map(|o| o.refill_pts.round()),
        "dark_day": outlook.map(RefillOutlook::dark_day),
        "longest_outage_h": input.longest_outage.as_ref().map(|outage| outage.before_sun_hours),
        "min_reserve_required": requirement.min_reserve,
        "outage_return_reserve": input.outage_return.as_ref().map(|cut| cut.reserve_soc),
        "stay_solar": requirement.stay_solar,
        "grid_charge_on": plan.grid_charge.as_ref().map(|answer| answer.on),
        "grid_charge_target_soc": plan.grid_charge.as_ref().map(|answer| answer.target_soc),
        "grid_required_soc": input.grid_charge.as_ref().map(|brief| brief.required_soc),
        "grid_outage_reserve_soc": input.grid_charge.as_ref().and_then(|brief| brief.outage_reserve_soc),
        "grid_shortfall_pct": input.grid_charge.as_ref().map(|brief| brief.shortfall_pct),
        "grid_rate_pct_per_hour": input.grid_charge.as_ref().map(|brief| brief.rate_pct_per_hour),
        "grid_allowed": input.grid_charge.as_ref().map(|brief| brief.allowed),
        "grid_blocked_reason": input.grid_charge.as_ref().and_then(|brief| brief.blocked_reason.clone()),
    });
    if let Err(error) = engine.state.history.append_night_log(now, &line) {
        tracing::warn!("could not write the night log: {error}");
    }
}

fn clamp_recheck(minutes: f64) -> u32 {
    let minutes = if minutes.is_finite() { minutes } else { MIN_RECHECK_MINUTES };
    minutes.clamp(MIN_RECHECK_MINUTES, MAX_RECHECK_MINUTES).round() as u32
}

/// Smart load only cuts anything while the battery powers the house: on
/// battery (SBG) or during an outage.
fn battery_carries_house(night: &NightMemory, reading: &EngineReading) -> bool {
    night.effective_mode == Some(SBG_MODE) || reading.grid_on() == Some(false)
}

/// Battery amps going out right now. While dry run pretends to be on battery
/// the real pack isn't draining, so the load is used instead.
fn battery_drain_a(night: &NightMemory, reading: &EngineReading, dry_run: bool) -> Option<f64> {
    let estimate = || estimate_discharge_a(reading.load_w, reading.pv_w, reading.batt_v);
    if dry_run && night.effective_mode == Some(SBG_MODE) {
        return estimate();
    }
    reading
        .battery_a
        .map(|amps| (-amps).max(0.0))
        .or_else(|| battery_carries_house(night, reading).then(estimate).flatten())
}

fn record_drain(night: &mut NightMemory, reading: &EngineReading, config: &AutomationConfig, now: NaiveDateTime) {
    let Some(amps) = battery_drain_a(night, reading, config.dry_run) else {
        return;
    };
    push_drain(&mut night.drain_samples, amps, config, now);
}

fn push_drain(samples: &mut VecDeque<(NaiveDateTime, f64)>, amps: f64, config: &AutomationConfig, now: NaiveDateTime) {
    if samples
        .back()
        .is_some_and(|(at, _)| now - *at > chrono::Duration::minutes(SMART_LOAD_MAX_GAP_MINUTES))
    {
        samples.clear();
    }
    samples.push_back((now, amps));
    let start = now - chrono::Duration::minutes(config.smart_load_drain_minutes as i64);
    while samples.len() >= 2 && samples[1].0 <= start {
        samples.pop_front();
    }
}

/// The average drain over the trigger window, when it stayed at or above the
/// trigger for most of it.
fn sustained_drain(samples: &VecDeque<(NaiveDateTime, f64)>, now: NaiveDateTime, config: &AutomationConfig) -> Option<f64> {
    if config.smart_load_drain_amps <= 0.0 {
        return None;
    }
    let start = now - chrono::Duration::minutes(config.smart_load_drain_minutes as i64);
    if samples.front().is_none_or(|(at, _)| *at > start) {
        return None;
    }
    let (mut total, mut high, mut amp_seconds) = (0.0, 0.0, 0.0);
    for (index, (at, amps)) in samples.iter().enumerate() {
        let end = samples.get(index + 1).map_or(now, |(next, _)| *next);
        let seconds = (end - (*at).max(start)).num_seconds().max(0) as f64;
        total += seconds;
        amp_seconds += amps * seconds;
        if *amps >= config.smart_load_drain_amps {
            high += seconds;
        }
    }
    (total > 0.0 && high >= total * SMART_LOAD_HIGH_SHARE).then(|| amp_seconds / total)
}

/// Whether the battery can reach sunrise above tonight's reserve even with
/// everything running (smart load disabled, heavy loads on). True only close
/// to morning; then there's no reason to keep cutting heavy loads.
fn battery_covers_everything_until_sunrise(
    ctx: &Context,
    reading: &EngineReading,
    night: &NightMemory,
    config: &AutomationConfig,
) -> bool {
    let Some(soc) = night_soc(night, reading, config.dry_run) else {
        return false;
    };
    let hours = (ctx.clock.next_sunrise() - ctx.clock.now).num_minutes() as f64 / 60.0;
    if hours <= 0.0 {
        return true;
    }
    let heavy_w = ctx
        .profile
        .hourly
        .iter()
        .map(|hour| hour.load_w)
        .fold(HEAVY_LOAD_FALLBACK_W, f64::max)
        .max(reading.load_w.unwrap_or(0.0));
    let Some(per_hour) = soc_per_hour_at(heavy_w, reading.rated_capacity_ah, pack_volts(reading)) else {
        return false;
    };
    let reserve = night.last_reserve_soc.unwrap_or(config.min_soc_percent).max(config.min_soc_percent);
    soc - hours * per_hour >= reserve
}

/// Smart load ON (enabled) cuts heavy loads and non-UPS circuits to protect
/// the battery; OFF (disabled) lets everything run. Each target is applied
/// once when it changes, so a manual change in between is left alone. At night
/// it goes on only when the battery drain stays high (AC on the battery), and
/// then stays on until the morning release.
async fn apply_smart_load(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading, ctx: &Context) -> Option<Duration> {
    let now = ctx.clock.now;
    let config = engine.config;
    let held = engine.state.timed.smart_load_hold();
    if held == Some(true) || (held == Some(false) && reading.grid_on() != Some(false)) {
        return None;
    }
    let (enable, reason) = match memory.window? {
        Window::Day => {
            let day = &mut memory.day;
            if reading.grid_on() != Some(false) {
                day.outage_drain.clear();
                day.outage_warned_at = None;
                let reason = if day.smart_load_applied == Some(true) {
                    "disable smart load — the grid is back, so everything can run"
                } else {
                    "disable smart load for the day — plenty of sun, so everything can run"
                };
                (false, reason.to_string())
            } else if day.smart_load_applied == Some(true) || reading.smart_load == Some(true) {
                return None;
            } else if memory.loads.geyser_run_on_battery(now) {
                day.outage_drain.clear();
                day.outage_warned_at = None;
                return Some(SMART_LOAD_POLL);
            } else {
                let amps = reading
                    .battery_a
                    .map(|amps| (-amps).max(0.0))
                    .or_else(|| estimate_discharge_a(reading.load_w, reading.pv_w, reading.batt_v));
                if let Some(amps) = amps {
                    push_drain(&mut day.outage_drain, amps, config, now);
                }
                let Some(average) = sustained_drain(&day.outage_drain, now, config) else {
                    return Some(SMART_LOAD_POLL);
                };
                let minutes = config.smart_load_drain_minutes;
                match day.outage_warned_at {
                    None => {
                        day.outage_warned_at = Some(now);
                        let message = format!(
                            "The grid is off and the battery is carrying about {average:.0} A. Switch off the geyser, the scooter charger and other heavy things — if it stays this high for {minutes} more minutes, Smart load goes on and cuts them."
                        );
                        engine.state.notify_event(message.clone()).await;
                        engine.notifier.send(Importance::Action, "Grid off", &message);
                        return Some(SMART_LOAD_POLL);
                    }
                    Some(at) if now - at < chrono::Duration::minutes(minutes as i64) => return Some(SMART_LOAD_POLL),
                    Some(_) => (
                        true,
                        format!(
                            "enable smart load — the grid is off and the battery still drains about {average:.0} A after the warning, so heavy and non-UPS loads are cut to protect it"
                        ),
                    ),
                }
            }
        }
        Window::Night => {
            let night = &mut memory.night;
            if night.boost.is_some() || night_soc(night, reading, config.dry_run).is_none() {
                return None;
            }
            if !night.smart_load_released && battery_covers_everything_until_sunrise(ctx, reading, night, config) {
                night.smart_load_released = true;
            }
            if night.smart_load_released {
                (false, "disable smart load — the battery easily lasts until sunrise with everything running".to_string())
            } else if night.smart_load_applied == Some(true) || reading.smart_load == Some(true) {
                return None;
            } else if memory.loads.geyser_run_on_battery(now) {
                night.drain_samples.clear();
                return Some(SMART_LOAD_POLL);
            } else {
                record_drain(night, reading, config, now);
                let Some(average) = sustained_drain(&night.drain_samples, now, config) else {
                    return battery_carries_house(night, reading).then_some(SMART_LOAD_POLL);
                };
                (
                    true,
                    format!(
                        "enable smart load — the battery has been draining about {average:.0} A for {} minutes, so heavy and non-UPS loads are cut to protect it",
                        config.smart_load_drain_minutes
                    ),
                )
            }
        }
    };
    let applied = match memory.window {
        Some(Window::Day) => &mut memory.day.smart_load_applied,
        _ => &mut memory.night.smart_load_applied,
    };
    if *applied == Some(enable) {
        return None;
    }
    if reading.smart_load == Some(enable) {
        *applied = Some(enable);
        return None;
    }
    if !config.dry_run {
        if let Err(error) = engine.client.write_smart_load(None, enable).await {
            tracing::warn!("automation could not set smart load: {error}");
            return Some(FAST_TICK);
        }
        engine.state.timed.wrote(Setting::SmartLoad, u32::from(enable));
    }
    *applied = Some(enable);
    if enable && held == Some(false) {
        engine.state.timed.family_chose(Setting::SmartLoad, 1, now);
    }
    let window = memory.window.unwrap_or(Window::Night);
    engine.record(now, window, if enable { "smart_load_on" } else { "smart_load_off" }, None, None, None, true, &capitalize(&reason));
    engine.notify_action(&reason).await;
    None
}

fn update_sim_soc(night: &mut NightMemory, reading: &EngineReading, dry_run: bool, now: NaiveDateTime) {
    if dry_run && night.effective_mode == Some(SBG_MODE) {
        if let (Some(soc), Some(last)) = (night.sim_soc, night.sim_updated_at) {
            let hours = (now - last).num_seconds().max(0) as f64 / 3600.0;
            let amps = estimate_discharge_a(reading.load_w, reading.pv_w, reading.batt_v).unwrap_or(reading.discharge_a);
            let per_ah = if reading.rated_capacity_ah > 0.0 { 100.0 / reading.rated_capacity_ah } else { 0.0 };
            night.sim_soc = Some((soc - amps * hours * per_ah).max(0.0));
        }
        night.sim_updated_at = Some(now);
    }
}

/// The BMS link drops for hours on some nights; carry its last SOC forward on
/// the draw the house load implies, so the reserve and floor still hold.
fn update_est_soc(night: &mut NightMemory, reading: &EngineReading, ctx: &Context, now: NaiveDateTime) {
    if reading.soc.is_some() {
        night.est_soc = reading.soc;
        night.est_updated_at = Some(now);
        return;
    }
    let (Some(soc), Some(last)) = (night.est_soc, night.est_updated_at) else {
        return;
    };
    let on_battery = reading.mode.or(night.effective_mode) == Some(SBG_MODE) || reading.grid_on() == Some(false);
    let amps = if on_battery {
        match estimate_discharge_a(reading.load_w, reading.pv_w, reading.batt_v) {
            Some(amps) => amps * ctx.draw_ratio,
            None => return,
        }
    } else {
        ctx.standby_drain_a
    };
    let hours = (now - last).num_seconds().max(0) as f64 / 3600.0;
    night.est_soc = Some((soc - amps * hours * soc_per_ah(reading.rated_capacity_ah)).max(0.0));
    night.est_updated_at = Some(now);
}

/// While dry run pretends to be on battery, the real pack isn't draining, so
/// decisions use the simulated SOC instead.
fn night_soc(night: &NightMemory, reading: &EngineReading, dry_run: bool) -> Option<f64> {
    if dry_run && night.effective_mode == Some(SBG_MODE) {
        night.sim_soc.or(reading.soc)
    } else {
        reading.soc.or(night.est_soc)
    }
}

fn night_discharge_a(reading: &EngineReading, dry_run: bool) -> f64 {
    if dry_run || reading.battery_a.is_none() {
        estimate_discharge_a(reading.load_w, reading.pv_w, reading.batt_v).unwrap_or(reading.discharge_a)
    } else {
        reading.discharge_a
    }
}

fn pack_volts(reading: &EngineReading) -> f64 {
    reading.batt_v.filter(|v| *v > 0.0).unwrap_or(reading.nominal_v)
}

fn current_load_w(reading: &EngineReading, discharge_a: f64) -> f64 {
    reading.load_w.unwrap_or(discharge_a * pack_volts(reading) * INVERTER_EFFICIENCY)
}

fn night_trajectory(
    ctx: &Context,
    reading: &EngineReading,
    config: &AutomationConfig,
    start: NaiveDateTime,
    start_soc: f64,
    current_load: Option<f64>,
) -> (Vec<SocPoint>, &'static str) {
    let end = ctx.clock.next_sunrise() + chrono::Duration::minutes((config.sunrise_buffer_hours * 60.0) as i64);
    let fallback = current_load.or(reading.load_w).unwrap_or(0.0);
    let has_history = ctx.profile.nights_with_data > 0;
    let start_hour = start.hour();
    let load_for = |hour: u32| {
        if hour == start_hour {
            if let Some(load) = current_load {
                return load;
            }
        }
        if has_history {
            ctx.profile.load_at(hour).unwrap_or(fallback)
        } else {
            fallback
        }
    };
    let points = soc_trajectory(start, end, start_soc, reading.rated_capacity_ah, pack_volts(reading), load_for);
    (points, if has_history { "history" } else { "current_load" })
}

fn sleeping_load_w(profile: &NightProfile) -> Option<f64> {
    [0, 1, 2, 3, 4, 5].iter().filter_map(|hour| profile.load_at(*hour)).reduce(f64::min)
}

fn relative_day(date: NaiveDate, today: NaiveDate) -> String {
    if date == today {
        "today".into()
    } else if today.succ_opt() == Some(date) {
        "tomorrow".into()
    } else {
        date.format("%A").to_string()
    }
}

fn weather_brief(summary: &WeatherSummary, today: NaiveDate) -> WeatherBrief {
    WeatherBrief {
        next_day: summary.next_day.as_ref().map(|day| NextDayRow {
            date: day.date.format("%a %d %b").to_string(),
            relative: relative_day(day.date, today),
            radiation_kwh_m2: day.radiation_kwh_m2,
            sunshine_h: day.sunshine_h,
            cloud_pct: day.cloud_pct,
            rain_prob_pct: day.rain_prob_pct,
        }),
        recent_avg_radiation_kwh_m2: summary.recent_avg_radiation_kwh_m2,
        recent_days: recent_day_rows(summary),
        refill: refill_summary(summary),
        tonight_min_temp_c: summary.tonight_min_temp_c,
        recent_nights_min_temp_c: summary.recent_nights_min_temp_c,
        expected_pv_kwh_next_day: summary.expected_pv_kwh_next_day,
        forecast_confidence: summary.forecast_check.as_ref().filter(|check| check.reason.is_some()).map(|check| check.confidence.clone()),
        forecast_note: summary.forecast_check.as_ref().and_then(|check| check.reason.clone()),
    }
}

fn recent_day_row(day: &weather::RecentDay) -> RecentDayRow {
    RecentDayRow {
        date: day.date.format("%a %d %b").to_string(),
        radiation_kwh_m2: day.radiation_kwh_m2.map(round1),
        cloud_pct: day.cloud_pct.map(f64::round),
        rain_prob_pct: day.rain_prob_pct.map(f64::round),
        morning_low_soc: day.morning_low_soc.map(f64::round),
        max_soc: day.max_soc.map(f64::round),
        full_at: day.full_at.clone(),
    }
}

fn recent_day_rows(summary: &WeatherSummary) -> Vec<RecentDayRow> {
    summary.recent_days.iter().map(recent_day_row).collect()
}

fn refill_summary(summary: &WeatherSummary) -> Option<RefillSummary> {
    let recorded: Vec<&weather::RecentDay> = summary.recent_days.iter().filter(|day| day.max_soc.is_some()).collect();
    if recorded.is_empty() {
        return None;
    }
    let full: Vec<&weather::RecentDay> = recorded.iter().copied().filter(|day| day.full_at.is_some()).collect();
    let lowest_by = |key: fn(&weather::RecentDay) -> Option<f64>| {
        full.iter().copied().filter_map(|day| key(day).map(|value| (day, value))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(day, _)| day)
    };
    Some(RefillSummary {
        days: recorded.len(),
        full_days: full.len(),
        latest_full_at: full.iter().filter_map(|day| day.full_at.clone()).max(),
        lowest_start_filled: full.iter().filter_map(|day| day.morning_low_soc).reduce(f64::min).map(f64::round),
        darkest_full: lowest_by(|day| day.radiation_kwh_m2).map(recent_day_row),
        wettest_full: lowest_by(|day| day.rain_prob_pct.map(|pct| -pct)).filter(|day| day.rain_prob_pct.is_some_and(|pct| pct > 0.0)).map(recent_day_row),
    })
}

/// Hours of an outage between midnight and the sun taking over: by then the
/// battery is usually down at its reserve, so only the reserve carries them.
fn before_sun_hours(start: NaiveDateTime, minutes: f64, take_over: chrono::NaiveTime) -> f64 {
    let end = start + chrono::Duration::seconds((minutes * 60.0).round() as i64);
    [Some(start.date()), start.date().succ_opt()]
        .into_iter()
        .flatten()
        .filter_map(|day| {
            let from = day.and_hms_opt(0, 0, 0)?;
            let until = day.and_time(take_over);
            let overlap = end.min(until) - start.max(from);
            (overlap > chrono::Duration::zero()).then(|| overlap.num_minutes() as f64 / 60.0)
        })
        .sum()
}

/// The outage that ate the most of the hours between midnight and the sun
/// taking over, which is what the night reserve has to be able to carry.
fn longest_outage_before_sun(outages: &[Outage], take_over: chrono::NaiveTime) -> Option<&Outage> {
    outages
        .iter()
        .map(|outage| (before_sun_hours(outage.start, outage.minutes, take_over), outage))
        .filter(|(hours, _)| *hours > 0.0)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, outage)| outage)
}

/// The usual outages, with what the night reserve would be for the ones that reach into the small hours.
fn usual_outage_status(ctx: &Context, reading: &EngineReading, config: &AutomationConfig) -> Vec<UsualOutageStatus> {
    let rated = if reading.rated_capacity_ah > 0.0 { reading.rated_capacity_ah } else { config.capacity_ah };
    let per_hour = sleeping_load_w(&ctx.profile)
        .filter(|_| config.battery_source.reads_battery())
        .and_then(|load| soc_per_hour_at(load, rated, pack_volts(reading)));
    let take_over = (ctx.clock.sunrise_today + ctx.clock.morning_buffer).time();
    let today = ctx.clock.now.date();
    history::usual_outages(&ctx.samples, today)
        .into_iter()
        .map(|usual| {
            let start = today.and_time(usual.from);
            let next = if start > ctx.clock.now { start } else { start + chrono::Duration::days(1) };
            let hours = before_sun_hours(next, usual.minutes as f64, take_over);
            let keep = per_hour.filter(|_| hours > 0.0).map(|per_hour| reserve_to_cover(standby_reserve_from(ctx, reading, config, next), hours, per_hour));
            UsualOutageStatus {
                from: hhmm(start),
                until: hhmm(start + chrono::Duration::minutes(usual.minutes)),
                days: usual.days,
                of_days: usual.of_days,
                keep_soc: keep,
            }
        })
        .collect()
}

fn reserve_to_cover(min_reserve: f64, hours: f64, soc_per_hour: f64) -> f64 {
    (min_reserve + hours * soc_per_hour).ceil().min(MAX_RESERVE_SOC)
}

fn outage_return(ctx: &Context, reading: &EngineReading, config: &AutomationConfig, soc: f64) -> Option<OutageReturnRow> {
    let usual = history::usual_night_outage(&ctx.samples, ctx.clock.night(), OUTAGE_WINDOW_DAYS)?;
    let morning = ctx.clock.night().succ_opt()?;
    let (start, end) = (morning.and_time(usual.from), morning.and_time(usual.until));
    let now = ctx.clock.now;
    if now >= end {
        return None;
    }
    let rated = if reading.rated_capacity_ah > 0.0 { reading.rated_capacity_ah } else { config.capacity_ah };
    let mut draws: Vec<f64> = ctx.outcomes.iter().filter_map(|night| night.sleep_draw_a).collect();
    draws.sort_by(f64::total_cmp);
    let drain = match draws.get(draws.len() / 2) {
        Some(amps) => amps * soc_per_ah(rated),
        None => {
            let load = sleeping_load_w(&ctx.profile).or(reading.load_w)?;
            soc_per_hour_at(load, rated, pack_volts(reading))? * ctx.draw_ratio
        }
    };
    if drain <= 0.0 {
        return None;
    }
    let hours = |minutes: i64| minutes.max(0) as f64 / 60.0;
    let inside = hours((end - start.max(now)).num_minutes());
    let off = usual.off_hours.min(inside);
    let target = OUTAGE_RETURN_SOC.max(config.min_soc_percent) + drain * off;
    let reached_h = (soc - target).max(0.0) / drain;
    let standby_h = (hours((start - now).num_minutes()) - reached_h).max(0.0) + (inside - off);
    let reserve = (target + ctx.standby_drain_a * soc_per_ah(rated) * standby_h).ceil();
    Some(OutageReturnRow {
        from: hhmm(start),
        until: hhmm(end),
        nights: usual.nights,
        known_nights: usual.known,
        drain_pct_per_hour: round1(drain),
        return_soc: OUTAGE_RETURN_SOC,
        reserve_soc: reserve.min(OUTAGE_RETURN_MAX_SOC),
    })
}

fn build_night_input(
    ctx: &Context,
    reading: &EngineReading,
    memory: &EngineMemory,
    config: &AutomationConfig,
    soc: f64,
    discharge_a: f64,
    measured: bool,
) -> NightInput {
    let night = &memory.night;
    let now = ctx.clock.now;
    let on_battery = night.effective_mode == Some(SBG_MODE);
    let load_now = current_load_w(reading, discharge_a);
    let (trajectory, basis) = night_trajectory(ctx, reading, config, now, soc, Some(load_now));
    let end = trajectory.last().map(|point| point.at).unwrap_or(now);
    let volts = pack_volts(reading);
    let remaining_hours: Vec<HourLoadRow> = ctx
        .profile
        .hourly
        .iter()
        .filter(|hour| {
            let at = now.date().and_hms_opt(hour.hour, 0, 0).unwrap_or(now);
            let at = if at <= now - chrono::Duration::hours(1) { at + chrono::Duration::days(1) } else { at };
            at <= end
        })
        .map(|hour| HourLoadRow {
            hour: format!("{:02}:00", hour.hour),
            load_w: hour.load_w.round(),
            draw_a: ((hour.load_w / (volts * INVERTER_EFFICIENCY)) * 10.0).round() / 10.0,
        })
        .collect();

    let min_reserve = standby_reserve(ctx, reading, config);
    let soc_per_backup_hour = soc_per_hour_at(sleeping_load_w(&ctx.profile).unwrap_or(load_now), reading.rated_capacity_ah, volts);
    let take_over = (ctx.clock.sunrise_today + ctx.clock.morning_buffer).time();
    let outage_row = |outage: &Outage| {
        let hours = before_sun_hours(outage.start, outage.minutes, take_over);
        OutageRow {
            when: outage.start.format("%a %d %b, %H:%M").to_string(),
            minutes: outage.minutes.round(),
            before_sun_hours: round1(hours),
            reserve_to_cover: (hours > 0.0)
                .then_some(soc_per_backup_hour)
                .flatten()
                .map(|pct| reserve_to_cover(min_reserve, hours, pct)),
        }
    };
    let outlook = refill_outlook(ctx, reading, config);
    let requirement = night_requirement(outlook.as_ref(), min_reserve, soc);

    let sunrise = ctx.clock.next_sunrise().time();
    let sunset = ctx.clock.sunset_today.time();

    NightInput {
        now: with_part_of_day(now.format("%a %d %b %Y, %H:%M").to_string(), now.time(), sunrise, sunset),
        part_of_day: part_of_day(now.time(), sunrise, sunset).into(),
        outage_return: outage_return(ctx, reading, config, soc),
        coming_day: relative_day(ctx.clock.next_solar_day(), now.date()),
        month: now.format("%B").to_string(),
        latitude: (ctx.latitude * 10.0).round() / 10.0,
        on_battery,
        on_battery_since: night.on_battery_since.map(hhmm),
        previous_plan: night.plan.as_ref().map(|plan| PreviousPlan {
            reserve_soc: plan.reserve_soc,
            reason: plan.reason.clone(),
        }),
        soc: soc.round(),
        rated_capacity_ah: reading.rated_capacity_ah,
        battery_v: reading.batt_v,
        floor_soc: config.min_soc_percent,
        min_reserve_soc: min_reserve,
        standby_drain_a: round1(ctx.standby_drain_a),
        load_w: reading.load_w.map(f64::round),
        pv_w: reading.pv_w.map(f64::round),
        discharge_a: (discharge_a * 10.0).round() / 10.0,
        discharge_measured: measured,
        sunrise: hhmm(ctx.clock.next_sunrise()),
        hours_until_sunrise: (((end - now).num_minutes() as f64) / 60.0 * 10.0).round() / 10.0,
        history_nights: ctx.profile.nights_with_data,
        typical_load_now_w: ctx.profile.load_at(now.hour()).map(f64::round),
        typical_hourly_load: remaining_hours,
        quiet_by: ctx.profile.quiet_by(config.night_start_hour).map(|hour| format!("{hour:02}:00")),
        trajectory: trajectory
            .iter()
            .map(|point| SocRow {
                time: hhmm(point.at),
                soc: point.soc.round(),
            })
            .collect(),
        trajectory_basis: basis.into(),
        soc_per_backup_hour: soc_per_backup_hour.map(round1),
        outages: ctx.outages.iter().map(outage_row).collect(),
        outage_window_days: OUTAGE_WINDOW_DAYS,
        longest_outage: longest_outage_before_sun(&ctx.long_outages, take_over).map(outage_row),
        refill_check: outlook.as_ref().map(|outlook| RefillCheck {
            radiation_kwh_m2: round1(outlook.radiation_kwh_m2),
            rain_prob_pct: outlook.rain_prob_pct.map(f64::round),
            expected_pv_kwh: round1(outlook.expected_pv_kwh),
            refill_soc_points: outlook.refill_pts.round(),
            dark_day: outlook.dark_day(),
            required_reserve_soc: requirement.min_reserve,
            stay_solar: requirement.stay_solar,
        }),
        problems: Vec::new(),
        weather: ctx.weather.as_ref().map(|summary| weather_brief(summary, now.date())),
        smart_load: SmartLoadBrief {
            currently_on: reading.smart_load,
            trigger_amps: config.smart_load_drain_amps,
            trigger_minutes: config.smart_load_drain_minutes,
        },
        usual_night_start: hhmm(ctx.clock.night_start()),
        before_usual_start: now < ctx.clock.night_start(),
        sunrise_soc_if_waiting: (!on_battery).then(|| sunrise_soc_if_waiting(ctx, reading, config, soc)).flatten().map(f64::round),
        recent_nights: recent_night_rows(ctx),
        grid_charge: grid_night_brief(ctx, reading, config, &memory.grid, night.effective_mode),
    }
}

/// Before the usual night start: the SOC left at sunrise if the battery waits
/// for the usual start and then runs the rest of the night.
fn sunrise_soc_if_waiting(ctx: &Context, reading: &EngineReading, config: &AutomationConfig, soc: f64) -> Option<f64> {
    let usual_start = ctx.clock.night_start();
    if ctx.clock.now >= usual_start {
        return None;
    }
    night_trajectory(ctx, reading, config, usual_start, soc, None).0.last().map(|point| point.soc)
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn recent_night_rows(ctx: &Context) -> Vec<NightOutcomeRow> {
    ctx.outcomes
        .iter()
        .map(|outcome| {
            let next_day = outcome.night.succ_opt();
            let solar = ctx.solar_days.iter().find(|day| Some(day.date) == next_day);
            NightOutcomeRow {
                night: outcome.night.format("%a %d %b").to_string(),
                battery_from: outcome.battery_from.map(hhmm),
                soc_at_battery_start: outcome.soc_at_battery_start.map(f64::round),
                battery_until: outcome.battery_until.map(hhmm),
                lowest_soc: outcome.lowest_soc.map(f64::round),
                morning_soc: outcome.morning_soc.map(f64::round),
                evening_draw_a: outcome.evening_draw_a.map(round1),
                sleep_draw_a: outcome.sleep_draw_a.map(round1),
                next_day_full_at: solar.and_then(|day| day.full_at).map(|time| time.format("%H:%M").to_string()),
                next_day_max_soc: solar.and_then(|day| day.max_soc).map(f64::round),
            }
        })
        .collect()
}

async fn night_tick(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading, ctx: &Context) -> Duration {
    let config = engine.config;
    let now = ctx.clock.now;
    if memory.night.effective_mode.is_none() {
        memory.night.effective_mode = reading.mode;
    }
    update_sim_soc(&mut memory.night, reading, config.dry_run, now);
    update_est_soc(&mut memory.night, reading, ctx, now);
    let soc = night_soc(&memory.night, reading, config.dry_run);
    if reading.soc.is_none() && !memory.night.est_notified {
        if let Some(estimate) = memory.night.est_soc {
            memory.night.est_notified = true;
            let lost = if config.battery_source == BatterySource::Inverter {
                "The inverter's battery reading is missing"
            } else {
                "Battery monitor disconnected"
            };
            engine
                .notify_alert(&format!("{lost} — estimating the charge from the house load (about {})", fmt_pct(estimate)))
                .await;
        }
    }

    adopt_late_write(engine, &mut memory.night.last_written_mode, &mut memory.night.effective_mode, reading);
    let probe_quiet = memory.mode_probe_at.is_none_or(|at| at.elapsed() >= MODE_PROBE_QUIET);
    let unsettled = engine.state.pending_mode().is_some() || memory.probe_restore.is_some();
    let took_over = probe_quiet && !unsettled && guardrails::user_took_over(reading.mode, memory.night.last_written_mode, config.dry_run);
    if guardrails::below_floor(soc, config.min_soc_percent) || took_over {
        if let Some(boost) = memory.night.boost.take() {
            if boost.smart_load_was_on {
                write_smart_load(engine, true).await;
            }
            set_boost_status(engine, &memory.night).await;
        }
    }

    if guardrails::below_floor(soc, config.min_soc_percent) {
        if memory.night.phase != NightPhase::Paused {
            if memory.night.effective_mode == Some(SBG_MODE) {
                revert_to_solar(engine, &mut memory.night, "switch to Solar — battery reached the floor").await;
            }
            let waiting = engine.state.pending_mode().is_some_and(|pending| pending.mode == SOLAR_MODE);
            if waiting || memory.night.effective_mode == Some(SBG_MODE) {
                engine.set_reason("The battery is below the floor — switching to Solar, waiting for the inverter to take it.").await;
                engine.set_phase(Phase::NightOnBattery).await;
                return FAST_TICK;
            }
            memory.night.phase = NightPhase::Paused;
            engine.notify_alert("Battery below floor — automation paused for the rest of the night").await;
        }
        engine.set_phase(Phase::Paused).await;
        return FAST_TICK;
    }

    if took_over {
        let hold = now + chrono::Duration::minutes(NIGHT_USER_HOLD_MINUTES);
        let night = &mut memory.night;
        night.phase = NightPhase::UserHold;
        night.user_hold_until = Some(hold);
        night.last_written_mode = reading.mode;
        night.effective_mode = reading.mode;
        night.next_check_at = Some(hold);
        engine
            .notify_info(&format!(
                "You switched the output to {} — the app keeps it and checks again at {}",
                mode_label(reading.mode).unwrap_or_default(),
                clock_time(hold)
            ))
            .await;
        engine.set_phase(Phase::UserHold).await;
        return until(now, Some(hold), normal_interval(config));
    }
    if let Some(hold) = memory.night.user_hold_until {
        if now < hold {
            engine.set_phase(Phase::UserHold).await;
            return until(now, Some(hold), normal_interval(config));
        }
        let night = &mut memory.night;
        night.user_hold_until = None;
        night.next_check_at = None;
        night.plan = None;
        night.on_battery_since = None;
        night.verify_started_at = None;
        night.verify_samples.clear();
        night.phase = NightPhase::Deciding;
    }
    if !config.dry_run && !unsettled {
        memory.night.effective_mode = reading.mode.or(memory.night.effective_mode);
    }

    if let Some(wait) = evening_geyser_hold(engine, memory, reading, ctx).await {
        return wait;
    }

    if let Some(wait) = oven_boost(engine, memory, reading, ctx, soc).await {
        return wait;
    }

    let switching = engine.state.pending_mode().is_some();
    let sleep_for = match memory.night.phase {
        NightPhase::Verifying if switching => {
            memory.night.verify_started_at = Some(now);
            engine.set_phase(Phase::NightVerifying).await;
            FAST_TICK
        }
        NightPhase::OnBattery if switching => {
            engine.set_phase(Phase::NightOnBattery).await;
            FAST_TICK
        }
        NightPhase::Deciding => {
            let measured = soc.filter(|_| reading.soc.is_some());
            night_deciding(engine, memory, reading, ctx, measured).await
        }
        NightPhase::Verifying => night_verifying(engine, memory, reading, ctx, soc).await,
        NightPhase::OnBattery => night_on_battery(engine, memory, reading, ctx, soc).await,
        NightPhase::ReserveKept => {
            engine.set_phase(Phase::NightReserve).await;
            normal_interval(config)
        }
        NightPhase::UserHold => {
            engine.set_phase(Phase::UserHold).await;
            normal_interval(config)
        }
        NightPhase::Paused => {
            engine.set_phase(Phase::Paused).await;
            normal_interval(config)
        }
    };
    if boost_watch(engine.config, &memory.night, &ctx.clock) {
        sleep_for.min(BOOST_POLL)
    } else {
        sleep_for
    }
}

/// The boost only applies from the usual night start, while the night plan
/// has the inverter in Solar mode.
fn boost_watch(config: &AutomationConfig, night: &NightMemory, clock: &Clock) -> bool {
    clock.now >= clock.night_start()
        && config.oven_boost_amps > 0.0
        && night.phase == NightPhase::Deciding
        && !night.geyser_hold
        && night.effective_mode == Some(SOLAR_MODE)
        && night.boosts < MAX_BOOSTS_PER_NIGHT
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HoldAction {
    Idle,
    Keep,
    WriteSolar,
    Release,
}

fn hold_action(holding: bool, wants: bool, grid_on: Option<bool>, mode: Option<u32>, last_write: Option<Duration>) -> HoldAction {
    if !wants {
        return if holding { HoldAction::Release } else { HoldAction::Idle };
    }
    if grid_on == Some(false) || mode == Some(SOLAR_MODE) {
        return HoldAction::Keep;
    }
    match last_write {
        Some(ago) if ago < GEYSER_HOLD_WRITE_GAP => HoldAction::Keep,
        _ => HoldAction::WriteSolar,
    }
}

async fn evening_geyser_hold(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading, ctx: &Context) -> Option<Duration> {
    let now = ctx.clock.now;
    let wants = memory.loads.evening_wants_solar(now);
    let run = if memory.loads.boost_running() { "Cold-night geyser boost" } else { "Evening geyser top-up" };
    let night = &mut memory.night;
    let action = hold_action(night.geyser_hold, wants, reading.grid_on(), night.effective_mode, night.geyser_write_at.map(|at| at.elapsed()));
    match action {
        HoldAction::Idle => None,
        HoldAction::Release => {
            night.geyser_hold = false;
            if night.phase != NightPhase::Paused {
                night.phase = NightPhase::Deciding;
            }
            night.next_check_at = None;
            night.plan = None;
            night.on_battery_since = None;
            night.verify_started_at = None;
            night.verify_samples.clear();
            if std::mem::take(&mut night.held_from_sbg) {
                night.engagements = night.engagements.saturating_sub(1);
            }
            engine.notify_info("The geyser's run on the grid is over: the night plan decides the inverter's mode again").await;
            None
        }
        HoldAction::Keep | HoldAction::WriteSolar => {
            if !night.geyser_hold {
                night.geyser_hold = true;
                night.held_from_sbg = night.effective_mode == Some(SBG_MODE);
            }
            if action == HoldAction::WriteSolar {
                night.geyser_write_at = Some(Instant::now());
                if engine.write_mode(SOLAR_MODE).await {
                    if !engine.config.dry_run {
                        night.last_write_at = Some(Instant::now());
                        night.last_written_mode = Some(SOLAR_MODE);
                        memory.mode_probe_at = Some(Instant::now());
                    }
                    night.effective_mode = Some(SOLAR_MODE);
                    night.on_battery_since = None;
                    engine.notify_info(&format!("{run}: switched to Solar mode so the grid, not the battery, carries the geyser")).await;
                }
            }
            Some(FAST_TICK)
        }
    }
}

async fn set_boost_status(engine: &Engine<'_>, night: &NightMemory) {
    let until = night.boost.as_ref().map(|boost| boost.until);
    let boosts = night.boosts;
    engine
        .state
        .set_status(|status| {
            status.boost_until = until;
            status.boosts_tonight = boosts;
        })
        .await;
}

async fn write_smart_load(engine: &Engine<'_>, on: bool) -> bool {
    if engine.state.timed.smart_load_hold() == Some(!on) {
        return false;
    }
    if engine.config.dry_run {
        return true;
    }
    match engine.client.write_smart_load(None, on).await {
        Ok(_) => true,
        Err(error) => {
            tracing::warn!("oven boost could not set smart load: {error}");
            false
        }
    }
}

/// A big night-time load in Solar mode (an oven) runs from the battery for a few
/// minutes with smart load off, then goes back to Solar. Returns the wait
/// while a boost is running so the regular night logic stays out of the way.
async fn oven_boost(
    engine: &Engine<'_>,
    memory: &mut EngineMemory,
    reading: &EngineReading,
    ctx: &Context,
    soc: Option<f64>,
) -> Option<Duration> {
    let config = engine.config;
    let now = ctx.clock.now;
    let night = &mut memory.night;
    let reserve = night.last_reserve_soc.unwrap_or(config.min_soc_percent).max(config.min_soc_percent);

    if let Some(boost) = night.boost.clone() {
        let low = soc.is_some_and(|soc| soc <= reserve);
        if now < boost.until && !low {
            return Some(until(now, Some(boost.until), BOOST_POLL));
        }
        if !engine.write_mode(SOLAR_MODE).await {
            return Some(FAST_TICK);
        }
        if boost.smart_load_was_on {
            write_smart_load(engine, true).await;
        }
        if !config.dry_run {
            night.last_written_mode = Some(SOLAR_MODE);
        }
        night.effective_mode = Some(SOLAR_MODE);
        night.boost = None;
        night.last_boost_end = Some(now);
        let reason = if low { "Oven boost ended early — battery reached tonight's reserve." } else { "Oven boost finished — back on Solar." };
        engine.record(now, Window::Night, "solar", Some(reserve), None, None, true, reason);
        engine.state.notify_event(if config.dry_run { format!("[Dry run] {reason}") } else { reason.to_string() }).await;
        set_boost_status(engine, night).await;
        return Some(BOOST_POLL);
    }

    if !boost_watch(config, night, &ctx.clock) {
        return None;
    }
    let no_sun = reading.pv_w.is_none_or(|pv| pv < SUN_GONE_PV_W);
    let load_a = estimate_discharge_a(reading.load_w, reading.pv_w, Some(pack_volts(reading))).unwrap_or(0.0);
    let rested = night
        .last_boost_end
        .is_none_or(|end| now - end >= chrono::Duration::minutes(BOOST_GAP_MINUTES));
    let above_reserve = soc.is_some_and(|soc| soc > reserve + BOOST_RESERVE_MARGIN);
    let kept_on = engine.state.timed.smart_load_hold() == Some(true);
    if !(no_sun && rested && above_reserve && !kept_on && reading.grid_on() != Some(false) && load_a >= config.oven_boost_amps) {
        return None;
    }

    if !engine.write_mode(SBG_MODE).await {
        night.boosts += 1;
        return None;
    }
    let smart_load_was_on = reading.smart_load == Some(true);
    if smart_load_was_on {
        write_smart_load(engine, false).await;
    }
    if !config.dry_run {
        night.last_written_mode = Some(SBG_MODE);
    }
    night.effective_mode = Some(SBG_MODE);
    let boost_until = now + chrono::Duration::minutes(BOOST_MINUTES);
    night.boost = Some(Boost { until: boost_until, smart_load_was_on });
    night.boosts += 1;
    let load_kw = reading.load_w.unwrap_or(0.0) / 1000.0;
    let reason = format!(
        "Big load ({load_kw:.1} kW, ~{load_a:.0} A) — running it from the battery for {BOOST_MINUTES} minutes with smart load off, then back to Solar."
    );
    engine.record(now, Window::Night, "boost_sbg", Some(reserve), Some(BOOST_MINUTES as u32), None, true, &reason);
    engine.notify_action(&format!("switch to battery (SBG) for {BOOST_MINUTES} min — oven-size load {load_kw:.1} kW")).await;
    set_boost_status(engine, night).await;
    Some(until(now, Some(boost_until), BOOST_POLL))
}

fn enter_verifying(night: &mut NightMemory, now: NaiveDateTime) {
    night.phase = NightPhase::Verifying;
    night.verify_started_at = Some(now);
    night.verify_samples.clear();
}

async fn revert_to_solar(engine: &Engine<'_>, night: &mut NightMemory, body: &str) -> bool {
    if !engine.write_mode(SOLAR_MODE).await {
        return false;
    }
    if !engine.config.dry_run {
        night.last_write_at = Some(Instant::now());
        night.last_written_mode = Some(SOLAR_MODE);
    }
    night.effective_mode = Some(SOLAR_MODE);
    night.sim_soc = None;
    night.sim_updated_at = None;
    night.on_battery_since = None;
    engine.notify_action(body).await;
    true
}

fn fmt_pct(value: f64) -> String {
    format!("{value:.0}%")
}

async fn night_deciding(
    engine: &Engine<'_>,
    memory: &mut EngineMemory,
    reading: &EngineReading,
    ctx: &Context,
    soc: Option<f64>,
) -> Duration {
    let config = engine.config;
    let now = ctx.clock.now;
    engine.set_phase(Phase::NightDeciding).await;
    let usual_start = ctx.clock.night_start();
    let too_low_to_start_early = now < usual_start && soc.is_some_and(|soc| soc < EARLY_START_MIN_SOC);

    if too_low_to_start_early {
        let soc = soc.unwrap_or_default();
        let reason = format!(
            "Solar mode until {} — at {} the battery is kept for the night rather than the evening.",
            clock_time(usual_start),
            fmt_pct(soc.round())
        );
        if memory.night.effective_mode == Some(SBG_MODE) {
            let body = format!("switch to Solar — {}", reason.to_lowercase());
            if revert_to_solar(engine, &mut memory.night, &body).await {
                engine.record(now, Window::Night, "solar", None, None, None, true, &reason);
            }
        }
        engine.set_reason(&reason).await;
        memory.night.next_check_at = Some(usual_start);
        return until(now, memory.night.next_check_at, normal_interval(config));
    }

    if memory.night.effective_mode == Some(SBG_MODE) {
        memory.night.on_battery_since = Some(now);
        if config.dry_run {
            memory.night.sim_soc = reading.soc;
            memory.night.sim_updated_at = Some(now);
        }
        enter_verifying(&mut memory.night, now);
        engine
            .set_reason("Already on battery at the start of the night — measuring the real draw before planning.")
            .await;
        engine.set_phase(Phase::NightVerifying).await;
        return FAST_TICK;
    }

    if memory.night.next_check_at.is_some_and(|next| now < next) {
        return until(now, memory.night.next_check_at, normal_interval(config));
    }
    let Some(soc) = soc else {
        engine.set_reason("Waiting for a battery SOC reading.").await;
        return normal_interval(config);
    };
    if soc - standby_reserve(ctx, reading, config) < NEAR_FLOOR_MARGIN {
        engine.set_reason("The battery only holds what Solar mode's standby draw needs until sunrise — Solar mode until the sun is up.").await;
        return normal_interval(config);
    }

    if engine.state.mode_waits(SBG_MODE) {
        engine.set_reason("Solar mode — the inverter hasn't taken SBG yet; the app looks again later.").await;
        return normal_interval(config);
    }

    let discharge = estimate_discharge_a(reading.load_w, reading.pv_w, reading.batt_v).unwrap_or(reading.discharge_a);
    let input = build_night_input(ctx, reading, memory, config, soc, discharge, false);
    let plan = match ask_night(engine, ctx, reading, input, soc).await {
        Ok(plan) => plan,
        Err(error) => {
            engine.ai_failure(&mut memory.night.ai_failure_notified, error, "Solar").await;
            return normal_interval(config);
        }
    };
    memory.night.ai_failure_notified = false;
    memory.night.last_reserve_soc = Some(plan.reserve_soc);
    store_ai_grid_plan(&mut memory.grid, &plan, now);
    engine.set_agent_reason(&plan.reason, plan.model.as_deref()).await;
    let recheck_at = now + chrono::Duration::minutes(plan.recheck_minutes as i64);

    let stay_on_grid = |memory: &mut EngineMemory| {
        memory.night.next_check_at = Some(recheck_at);
    };

    // An early start only helps when waiting would leave battery unused at
    // sunrise; otherwise the battery is needed for the night.
    let waiting_leaves = sunrise_soc_if_waiting(ctx, reading, config, soc);
    if plan.on_battery && waiting_leaves.is_some_and(|left| left <= plan.reserve_soc) {
        let reason = format!(
            "Solar mode until {} — the battery is needed for the night: waiting would leave only about {} by sunrise, under the {} reserve.",
            clock_time(usual_start),
            fmt_pct(waiting_leaves.unwrap_or_default().max(0.0).round()),
            fmt_pct(plan.reserve_soc)
        );
        engine.record(now, Window::Night, "solar", Some(plan.reserve_soc), None, None, false, &reason);
        engine.set_reason(&reason).await;
        memory.night.next_check_at = Some(usual_start.min(recheck_at.max(now)));
        return until(now, memory.night.next_check_at, normal_interval(config));
    }

    if !plan.on_battery || soc <= plan.reserve_soc {
        engine.record_by(plan.model.as_deref(), now, Window::Night, "solar", Some(plan.reserve_soc), Some(plan.recheck_minutes), Some(plan.confidence), false, &plan.reason);
        stay_on_grid(memory);
        return until(now, memory.night.next_check_at, normal_interval(config));
    }
    if guardrails::engagement_cap_reached(memory.night.engagements) {
        engine.record_by(plan.model.as_deref(), now, Window::Night, "sbg", Some(plan.reserve_soc), Some(plan.recheck_minutes), Some(plan.confidence), false, &plan.reason);
        memory.night.phase = NightPhase::Paused;
        engine.notify_info("Reached tonight's battery engagement limit — staying on Solar").await;
        engine.set_phase(Phase::Paused).await;
        return normal_interval(config);
    }
    if !guardrails::can_write(reading.grid_on(), false, memory.night.last_write_at, Instant::now()) {
        engine.record_by(plan.model.as_deref(), now, Window::Night, "sbg", Some(plan.reserve_soc), Some(plan.recheck_minutes), Some(plan.confidence), false, &plan.reason);
        memory.night.next_check_at = Some(now + chrono::Duration::minutes(AI_RETRY_MINUTES));
        return until(now, memory.night.next_check_at, normal_interval(config));
    }
    let sent = engine.write_mode(SBG_MODE).await;
    if !sent && engine.state.pending_mode().is_none_or(|pending| pending.mode != SBG_MODE) {
        return normal_interval(config);
    }

    engine.record_by(plan.model.as_deref(), now, Window::Night, "sbg", Some(plan.reserve_soc), Some(plan.recheck_minutes), Some(plan.confidence), sent, &plan.reason);
    let night = &mut memory.night;
    if !config.dry_run {
        night.last_write_at = Some(Instant::now());
        if sent {
            night.last_written_mode = Some(SBG_MODE);
        }
    } else {
        night.sim_soc = Some(soc);
        night.sim_updated_at = Some(now);
    }
    night.effective_mode = Some(if sent { SBG_MODE } else { SOLAR_MODE });
    night.engagements += 1;
    night.on_battery_since = Some(now);
    night.plan = Some(ActivePlan {
        reserve_soc: plan.reserve_soc,
        reason: plan.reason.clone(),
    });
    night.next_check_at = None;
    enter_verifying(night, now);
    if sent {
        engine
            .notify_action(&format!("switch to battery (SBG) until {} — {}", fmt_pct(plan.reserve_soc), plan.reason))
            .await;
    }
    engine.set_phase(Phase::NightVerifying).await;
    FAST_TICK
}

async fn night_verifying(
    engine: &Engine<'_>,
    memory: &mut EngineMemory,
    reading: &EngineReading,
    ctx: &Context,
    soc: Option<f64>,
) -> Duration {
    let config = engine.config;
    let now = ctx.clock.now;
    engine.set_phase(Phase::NightVerifying).await;

    let Some(started) = memory.night.verify_started_at else {
        memory.night.verify_started_at = Some(now);
        return FAST_TICK;
    };
    if now - started < VERIFY_SETTLE {
        return FAST_TICK;
    }
    memory.night.verify_samples.push(night_discharge_a(reading, config.dry_run));
    if memory.night.verify_samples.len() < VERIFY_SAMPLES_NEEDED {
        return VERIFY_SAMPLE_INTERVAL;
    }
    let Some(soc) = soc else {
        return normal_interval(config);
    };
    let average = memory.night.verify_samples.iter().sum::<f64>() / memory.night.verify_samples.len() as f64;
    let input = build_night_input(ctx, reading, memory, config, soc, average, !config.dry_run);
    match ask_night(engine, ctx, reading, input, soc).await {
        Ok(plan) => apply_on_battery_plan(engine, memory, plan, soc, now, true).await,
        Err(error) => on_battery_ai_failure(engine, memory, error, now).await,
    }
}

async fn night_on_battery(
    engine: &Engine<'_>,
    memory: &mut EngineMemory,
    reading: &EngineReading,
    ctx: &Context,
    soc: Option<f64>,
) -> Duration {
    let config = engine.config;
    let now = ctx.clock.now;
    engine.set_phase(Phase::NightOnBattery).await;
    let planned = memory.night.plan.as_ref().map(|plan| plan.reserve_soc).unwrap_or(config.min_soc_percent);
    let reserve = planned.max(standby_reserve(ctx, reading, config));
    let Some(soc) = soc else {
        return normal_interval(config);
    };

    if soc <= reserve {
        let reason = if soc <= planned {
            format!("Reached the {} reserve — keeping the rest as backup for tonight.", fmt_pct(planned))
        } else {
            format!(
                "Stopped at {} — Solar mode still draws a little from the battery, and that's what it needs to stay above {} until sunrise.",
                fmt_pct(reserve),
                fmt_pct(config.min_soc_percent)
            )
        };
        let reason = if reading.soc.is_none() {
            format!("{reason} The battery monitor is offline, so the charge is estimated from the house load.")
        } else {
            reason
        };
        if !revert_to_solar(engine, &mut memory.night, &format!("switch to Solar — {}", reason.to_lowercase())).await {
            return normal_interval(config);
        }
        engine.record(now, Window::Night, "solar", Some(reserve), None, None, true, &reason);
        engine.set_reason(&reason).await;
        memory.night.phase = NightPhase::ReserveKept;
        memory.night.next_check_at = None;
        engine.set_phase(Phase::NightReserve).await;
        return normal_interval(config);
    }

    if !engine.state.mode_given_up(SOLAR_MODE) && memory.night.next_check_at.is_none_or(|next| now >= next) {
        let discharge = night_discharge_a(reading, config.dry_run);
        let input = build_night_input(ctx, reading, memory, config, soc, discharge, !config.dry_run);
        return match ask_night(engine, ctx, reading, input, soc).await {
            Ok(plan) => apply_on_battery_plan(engine, memory, plan, soc, now, false).await,
            Err(error) => on_battery_ai_failure(engine, memory, error, now).await,
        };
    }
    on_battery_sleep(config, now, memory.night.next_check_at, soc, reserve)
}

fn on_battery_sleep(config: &AutomationConfig, now: NaiveDateTime, next: Option<NaiveDateTime>, soc: f64, reserve: f64) -> Duration {
    let wait = until(now, next, normal_interval(config));
    if soc - reserve < NEAR_RESERVE_MARGIN {
        wait.min(NEAR_RESERVE_TICK)
    } else {
        wait
    }
}

async fn apply_on_battery_plan(
    engine: &Engine<'_>,
    memory: &mut EngineMemory,
    plan: ClampedPlan,
    soc: f64,
    now: NaiveDateTime,
    confirming: bool,
) -> Duration {
    let config = engine.config;
    memory.night.ai_failures = 0;
    memory.night.ai_failure_notified = false;
    memory.night.last_reserve_soc = Some(plan.reserve_soc);
    store_ai_grid_plan(&mut memory.grid, &plan, now);
    engine.set_agent_reason(&plan.reason, plan.model.as_deref()).await;
    let recheck_at = now + chrono::Duration::minutes(plan.recheck_minutes as i64);

    if !plan.on_battery || soc <= plan.reserve_soc {
        if !revert_to_solar(engine, &mut memory.night, &format!("switch to Solar — {}", plan.reason)).await {
            memory.night.phase = NightPhase::OnBattery;
            memory.night.next_check_at = Some(recheck_at);
            return normal_interval(config);
        }
        engine.record_by(plan.model.as_deref(), now, Window::Night, "solar", Some(plan.reserve_soc), Some(plan.recheck_minutes), Some(plan.confidence), true, &plan.reason);
        memory.night.phase = NightPhase::Deciding;
        memory.night.next_check_at = Some(recheck_at);
        memory.night.verify_samples.clear();
        engine.set_phase(Phase::NightDeciding).await;
        return until(now, memory.night.next_check_at, normal_interval(config));
    }

    engine.record_by(plan.model.as_deref(), now, Window::Night, "sbg", Some(plan.reserve_soc), Some(plan.recheck_minutes), Some(plan.confidence), false, &plan.reason);
    memory.night.plan = Some(ActivePlan {
        reserve_soc: plan.reserve_soc,
        reason: plan.reason.clone(),
    });
    memory.night.phase = NightPhase::OnBattery;
    memory.night.next_check_at = Some(recheck_at);
    if confirming {
        engine
            .notify_info(&format!("On battery until {} — {}", fmt_pct(plan.reserve_soc), plan.reason))
            .await;
    }
    engine.set_phase(Phase::NightOnBattery).await;
    on_battery_sleep(config, now, memory.night.next_check_at, soc, plan.reserve_soc)
}

async fn on_battery_ai_failure(engine: &Engine<'_>, memory: &mut EngineMemory, error: AgentError, now: NaiveDateTime) -> Duration {
    let config = engine.config;
    let why = error.user_reason();
    tracing::warn!("automation agent call failed while on battery: {error}");
    memory.night.ai_failures += 1;
    if memory.night.ai_failures >= MAX_AI_FAILURES {
        if revert_to_solar(engine, &mut memory.night, &format!("switch to Solar — AI unavailable ({why}), not running the battery unattended")).await {
            memory.night.phase = NightPhase::Deciding;
            memory.night.ai_failures = 0;
            memory.night.next_check_at = Some(now + chrono::Duration::minutes(AI_RETRY_MINUTES));
            engine.set_phase(Phase::NightDeciding).await;
        } else {
            memory.night.next_check_at = Some(now + chrono::Duration::minutes(AI_RETRY_MINUTES));
        }
        return normal_interval(config);
    }
    let reserve = memory.night.plan.as_ref().map(|plan| plan.reserve_soc).unwrap_or(config.min_soc_percent);
    if !memory.night.ai_failure_notified {
        memory.night.ai_failure_notified = true;
        engine
            .notify_info(&format!("AI unavailable ({why}) — staying on battery until {} and retrying", fmt_pct(reserve)))
            .await;
    }
    if memory.night.phase == NightPhase::Verifying {
        enter_verifying(&mut memory.night, now);
        return FAST_TICK;
    }
    memory.night.next_check_at = Some(now + chrono::Duration::minutes(AI_RETRY_MINUTES));
    normal_interval(config)
}

fn day_projection(ctx: &Context, reading: &EngineReading, config: &AutomationConfig) -> Option<DayProjection> {
    let soc = reading.soc?;
    let radiation = |at: NaiveDateTime| ctx.forecast.as_ref().and_then(|forecast| forecast.radiation_during(at));
    let pv_curve = |at: NaiveDateTime| solar::curve_at(&ctx.today_pv, at);
    let typical = |hour: u32| typical_day_load(ctx, hour);
    Some(project_day(DayProjectionInput {
        now: ctx.clock.now,
        sunset: ctx.clock.sunset_today,
        soc,
        rated_ah: reading.rated_capacity_ah,
        batt_v: reading.batt_v,
        charge_a: reading.charge_a.unwrap_or(0.0),
        max_charge_a: reading.max_charge_a,
        pv_now_w: reading.pv_w,
        pv_array_watts: config.pv_array_watts,
        pv_ratio: ctx.pv_ratio,
        current_load_w: reading.load_w,
        radiation_during: &radiation,
        pv_during: (!ctx.today_pv.is_empty()).then_some(&pv_curve as &dyn Fn(NaiveDateTime) -> Option<f64>),
        typical_load_for_hour: &typical,
    }))
}

/// On SBG the battery covers whatever the sun doesn't. Measured when the
/// inverter really is on SBG; in dry run (inverter still on Solar) it's the
/// shortfall the battery *would* be covering.
fn draining_on_sbg(reading: &EngineReading) -> bool {
    if reading.mode == Some(SBG_MODE) && !reading.estimates_draw {
        return reading.battery_a.is_some_and(|amps| amps < -DAY_DRAIN_A);
    }
    match (reading.load_w, reading.pv_w) {
        (Some(load), Some(pv)) => load - pv > DAY_DRAIN_A * pack_volts(reading),
        _ => false,
    }
}

fn sbg_not_draining(reading: &EngineReading) -> bool {
    reading.source == "inverter"
        && reading.mode == Some(SBG_MODE)
        && reading.grid_on() == Some(true)
        && match (reading.load_w, reading.pv_w, reading.battery_a) {
            (Some(load), Some(pv), Some(amps)) => load - pv >= STUCK_SBG_SHORTFALL_W && amps > -DAY_DRAIN_A,
            _ => false,
        }
}

/// The inverter sometimes sits on SBG without covering the shortfall from the
/// battery; switching to Solar and back to SBG makes it re-apply the setting.
async fn recover_stuck_sbg(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading) -> Option<Duration> {
    let probing = memory.mode_probe_at.is_some_and(|at| at.elapsed() < MODE_PROBE_QUIET);
    let unsettled = engine.state.pending_mode().is_some() || memory.probe_restore.is_some();
    let spent = match memory.window {
        Some(Window::Day) => reading.soc.is_some_and(|soc| soc <= day_floor(engine.config)),
        _ => guardrails::below_floor(reading.soc, engine.config.min_soc_percent),
    };
    let blocked = engine.state.mode_waits(SOLAR_MODE) || engine.state.mode_waits(SBG_MODE);
    if engine.config.dry_run || probing || unsettled || blocked || spent || !sbg_not_draining(reading) {
        memory.stuck_sbg_since = None;
        return None;
    }
    let since = *memory.stuck_sbg_since.get_or_insert_with(Instant::now);
    if memory.last_sbg_kick_at.is_some_and(|at| at.elapsed() < STUCK_SBG_COOLDOWN) {
        return None;
    }
    if since.elapsed() < Duration::from_secs(STUCK_SBG_MINUTES as u64 * 60) {
        return Some(FAST_TICK);
    }
    memory.stuck_sbg_since = None;
    memory.last_sbg_kick_at = Some(Instant::now());
    if !engine.write_mode(SOLAR_MODE).await {
        engine.state.set_pending_mode(None);
        return None;
    }
    tokio::time::sleep(STUCK_SBG_SETTLE).await;
    if engine.write_mode(SBG_MODE).await {
        engine
            .notify_info("The battery wasn't covering the house on SBG — switched to Solar and back to SBG to reset the inverter")
            .await;
    } else {
        let solar = Some(SOLAR_MODE);
        match memory.window {
            Some(Window::Day) => (memory.day.effective_mode, memory.day.last_written_mode) = (solar, solar),
            _ => (memory.night.effective_mode, memory.night.last_written_mode) = (solar, solar),
        }
    }
    Some(FAST_TICK)
}

fn sun_is_done(ctx: &Context, reading: &EngineReading) -> bool {
    let now = ctx.clock.now;
    let sunset = ctx.clock.sunset_today;
    now >= sunset
        || (sunset - now <= chrono::Duration::minutes(SUN_GONE_BEFORE_SUNSET_MINUTES)
            && reading.pv_w.is_some_and(|pv| pv < SUN_GONE_PV_W))
}

fn typical_day_load(ctx: &Context, hour: u32) -> Option<f64> {
    ctx.day_profile.iter().find(|h| h.hour == hour).map(|h| h.load_w)
}

/// The house without the flexible loads, which the loads planner adds itself.
fn base_day_load(ctx: &Context, hour: u32) -> Option<f64> {
    ctx.day_base.iter().find(|h| h.hour == hour).map(|h| h.load_w)
}

async fn switch_day_mode(
    engine: &Engine<'_>,
    day: &mut DayMemory,
    reading: &EngineReading,
    now: NaiveDateTime,
    target: u32,
    body: &str,
) -> bool {
    if !guardrails::can_write(reading.grid_on(), false, day.last_write_at, Instant::now()) {
        return false;
    }
    if !engine.write_mode(target).await {
        return false;
    }
    if !engine.config.dry_run {
        day.last_write_at = Some(Instant::now());
        day.last_written_mode = Some(target);
    }
    day.effective_mode = Some(target);
    day.last_switch_at = Some(now);
    day.switches_today += 1;
    engine.notify_action(body).await;
    true
}

async fn day_tick(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading, ctx: &Context) -> Duration {
    watch_low_pv(engine, &mut memory.day, reading, ctx).await;
    let sleep_for = day_decide(engine, memory, reading, ctx).await;
    let day = &memory.day;
    let on_sbg = day.user_hold_until.is_none() && day.effective_mode == Some(SBG_MODE);
    let nearly_spent = reading.soc.is_some_and(|soc| soc <= day_floor(engine.config) + LEND_BACK_PTS)
        || lend_budget(ctx, reading, engine.config).is_some_and(|lend| lend < LEND_BACK_PTS);
    let sleep_for = if on_sbg && nearly_spent { sleep_for.min(FAST_TICK) } else { sleep_for };
    let dim_on_sbg = day.user_hold_until.is_none()
        && day.effective_mode == Some(SBG_MODE)
        && day.sky.is_some_and(|(sky, _)| sky != Sky::Sun);
    let sleep_for = if dim_on_sbg { sleep_for.min(DIM_TICK) } else { sleep_for };
    let alert_at = day
        .low_pv_since
        .filter(|_| !day.low_pv_notified)
        .map(|since| since + chrono::Duration::minutes(LOW_PV_ALERT_MINUTES));
    until(ctx.clock.now, alert_at, sleep_for)
}

async fn watch_low_pv(engine: &Engine<'_>, day: &mut DayMemory, reading: &EngineReading, ctx: &Context) {
    let now = ctx.clock.now;
    if reading.pv_w.is_some_and(|pv| pv >= SUN_PV_W) {
        day.low_pv_notified = false;
    }
    let low = reading.mode == Some(SBG_MODE)
        && reading.pv_w.is_some_and(|pv| pv < NO_SUN_PV_W)
        && draining_on_sbg(reading)
        && !sun_is_done(ctx, reading);
    if !low {
        day.low_pv_since = None;
        return;
    }
    let since = *day.low_pv_since.get_or_insert(now);
    let minutes = (now - since).num_minutes();
    if day.low_pv_notified || minutes < LOW_PV_ALERT_MINUTES {
        return;
    }
    day.low_pv_notified = true;
    let pv = reading.pv_w.unwrap_or_default().round();
    let amps = reading
        .battery_a
        .map(f64::abs)
        .or_else(|| estimate_discharge_a(reading.load_w, reading.pv_w, reading.batt_v))
        .unwrap_or_default();
    let message = format!(
        "Solar is only making {pv} W and the battery has been draining ({amps:.1} A) for {minutes} minutes."
    );
    engine.state.notify_event(message.clone()).await;
    engine.notifier.send(Importance::Info, "Low solar", &message);
}

fn need_verb(loads: &str) -> &'static str {
    if loads.contains(" and ") { "need" } else { "needs" }
}

async fn day_decide(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading, ctx: &Context) -> Duration {
    let config = engine.config;
    let now = ctx.clock.now;
    let grid_loads = memory.loads.grid_now().map(str::to_string);
    let sun_load = memory.loads.sun_only_load();
    let probe_quiet = memory.mode_probe_at.is_none_or(|at| at.elapsed() >= MODE_PROBE_QUIET);
    adopt_late_write(engine, &mut memory.day.last_written_mode, &mut memory.day.effective_mode, reading);
    let unsettled = engine.state.pending_mode().is_some() || memory.probe_restore.is_some();
    let day = &mut memory.day;
    if let Some(hold) = day.user_hold_until {
        if now < hold {
            day.next_check_at = Some(hold);
            engine.set_phase(Phase::UserHold).await;
            return until(now, Some(hold), normal_interval(config));
        }
        day.user_hold_until = None;
        day.next_check_at = None;
    }
    if probe_quiet && !unsettled && guardrails::user_took_over(reading.mode, day.last_written_mode, config.dry_run) {
        let hold = (now + chrono::Duration::minutes(USER_HOLD_MINUTES)).min(ctx.clock.evening_start_on(now.date()));
        day.user_hold_until = Some(hold);
        day.last_written_mode = reading.mode;
        day.effective_mode = reading.mode;
        day.last_switch_at = Some(now);
        day.next_check_at = Some(hold);
        engine
            .notify_info(&format!(
                "You switched the output to {} — the app keeps it and decides again at {}",
                mode_label(reading.mode).unwrap_or_default(),
                clock_time(hold)
            ))
            .await;
        engine.set_phase(Phase::UserHold).await;
        return until(now, Some(hold), normal_interval(config));
    }
    if day.effective_mode.is_none() || (!config.dry_run && !unsettled) {
        day.effective_mode = reading.mode.or(day.effective_mode);
    }
    engine.set_phase(Phase::Day).await;

    let floor = day_floor(config);
    let at_floor = reading.soc.is_some_and(|soc| soc <= floor);
    let lend = lend_budget(ctx, reading, config);
    let spent = day.effective_mode == Some(SBG_MODE)
        && reading.grid_on() != Some(false)
        && draining_on_sbg(reading)
        && (at_floor || lend.is_some_and(|lend| lend <= 0.0));
    if spent {
        day.last_write_at = None;
    }

    if sun_is_done(ctx, reading) {
        let evening = clock_time(ctx.clock.evening_start_on(now.date()));
        let sun = if now >= ctx.clock.sunset_today { "The sun has set" } else { "The sun is done for the day" };
        let reason = format!("{sun} — Solar mode, keeping the battery for tonight; the night plan starts at {evening}.");
        let notice = format!("switch to Solar — {}, keeping the battery for tonight", sun.to_lowercase());
        if day.effective_mode == Some(SBG_MODE) && switch_day_mode(engine, day, reading, now, SOLAR_MODE, &notice).await
        {
            engine.record(now, Window::Day, "solar", None, None, None, true, &reason);
        }
        engine.set_reason(&reason).await;
        return normal_interval(config);
    }

    if spent {
        return leave_spent_sbg(engine, day, reading, now, at_floor).await;
    }

    let refills = lend.is_none_or(|lend| lend > 0.0) && !day.budget_spent && !at_floor;
    let sun_up = reading.pv_w.is_some_and(|pv| pv >= SUN_LOAD_MIN_PV_W);
    if let Some(load) = sun_load.filter(|_| refills && sun_up) {
        let verb = if load == "the geyser" { "heats" } else { "charges" };
        let reason = format!(
            "SBG — {load} {verb} on the panels, not the grid; the battery charges less meanwhile and the sun refills it later."
        );
        if day.effective_mode != Some(SBG_MODE) {
            let notice = format!("switch to SBG — {load} {verb} on the panels, not the grid; the battery charges less meanwhile");
            if switch_day_mode(engine, day, reading, now, SBG_MODE, &notice).await {
                engine.record(now, Window::Day, "sbg", None, None, None, true, &reason);
            }
        }
        day.next_check_at = None;
        engine.set_reason(&reason).await;
        return normal_interval(config);
    }

    if let Some(loads) = grid_loads.filter(|_| reading.grid_on() == Some(true)) {
        let verb = need_verb(&loads);
        let reason = format!(
            "Solar mode — {loads} {verb} more than the sun gives, and the battery can't lend it and still be full by sunset, so the grid tops it up."
        );
        if day.effective_mode != Some(SOLAR_MODE) {
            let notice = format!("switch to Solar — {loads} {verb} more than the sun gives; the grid tops it up so the battery stays for tonight");
            if switch_day_mode(engine, day, reading, now, SOLAR_MODE, &notice).await {
                engine.record(now, Window::Day, "solar", None, None, None, true, &reason);
            }
        }
        day.next_check_at = None;
        engine.set_reason(&reason).await;
        return normal_interval(config);
    }

    let Some(seen) = sky_now(day.effective_mode, ctx, reading) else {
        engine.set_reason("Waiting for a solar reading from the inverter.").await;
        return normal_interval(config);
    };
    let since = match day.sky {
        Some((sky, since)) if (sky == Sky::Sun) == (seen == Sky::Sun) => since,
        _ => now,
    };
    day.sky = Some((seen, since));
    if let Some(lend) = lend {
        return day_by_budget(engine, day, reading, now, seen, lend).await;
    }
    if day.effective_mode == Some(SOLAR_MODE) && (at_floor || (day.budget_spent && reading.soc.is_some_and(|soc| soc < floor + LEND_BACK_PTS))) {
        day.next_check_at = None;
        engine
            .set_reason(&format!(
                "Solar mode — the battery was down to {}, so it lends again once it is back to {}.",
                fmt_pct(floor),
                fmt_pct(floor + LEND_BACK_PTS)
            ))
            .await;
        return normal_interval(config);
    }
    let outlook = sun_outlook(ctx);
    let (target, wait) = match seen {
        Sky::Sun => (SBG_MODE, Some(SUN_BACK_MINUTES)),
        dim => (SOLAR_MODE, day_switch_after(dim, outlook)),
    };
    let pv = reading.pv_w.unwrap_or_default().round();
    let forecast = forecast_note(outlook);

    if day.effective_mode == Some(target) {
        day.next_check_at = None;
        if seen == Sky::Sun {
            day.ai_next_at = None;
        }
        let reason = match seen {
            Sky::Sun => "SBG — the sun and the battery carry the house. Short battery drains while the panels ramp up are normal.".to_string(),
            _ => format!("Solar mode — little sun ({pv} W){forecast}, so the grid carries the house and the battery is kept for tonight."),
        };
        engine.set_reason(&reason).await;
        return normal_interval(config);
    }

    if day.effective_mode == Some(SBG_MODE) && !engine.state.mode_waits(SOLAR_MODE) && needs_judgement(seen, outlook) {
        if let Some(sleep_for) = ask_day_agent(engine, day, reading, ctx, seen, since).await {
            return sleep_for;
        }
    }

    let Some(wait) = wait else {
        day.next_check_at = None;
        engine
            .set_reason(&format!("Cloudy ({pv} W) and the battery is draining, but {} — staying on SBG.", sun_coming(outlook)))
            .await;
        return normal_interval(config);
    };
    let switch_at = since + chrono::Duration::minutes(wait);
    if now < switch_at {
        day.next_check_at = Some(switch_at);
        let reason = match seen {
            Sky::Sun => format!("The sun is back ({pv} W) — back to SBG at {} if it holds.", clock_time(switch_at)),
            _ => format!(
                "Little sun ({pv} W){forecast} and the battery is draining — staying on SBG; Solar mode at {} if it holds.",
                clock_time(switch_at)
            ),
        };
        engine.set_reason(&reason).await;
        return until(now, day.next_check_at, normal_interval(config));
    }

    let reason = match seen {
        Sky::Sun => format!("The sun is back ({pv} W) — SBG, so the sun and the battery carry the house."),
        _ => format!(
            "Little sun ({pv} W) for {wait} minutes{forecast} — Solar mode so the grid carries the house and the battery is kept for tonight."
        ),
    };
    let notice = format!("switch to {} — {}", output_mode_name(target), reason.to_lowercase());
    if switch_day_mode(engine, day, reading, now, target, &notice).await {
        engine.record(now, Window::Day, if target == SBG_MODE { "sbg" } else { "solar" }, None, None, None, true, &reason);
        day.next_check_at = None;
        if target == SBG_MODE {
            day.budget_spent = false;
        }
    }
    engine.set_reason(&reason).await;
    normal_interval(config)
}

struct SunRefill {
    steps: Vec<(f64, f64)>,
    volts: f64,
    per_ah: f64,
    max_charge_a: Option<f64>,
}

impl SunRefill {
    fn level_at_sunset(&self, start: f64) -> f64 {
        self.steps.iter().fold(start, |level, (net, hours)| {
            if *net <= 0.0 {
                return level;
            }
            let amps = self.max_charge_a.map_or(net / self.volts, |max| (net / self.volts).min(max));
            (level + amps * hours * self.per_ah).min(100.0)
        })
    }
}

fn sun_refill(ctx: &Context, reading: &EngineReading, config: &AutomationConfig) -> Option<SunRefill> {
    if config.pv_array_watts <= 0.0 || ctx.today_pv.is_empty() || reading.rated_capacity_ah <= 0.0 {
        return None;
    }
    let sunset = ctx.clock.sunset_today;
    let mut steps = Vec::new();
    let usual = recent_load_w(ctx, reading);
    let sustained = sustained_load_w(ctx, reading).filter(|_| reading.mode != Some(SBG_MODE));
    let sustained_until = ctx.clock.now + chrono::Duration::minutes(SUSTAINED_HOLD_MINUTES);
    let mut at = ctx.clock.now;
    while at < sunset {
        let end = (at + chrono::Duration::minutes(LEND_STEP_MINUTES)).min(sunset);
        let middle = at + (end - at) / 2;
        let pv = solar::curve_at(&ctx.today_pv, middle).unwrap_or(0.0);
        let typical = typical_day_load(ctx, middle.hour()).or(usual).unwrap_or(0.0);
        let house = sustained.filter(|load| middle < sustained_until && *load > typical + SUSTAINED_ABOVE_W).unwrap_or(typical);
        steps.push((pv - house, (end - at).num_seconds() as f64 / 3600.0));
        at = end;
    }
    Some(SunRefill {
        steps,
        volts: pack_volts(reading),
        per_ah: soc_per_ah(reading.rated_capacity_ah),
        max_charge_a: reading.max_charge_a,
    })
}

fn recent_load_w(ctx: &Context, reading: &EngineReading) -> Option<f64> {
    let since = ctx.clock.now - chrono::Duration::minutes(SKY_WINDOW_MINUTES);
    let loads: Vec<f64> = ctx
        .samples
        .iter()
        .filter(|sample| sample.at > since && sample.at < ctx.clock.now)
        .filter_map(|sample| sample.load_w)
        .chain(reading.load_w)
        .collect();
    (!loads.is_empty()).then(|| loads.iter().sum::<f64>() / loads.len() as f64)
}

fn sustained_load_w(ctx: &Context, reading: &EngineReading) -> Option<f64> {
    let since = ctx.clock.now - chrono::Duration::minutes(SUSTAINED_WINDOW_MINUTES);
    let loads: Vec<f64> = ctx
        .samples
        .iter()
        .filter(|sample| sample.at > since && sample.at < ctx.clock.now)
        .filter_map(|sample| sample.load_w)
        .chain(reading.load_w)
        .collect();
    (loads.len() >= SUSTAINED_MIN_READINGS).then(|| loads.into_iter().fold(f64::INFINITY, f64::min))
}

fn day_floor(config: &AutomationConfig) -> f64 {
    config.min_soc_percent + LEND_FLOOR_MARGIN_PTS
}

fn projected_sunset_soc(ctx: &Context, reading: &EngineReading, config: &AutomationConfig) -> Option<f64> {
    let refill = sun_refill(ctx, reading, config)?;
    Some(refill.level_at_sunset(reading.soc?))
}

/// How many points the battery can give the house now and still be brought
/// back to full by the sun left today (live-corrected), down to a little above
/// the floor. Below zero, the sun left can't fill it even without lending.
/// `None` without the panel size or a forecast.
fn lend_budget(ctx: &Context, reading: &EngineReading, config: &AutomationConfig) -> Option<f64> {
    let refill = sun_refill(ctx, reading, config)?;
    let soc = reading.soc?;
    let refill = |start: f64| refill.level_at_sunset(start);
    let refilled = refill(soc);
    if refilled < FULL_SOC {
        return Some(refilled - FULL_SOC);
    }
    let most = (soc - day_floor(config)).max(0.0);
    if refill(soc - most) >= FULL_SOC {
        return Some(most);
    }
    let (mut ok, mut short) = (0.0, most);
    for _ in 0..30 {
        let middle = (ok + short) / 2.0;
        if refill(soc - middle) >= FULL_SOC {
            ok = middle;
        } else {
            short = middle;
        }
    }
    Some(ok)
}

fn lend_text(lend: f64) -> String {
    if lend < 1.0 { "under 1%".into() } else { format!("about {lend:.0}%") }
}

/// The family's rule for the house by day: the battery lends (SBG) only as
/// much as the sun left today can put back; once it can't, Solar mode so the
/// grid carries the house. Back to SBG only with a few points to spare.
async fn day_by_budget(
    engine: &Engine<'_>,
    day: &mut DayMemory,
    reading: &EngineReading,
    now: NaiveDateTime,
    seen: Sky,
    lend: f64,
) -> Duration {
    let config = engine.config;
    let pv = reading.pv_w.unwrap_or_default().round();
    if day.effective_mode == Some(SOLAR_MODE) {
        if lend < LEND_BACK_PTS {
            day.lend_since = None;
            day.next_check_at = None;
            let reason = if lend <= 0.0 {
                "Solar mode — the sun left today can't refill the battery if it lends, so the grid carries the house; spare sun still charges it.".to_string()
            } else {
                format!(
                    "Solar mode — the sun left today could refill only {}, so the grid carries the house; spare sun still charges the battery.",
                    lend_text(lend)
                )
            };
            engine.set_reason(&reason).await;
            return normal_interval(config);
        }
        let back_at = *day.lend_since.get_or_insert(now) + chrono::Duration::minutes(SUN_BACK_MINUTES);
        if now < back_at {
            day.next_check_at = Some(back_at);
            let reason = format!(
                "The sun left today can refill {} — back to SBG at {} if it holds.",
                lend_text(lend),
                clock_time(back_at)
            );
            engine.set_reason(&reason).await;
            return until(now, day.next_check_at, normal_interval(config));
        }
        let reason = format!("SBG — the sun left today can refill {}, so the battery carries the house again.", lend_text(lend));
        let notice = format!("switch to SBG — the sun left today can refill {} of battery", lend_text(lend));
        if switch_day_mode(engine, day, reading, now, SBG_MODE, &notice).await {
            engine.record(now, Window::Day, "sbg", None, None, None, true, &reason);
            day.lend_since = None;
            day.next_check_at = None;
            day.budget_spent = false;
        }
        engine.set_reason(&reason).await;
        return normal_interval(config);
    }

    day.lend_since = None;
    day.next_check_at = None;
    if seen == Sky::Sun {
        engine
            .set_reason("SBG — the sun and the battery carry the house. Short battery drains while the panels ramp up are normal.")
            .await;
        return normal_interval(config);
    }
    if lend > 0.0 {
        let reason = format!(
            "Cloudy ({pv} W) — the battery can lend {} more and the sun left today still refills it, so SBG stays.",
            lend_text(lend)
        );
        engine.set_reason(&reason).await;
        return normal_interval(config);
    }
    let reason = format!(
        "Solar mode — at {pv} W the battery is draining and the sun left today can't refill any more, so the grid carries the house and the battery is kept for tonight."
    );
    let notice = "switch to Solar — the sun left today can't refill what the battery gives, so the grid carries the house";
    day.budget_spent = true;
    if switch_day_mode(engine, day, reading, now, SOLAR_MODE, notice).await {
        engine.record(now, Window::Day, "solar", None, None, None, true, &reason);
    }
    engine.set_reason(&reason).await;
    normal_interval(config)
}

async fn leave_spent_sbg(engine: &Engine<'_>, day: &mut DayMemory, reading: &EngineReading, now: NaiveDateTime, at_floor: bool) -> Duration {
    let (reason, notice) = if at_floor {
        let level = fmt_pct(reading.soc.unwrap_or_default().round());
        (
            format!("Solar mode — the battery is down to {level} and still draining, so the grid carries the house."),
            format!("switch to Solar — the battery is down to {level}, so the grid carries the house"),
        )
    } else {
        (
            format!(
                "Solar mode — at {} W the battery is draining and the sun left today can't refill any more, so the grid carries the house and the battery is kept for tonight.",
                reading.pv_w.unwrap_or_default().round()
            ),
            "switch to Solar — the sun left today can't refill what the battery gives, so the grid carries the house".to_string(),
        )
    };
    day.lend_since = None;
    day.next_check_at = None;
    day.budget_spent = true;
    if !switch_day_mode(engine, day, reading, now, SOLAR_MODE, &notice).await {
        engine.set_reason("Switching to Solar, waiting for the inverter to take it — the battery has nothing left to lend.").await;
        return FAST_TICK;
    }
    engine.record(now, Window::Day, "solar", None, None, None, true, &reason);
    engine.set_reason(&reason).await;
    normal_interval(engine.config)
}

/// The unclear middle the rules can't settle: a grey or dark sky where the
/// forecast is mixed, contradicts the sky, or is missing.
fn needs_judgement(sky: Sky, outlook: Option<Outlook>) -> bool {
    match (sky, outlook) {
        (Sky::Sun, _) => false,
        (Sky::Dark, Some(Outlook::Dark)) => false,
        (Sky::Grey, Some(Outlook::Dark | Outlook::Sunny)) => false,
        _ => true,
    }
}

/// Asks the AI whether to leave SBG. `Some` is the tick's answer; `None`
/// means the AI failed and the fixed rule decides.
async fn ask_day_agent(
    engine: &Engine<'_>,
    day: &mut DayMemory,
    reading: &EngineReading,
    ctx: &Context,
    seen: Sky,
    since: NaiveDateTime,
) -> Option<Duration> {
    let config = engine.config;
    let now = ctx.clock.now;
    let pv = reading.pv_w.unwrap_or_default().round();
    let ask_at = since + chrono::Duration::minutes(DIM_ASK_MINUTES);
    if now < ask_at {
        day.next_check_at = Some(ask_at);
        engine
            .set_reason(&format!(
                "Little sun ({pv} W) and the battery is draining — staying on SBG; checking again at {} if it holds.",
                clock_time(ask_at)
            ))
            .await;
        return Some(until(now, day.next_check_at, normal_interval(config)));
    }
    if let Some(next) = day.ai_next_at.filter(|next| now < *next) {
        if day.ai_failure_notified {
            return None;
        }
        day.next_check_at = Some(next);
        return Some(until(now, day.next_check_at, normal_interval(config)));
    }

    let decisions = engine.state.history.recent_decisions(now.date(), 50);
    let input = build_day_input(ctx, reading, day, seen, (now - since).num_minutes(), &decisions, config);
    let decision = match engine.agent.run_day(input).await {
        Ok(decision) => decision,
        Err(error) => {
            engine.ai_failure(&mut day.ai_failure_notified, error, "SBG").await;
            day.ai_next_at = Some(now + chrono::Duration::minutes(AI_RETRY_MINUTES));
            return None;
        }
    };
    day.ai_failure_notified = false;
    let recheck = decision.recheck_minutes.clamp(DAY_RECHECK_RANGE.0, DAY_RECHECK_RANGE.1) as i64;
    let recheck_at = now + chrono::Duration::minutes(recheck);
    day.ai_next_at = Some(recheck_at);
    day.next_check_at = Some(recheck_at);
    let model = decision.model.as_deref();

    if decision.mode != "solar" {
        engine.set_agent_reason(&decision.reason, model).await;
        return Some(until(now, day.next_check_at, normal_interval(config)));
    }

    let blocked_until = if day.switches_today >= MAX_DAY_SWITCHES {
        Some((None, format!("already switched {MAX_DAY_SWITCHES} times today")))
    } else {
        day.last_switch_at
            .map(|at| at + chrono::Duration::minutes(MIN_DAY_DWELL_MINUTES))
            .filter(|until| now < *until)
            .map(|until| (Some(until), format!("the last switch was less than {MIN_DAY_DWELL_MINUTES} minutes ago")))
    };
    if let Some((retry_at, why)) = blocked_until {
        if let Some(retry_at) = retry_at {
            day.ai_next_at = Some(retry_at);
            day.next_check_at = Some(retry_at);
        }
        let reason = format!("Staying on SBG — {why}, so it's too soon to switch to Solar mode.");
        engine.record_by(model, now, Window::Day, "sbg", None, Some(recheck as u32), Some(decision.confidence), false, &reason);
        engine.set_agent_reason(&reason, model).await;
        return Some(until(now, day.next_check_at, normal_interval(config)));
    }

    let notice = format!("switch to Solar — {}", decision.reason.to_lowercase());
    if switch_day_mode(engine, day, reading, now, SOLAR_MODE, &notice).await {
        engine.record_by(model, now, Window::Day, "solar", None, Some(recheck as u32), Some(decision.confidence), true, &decision.reason);
        day.next_check_at = None;
    }
    engine.set_agent_reason(&decision.reason, model).await;
    Some(normal_interval(config))
}

fn build_day_input(
    ctx: &Context,
    reading: &EngineReading,
    day: &DayMemory,
    sky: Sky,
    dim_minutes: i64,
    decisions: &[DecisionRow],
    config: &AutomationConfig,
) -> DayInput {
    let now = ctx.clock.now;
    let soc = reading.soc.unwrap_or_default();
    let projection = day_projection(ctx, reading, config);
    let typical_now = typical_day_load(ctx, now.hour());

    let mut history: Vec<DayHistoryRow> = Vec::new();
    let mut last_bucket = None;
    let from = now - chrono::Duration::minutes(DAY_HISTORY_MINUTES);
    for sample in ctx.samples.iter().filter(|sample| sample.at >= from && sample.at <= now) {
        let bucket = (sample.at - from).num_minutes() / DAY_HISTORY_STEP_MINUTES;
        let row = DayHistoryRow {
            time: hhmm(sample.at),
            pv_w: sample.pv_w.map(f64::round),
            load_w: sample.load_w.map(f64::round),
            battery_a: sample.battery_a.map(|amps| (amps * 10.0).round() / 10.0),
            mode: sample.mode.clone(),
        };
        if last_bucket == Some(bucket) {
            history.pop();
        }
        history.push(row);
        last_bucket = Some(bucket);
    }

    let forecast = ctx
        .forecast
        .as_ref()
        .map(|forecast| {
            forecast
                .hours_between(now, ctx.clock.sunset_today)
                .into_iter()
                .map(|hour| HourOutlookRow {
                    time: hhmm(hour.at),
                    cloud_pct: hour.cloud_pct.map(f64::round),
                    radiation_w_m2: hour.radiation_w_m2.map(f64::round),
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let tonight_start = ctx.clock.night_start_on(now.date());
    let tonight_needs_soc = night_trajectory(ctx, reading, config, tonight_start, 100.0, None)
        .0
        .last()
        .map(|point| (100.0 - point.soc).max(0.0).round());
    let soc_at_sunset = projection.as_ref().map(|p| p.soc_at_sunset.min(100.0)).unwrap_or(soc);
    let projected_sunrise_soc = night_trajectory(ctx, reading, config, tonight_start, soc_at_sunset, None)
        .0
        .last()
        .map(|point| point.soc.round());

    let today_switches = decisions
        .iter()
        .filter(|row| row.window == Window::Day.label() && row.applied && row.at.date() == now.date() && !row.mode.starts_with("grid_charge"))
        .rev()
        .map(|row| DaySwitchRow { time: hhmm(row.at), mode: row.mode.clone(), reason: row.reason.clone() })
        .collect();

    DayInput {
        now: with_part_of_day(
            now.format("%a %d %b %Y, %H:%M").to_string(),
            now.time(),
            ctx.clock.sunrise_today.time(),
            ctx.clock.sunset_today.time(),
        ),
        sunset: hhmm(ctx.clock.sunset_today),
        hours_of_sun_left: (((ctx.clock.sunset_today - now).num_minutes().max(0) as f64) / 60.0 * 10.0).round() / 10.0,
        current_mode: output_mode_name(day.effective_mode.unwrap_or(SBG_MODE)),
        soc: soc.round(),
        rated_capacity_ah: reading.rated_capacity_ah,
        battery_v: reading.batt_v,
        pv_w: reading.pv_w.map(f64::round),
        load_w: reading.load_w.map(f64::round),
        battery_a: reading.battery_a.map(|amps| (amps * 10.0).round() / 10.0),
        smart_load_on: reading.smart_load,
        sky: match sky {
            Sky::Sun => "sun",
            Sky::Grey => "grey",
            Sky::Dark => "dark",
        }
        .into(),
        dim_minutes,
        typical_load_now_w: typical_now.map(f64::round),
        load_is_unusual: matches!((reading.load_w, typical_now), (Some(load), Some(typical)) if load > typical * 1.5 + 300.0),
        last_90_min: history,
        forecast_available: ctx.forecast.is_some(),
        forecast,
        recent_days: ctx.weather.as_ref().map(recent_day_rows).unwrap_or_default(),
        projected_soc_at_sunset: projection.as_ref().map(|p| p.soc_at_sunset.min(100.0).round()),
        projected_full_at: projection.as_ref().and_then(|p| p.full_at).map(hhmm),
        usual_night_start: hhmm(tonight_start),
        tonight_needs_soc,
        projected_sunrise_soc,
        floor_soc: config.min_soc_percent,
        today_switches,
        switches_today: day.switches_today,
        minutes_since_last_switch: day.last_switch_at.map(|at| (now - at).num_minutes()),
    }
}

/// What the sky looks like from this reading. On SBG it only counts as dim
/// while the battery is draining: with a full battery the panels are throttled
/// to the load, so low PV alone means nothing. On Solar (the battery isn't
/// carrying the house) the sun has to be clearly back.
fn sky_now(effective: Option<u32>, ctx: &Context, reading: &EngineReading) -> Option<Sky> {
    let pv_now = reading.pv_w?;
    let now = ctx.clock.now;
    let since = now - chrono::Duration::minutes(SKY_WINDOW_MINUTES);
    let recent: Vec<&Sample> = ctx.samples.iter().filter(|sample| sample.at > since && sample.at < now).collect();
    let average = |values: Vec<f64>| (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64);
    let pv = average(recent.iter().filter_map(|sample| sample.pv_w).chain([pv_now]).collect()).unwrap_or(pv_now);
    let draining = if reading.mode == Some(SBG_MODE) && !reading.estimates_draw {
        reading.battery_a.is_some()
            && average(recent.iter().filter_map(|sample| sample.battery_a).chain(reading.battery_a).collect())
                .is_some_and(|amps| amps < -DAY_DRAIN_A)
    } else {
        let shortfall = |load: Option<f64>, pv: Option<f64>| load.zip(pv).map(|(load, pv)| load - pv);
        shortfall(reading.load_w, reading.pv_w).is_some()
            && average(
                recent
                    .iter()
                    .filter_map(|sample| shortfall(sample.load_w, sample.pv_w))
                    .chain(shortfall(reading.load_w, reading.pv_w))
                    .collect(),
            )
            .is_some_and(|watts| watts > DAY_DRAIN_A * pack_volts(reading))
    };
    let sky = if pv >= SUN_PV_W {
        Sky::Sun
    } else if effective == Some(SOLAR_MODE) {
        if pv < NO_SUN_PV_W { Sky::Dark } else { Sky::Grey }
    } else if !draining {
        Sky::Sun
    } else if pv < NO_SUN_PV_W {
        Sky::Dark
    } else {
        Sky::Grey
    };
    Some(sky)
}

/// The next few hours' sun, scaled by how the panels compare with the
/// forecast right now.
fn sun_outlook(ctx: &Context) -> Option<Outlook> {
    let forecast = ctx.forecast.as_ref()?;
    let peak = (0..OUTLOOK_HOURS)
        .filter_map(|hours| forecast.radiation_during(ctx.clock.now + chrono::Duration::hours(hours)))
        .reduce(f64::max)?;
    Some(if peak < DARK_W_M2 {
        Outlook::Dark
    } else if peak >= SUNNY_W_M2 {
        Outlook::Sunny
    } else {
        Outlook::Mixed
    })
}

/// How long a dim sky has to last before leaving SBG, or `None` to stay: the
/// forecast decides whether it's a passing cloud or a dark afternoon.
fn day_switch_after(sky: Sky, outlook: Option<Outlook>) -> Option<i64> {
    match (sky, outlook) {
        (Sky::Dark, Some(Outlook::Dark)) => Some(15),
        (Sky::Dark, Some(Outlook::Sunny)) => Some(90),
        (Sky::Dark, _) => Some(45),
        (Sky::Grey, Some(Outlook::Dark)) => Some(45),
        _ => None,
    }
}

fn forecast_note(outlook: Option<Outlook>) -> &'static str {
    match outlook {
        Some(Outlook::Dark) => " and the forecast stays dark",
        Some(Outlook::Sunny) => ", though the forecast shows sun soon",
        Some(Outlook::Mixed) => " with patchy sun forecast",
        None => "",
    }
}

fn sun_coming(outlook: Option<Outlook>) -> &'static str {
    match outlook {
        Some(Outlook::Sunny) => "the forecast shows sun soon",
        Some(Outlook::Mixed) => "the forecast shows some sun",
        _ => "there's still some sun",
    }
}

fn build_insights(
    state: &AutomationState,
    config: &AutomationConfig,
    memory: &EngineMemory,
    weather_fetched_at: Option<DateTime<Utc>>,
    reading: &EngineReading,
    ctx: &Context,
) -> AutomationInsights {
    let clock = &ctx.clock;
    let window = clock.window();
    let night = &memory.night;
    let on_battery_plan = memory.window == Some(Window::Night)
        && matches!(night.phase, NightPhase::Verifying | NightPhase::OnBattery);
    let simulated_soc = (config.dry_run && on_battery_plan).then_some(night.sim_soc).flatten();
    let day = (window == Window::Day).then(|| day_projection(ctx, reading, config)).flatten();

    let (trajectory, preview, basis) = match (window, reading.soc) {
        (Window::Night, Some(soc)) => {
            let start_soc = simulated_soc.unwrap_or(soc);
            let (points, basis) = night_trajectory(ctx, reading, config, clock.now, start_soc, reading.load_w);
            (points, false, Some(basis))
        }
        (Window::Day, Some(soc)) => {
            let start_soc = day.as_ref().map(|d| d.soc_at_sunset).unwrap_or(soc).min(100.0);
            let (points, basis) = night_trajectory(ctx, reading, config, clock.night_start_on(clock.now.date()), start_soc, None);
            (points, true, Some(basis))
        }
        _ => (Vec::new(), false, None),
    };
    let reserve_soc = on_battery_plan.then(|| night.plan.as_ref().map(|plan| plan.reserve_soc)).flatten();
    let since = if window == Window::Night { clock.evening_start() } else { clock.sunrise_today };
    let volts = pack_volts(reading);
    let backup_hours = reserve_soc.and_then(|reserve| {
        let per_hour = soc_per_hour_at(sleeping_load_w(&ctx.profile).or(reading.load_w)?, reading.rated_capacity_ah, volts)?;
        (per_hour > 0.0).then(|| ((reserve - config.min_soc_percent) / per_hour).max(0.0))
    });

    AutomationInsights {
        ready: false,
        updated_at: Some(clock.now),
        window: Some(window.label()),
        sunrise: Some(clock.sunrise_today),
        sunset: Some(clock.sunset_today),
        night_start: Some(if window == Window::Night { clock.night_start() } else { clock.night_start_on(clock.now.date()) }),
        next_sunrise: Some(clock.next_sunrise()),
        soc: reading.soc,
        simulated_soc,
        floor_soc: config.min_soc_percent,
        reserve_soc,
        reserve_eta: reserve_soc.and_then(|reserve| first_at_or_below(&trajectory, reserve)),
        trajectory,
        trajectory_is_preview: preview,
        trajectory_basis: basis,
        actual_soc: history::soc_points(&ctx.samples, since)
            .into_iter()
            .map(|(at, soc)| SocPoint { at, soc })
            .collect(),
        backup_hours,
        routine: RoutineInsight {
            nights_with_data: ctx.profile.nights_with_data,
            typical: ctx.profile.hourly.clone(),
            tonight: history::tonight_hourly(&ctx.samples, clock.night()),
            quiet_by: ctx.profile.quiet_by(config.night_start_hour),
        },
        weather: ctx.weather.clone().map(|mut summary| {
            summary.fetched_at = weather_fetched_at.map(|at| at.with_timezone(&Local).naive_local());
            summary
        }),
        outages: ctx.outages.clone(),
        day,
        records: RecordsInfo {
            dir: state.history.root().display().to_string(),
            samples_this_month: state.history.rows_this_month("samples", clock.now.date()),
            decisions_this_month: state.history.rows_this_month("decisions", clock.now.date()),
        },
        grid: Some(reading.grid.clone()),
        smart_load: Some(SmartLoadInsight {
            on: reading.smart_load,
            trigger_amps: config.smart_load_drain_amps,
            trigger_minutes: config.smart_load_drain_minutes,
            drain_a: (window == Window::Night).then(|| night.drain_samples.back().map(|(_, amps)| *amps)).flatten(),
            applied: match memory.window {
                Some(Window::Day) => memory.day.smart_load_applied,
                Some(Window::Night) => night.smart_load_applied,
                None => None,
            },
            released: memory.window == Some(Window::Night) && night.smart_load_released,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::history::HistoryStore;

    mod safety_tests;
    mod timed_tests;

    #[test]
    fn a_battery_check_is_trusted_only_when_the_grid_is_known_and_unchanged() {
        assert!(grid_steady(Some(true), Some(true)) && grid_steady(Some(false), Some(false)));
        assert!(!grid_steady(Some(true), Some(false)) && !grid_steady(Some(false), Some(true)));
        assert!(!grid_steady(None, Some(true)), "unknown before the press");
        assert!(!grid_steady(Some(true), None), "the inverter read failed after it");
        assert!(!grid_steady(None, None));
    }
    use crate::inverter::client::SolarCredentials;
    use crate::inverter::types::{GridBasis, GridStatus};
    use futures_util::future::BoxFuture;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex as StdMutex;

    #[test]
    fn the_grid_top_up_sentence_agrees_with_how_many_loads_it_names() {
        assert_eq!(need_verb("the geyser"), "needs");
        assert_eq!(need_verb("the geyser and the scooter"), "need");
        assert_eq!(need_verb("the geyser, the scooter and the motor"), "need");
    }

    fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 9, day).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    #[test]
    fn failed_reads_retry_soon_then_back_off() {
        let config = AutomationConfig::default();
        let mut memory = EngineMemory::default();
        let waits: Vec<u64> = (0..6).map(|_| read_retry(&mut memory, &config).as_secs()).collect();
        assert_eq!(waits, vec![30, 60, 120, 300, 300, 300]);
    }

    fn clock(now: NaiveDateTime) -> Clock {
        let date = now.date();
        Clock {
            now,
            sunrise_today: date.and_hms_opt(6, 0, 0).unwrap(),
            sunset_today: date.and_hms_opt(18, 0, 0).unwrap(),
            sunrise_tomorrow: date.succ_opt().unwrap().and_hms_opt(6, 0, 0).unwrap(),
            night_start_hour: 21,
            morning_buffer: chrono::Duration::zero(),
        }
    }

    fn ctx(now: NaiveDateTime) -> Context {
        Context::build(clock(now), 31.5, Vec::new(), None, &AutomationConfig::default())
    }

    struct FakeAgent {
        night: StdMutex<VecDeque<Result<agent::NightPlan, String>>>,
        night_calls: AtomicUsize,
        day: StdMutex<VecDeque<Result<agent::DayDecision, String>>>,
        day_calls: AtomicUsize,
        day_inputs: StdMutex<Vec<DayInput>>,
        night_inputs: StdMutex<Vec<NightInput>>,
    }

    impl FakeAgent {
        fn new(night: Vec<Result<agent::NightPlan, String>>) -> Self {
            Self {
                night: StdMutex::new(night.into()),
                night_calls: AtomicUsize::new(0),
                day: StdMutex::new(VecDeque::new()),
                day_calls: AtomicUsize::new(0),
                day_inputs: StdMutex::new(Vec::new()),
                night_inputs: StdMutex::new(Vec::new()),
            }
        }

        fn with_day(day: Vec<Result<agent::DayDecision, String>>) -> Self {
            let agent = Self::new(Vec::new());
            *agent.day.lock().unwrap() = day.into();
            agent
        }
    }

    impl AgentRunner for FakeAgent {
        fn run_sun(&self, _input: SunInput) -> BoxFuture<'_, Result<SunInfo, AgentError>> {
            Box::pin(async { Err(AgentError::Timeout) })
        }

        fn run_night(&self, input: NightInput) -> BoxFuture<'_, Result<agent::NightPlan, AgentError>> {
            self.night_calls.fetch_add(1, Ordering::SeqCst);
            self.night_inputs.lock().unwrap().push(input);
            let next = self.night.lock().unwrap().pop_front().expect("unexpected night call");
            Box::pin(async move { next.map_err(AgentError::ScriptFailed) })
        }

        fn run_day(&self, input: DayInput) -> BoxFuture<'_, Result<agent::DayDecision, AgentError>> {
            self.day_calls.fetch_add(1, Ordering::SeqCst);
            self.day_inputs.lock().unwrap().push(input);
            let next = self.day.lock().unwrap().pop_front().expect("unexpected day call");
            Box::pin(async move { next.map_err(AgentError::ScriptFailed) })
        }

        fn run_loads(&self, _input: agent::LoadsAiInput) -> BoxFuture<'_, Result<agent::LoadsDecision, AgentError>> {
            Box::pin(async { Err(AgentError::ScriptFailed("no loads agent in tests".into())) })
        }
    }

    fn day_decision(mode: &str, recheck: f64) -> Result<agent::DayDecision, String> {
        Ok(agent::DayDecision {
            mode: mode.into(),
            recheck_minutes: recheck,
            confidence: 0.8,
            reason: format!("the AI chose {mode}"),
            model: Some("llama-test".into()),
        })
    }

    #[derive(Default)]
    struct FakeNotifier {
        sent: StdMutex<Vec<String>>,
        importance: StdMutex<Vec<Importance>>,
    }

    impl NotificationSink for FakeNotifier {
        fn send(&self, importance: Importance, _title: &str, body: &str) {
            self.sent.lock().unwrap().push(body.to_string());
            self.importance.lock().unwrap().push(importance);
        }
    }

    struct Harness {
        state: AutomationState,
        client: SolarClient,
        notifier: FakeNotifier,
        config: AutomationConfig,
        dir: std::path::PathBuf,
    }

    impl Harness {
        fn new(dry_run: bool) -> Self {
            let config = AutomationConfig {
                enabled: true,
                dry_run,
                ..AutomationConfig::default()
            };
            let dir = std::env::temp_dir().join(format!("solar-hub-runner-{}", uuid::Uuid::new_v4()));
            Self {
                state: AutomationState::new(config.clone(), HistoryStore::new(dir.clone()), crate::automation::SavedDays::default()),
                client: SolarClient::new(SolarCredentials::default()),
                notifier: FakeNotifier::default(),
                config,
                dir,
            }
        }

        fn engine<'a>(&'a self, agent: &'a dyn AgentRunner) -> Engine<'a> {
            Engine {
                state: &self.state,
                client: &self.client,
                modes: &self.client,
                notifier: &self.notifier,
                agent,
                config: &self.config,
            }
        }

        fn decisions(&self) -> Vec<DecisionRow> {
            self.state.history.recent_decisions(at(26, 0, 0).date(), 50)
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_mode_the_app_tried_to_write_is_its_own_when_it_shows_up_late() {
        let harness = Harness::new(false);
        let agent = FakeAgent::new(Vec::new());
        let engine = harness.engine(&agent);
        let (mut written, mut effective) = (Some(SBG_MODE), Some(SBG_MODE));
        *harness.state.failed_mode_write.lock().unwrap() = Some((SOLAR_MODE, Instant::now()));
        adopt_late_write(&engine, &mut written, &mut effective, &reading(50.0, SOLAR_MODE, 200.0));
        assert_eq!((written, effective), (Some(SOLAR_MODE), Some(SOLAR_MODE)));
        assert!(!guardrails::user_took_over(Some(SOLAR_MODE), written, false));

        let (mut written, mut effective) = (Some(SBG_MODE), Some(SBG_MODE));
        adopt_late_write(&engine, &mut written, &mut effective, &reading(50.0, SOLAR_MODE, 200.0));
        assert_eq!(written, Some(SBG_MODE), "with no failed write, a different mode is still the family's");
    }

    fn reading(soc: f64, mode: u32, load_w: f64) -> EngineReading {
        EngineReading {
            soc: Some(soc),
            discharge_a: 0.0,
            charge_a: None,
            battery_a: Some(0.0),
            usable_capacity_ah: 50.0,
            rated_capacity_ah: 100.0,
            pv_w: Some(0.0),
            load_w: Some(load_w),
            batt_v: Some(51.2),
            grid: GridStatus {
                on: Some(true),
                basis: GridBasis::AcInput,
                voltage: Some(230.0),
                power_w: None,
            },
            mode: Some(mode),
            smart_load: Some(false),
            max_charge_a: Some(45.0),
            charger_priority: Some(0),
            utility_charge_a: Some(20.0),
            source: "bms",
            nominal_v: 25.6,
            estimates_draw: false,
        }
    }

    fn plan(mode: &str, reserve: f64, recheck: f64) -> Result<agent::NightPlan, String> {
        Ok(agent::NightPlan {
            mode: mode.into(),
            reserve_soc: reserve,
            recheck_minutes: recheck,
            confidence: 0.8,
            reason: format!("{mode} until {reserve}"),
            grid_charge: None,
            model: Some("gemini-3.5-flash-lite".into()),
        })
    }

    fn night_memory() -> EngineMemory {
        EngineMemory {
            window: Some(Window::Night),
            ..EngineMemory::default()
        }
    }

    #[tokio::test]
    async fn after_dry_run_is_turned_off_the_night_is_planned_again_and_really_switches() {
        let dry = Harness::new(true);
        let agent = FakeAgent::new(vec![plan("sbg", 41.0, 60.0), plan("sbg", 41.0, 60.0)]);
        let mut memory = night_memory();
        memory.dry_run = Some(true);
        night_tick(&dry.engine(&agent), &mut memory, &reading(80.0, SOLAR_MODE, 400.0), &ctx(at(26, 21, 0))).await;
        assert_eq!(memory.night.effective_mode, Some(SBG_MODE), "dry run only pretends");

        if memory.dry_run.is_some_and(|previous| previous) {
            memory.reset_automation();
            memory.window = Some(Window::Night);
        }
        let live = Harness::new(false);
        night_tick(&live.engine(&agent), &mut memory, &reading(80.0, SOLAR_MODE, 400.0), &ctx(at(26, 21, 20))).await;
        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 2, "the live engine asks again instead of trusting the simulation");
    }

    #[test]
    fn night_plan_starts_at_sunset() {
        assert_eq!(clock(at(26, 17, 0)).window(), Window::Day);
        assert_eq!(clock(at(26, 17, 59)).window(), Window::Day);
        assert_eq!(clock(at(26, 18, 0)).window(), Window::Night, "the evening belongs to the night plan");
        assert_eq!(clock(at(26, 19, 0)).window(), Window::Night);
        assert_eq!(clock(at(26, 21, 0)).window(), Window::Night);
        assert_eq!(clock(at(26, 19, 0)).evening_start(), at(26, 18, 0));
        assert_eq!(clock(at(26, 19, 0)).night_start(), at(26, 21, 0));
        assert_eq!(clock(at(26, 5, 0)).window(), Window::Night);
        assert_eq!(clock(at(26, 6, 0)).window(), Window::Day);
    }

    #[test]
    fn yesterdays_sun_times_just_after_midnight_still_mean_night() {
        let c = Clock::for_today(at(28, 0, 4), at(27, 5, 55), at(27, 17, 55), at(28, 5, 55), 21, 0.0);
        assert_eq!(c.sunrise_today, at(28, 5, 55));
        assert_eq!(c.window(), Window::Night, "this is the bug that kept the inverter in Solar mode all night");
        assert_eq!(c.next_sunrise(), at(28, 5, 55));
        let morning = Clock::for_today(at(28, 7, 0), at(27, 5, 55), at(27, 17, 55), at(28, 5, 55), 21, 0.0);
        assert_eq!(morning.window(), Window::Day);
    }

    #[test]
    fn the_night_plan_runs_until_sunrise_plus_the_buffer() {
        let at_6_02 = Clock::for_today(at(28, 6, 2), at(28, 5, 55), at(28, 17, 54), at(29, 5, 56), 21, 1.0);
        assert_eq!(at_6_02.window(), Window::Night, "6:02 AM is still the night plan, not the day check");
        assert_eq!(at_6_02.next_sunrise(), at(28, 5, 55));
        assert_eq!(at_6_02.night(), at(27, 0, 0).date());
        assert_eq!(at_6_02.next_solar_day(), at(28, 0, 0).date());
        let at_7 = Clock::for_today(at(28, 7, 0), at(28, 5, 55), at(28, 17, 54), at(29, 5, 56), 21, 1.0);
        assert_eq!(at_7.window(), Window::Day);
        assert_eq!(at_7.next_solar_day(), at(29, 0, 0).date());
    }

    #[test]
    fn before_sunrise_the_coming_solar_day_is_today() {
        let dawn = clock(at(28, 5, 52));
        assert_eq!(relative_day(dawn.next_solar_day(), dawn.now.date()), "today");
        let evening = clock(at(27, 22, 0));
        assert_eq!(relative_day(evening.next_solar_day(), evening.now.date()), "tomorrow");
    }

    #[test]
    fn night_after_midnight_belongs_to_the_previous_evening() {
        let c = clock(at(27, 2, 0));
        assert_eq!(c.night(), at(26, 0, 0).date());
        assert_eq!(c.night_start(), at(26, 21, 0));
        assert_eq!(c.next_solar_day(), at(27, 0, 0).date());
    }

    #[tokio::test]
    async fn deciding_goes_on_battery_with_a_reserve_and_verifies() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![plan("sbg", 35.0, 60.0)]);
        let mut memory = night_memory();
        night_tick(&h.engine(&agent), &mut memory, &reading(70.0, SOLAR_MODE, 600.0), &ctx(at(26, 21, 5))).await;

        assert_eq!(memory.night.phase, NightPhase::Verifying);
        assert_eq!(memory.night.effective_mode, Some(SBG_MODE));
        assert_eq!(memory.night.plan.as_ref().unwrap().reserve_soc, 35.0);
        assert_eq!(memory.night.sim_soc, Some(70.0));
        assert_eq!(h.state.status().await.phase, Phase::NightVerifying);
        let rows = h.decisions();
        assert_eq!((rows[0].mode.as_str(), rows[0].applied), ("sbg", true));
        assert_eq!(rows[0].model.as_deref(), Some("gemini-3.5-flash-lite"));
        assert_eq!(h.state.status().await.ai_model.as_deref(), Some("gemini-3.5-flash-lite"));
    }

    #[tokio::test]
    async fn solar_decision_waits_for_the_agents_recheck_time() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![plan("solar", 40.0, 60.0)]);
        let mut memory = night_memory();
        let engine = h.engine(&agent);
        night_tick(&engine, &mut memory, &reading(45.0, SOLAR_MODE, 600.0), &ctx(at(26, 21, 5))).await;
        night_tick(&engine, &mut memory, &reading(45.0, SOLAR_MODE, 600.0), &ctx(at(26, 21, 40))).await;

        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 1);
        assert_eq!(memory.night.phase, NightPhase::Deciding);
        assert_eq!(memory.night.next_check_at, Some(at(26, 22, 5)));
    }

    #[tokio::test]
    async fn a_battery_at_the_floor_does_not_ask_the_agent() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = night_memory();
        memory.night.effective_mode = Some(SOLAR_MODE);
        night_tick(&h.engine(&agent), &mut memory, &reading(22.0, SOLAR_MODE, 300.0), &ctx(at(27, 3, 0))).await;

        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 0);
        assert_eq!(memory.night.phase, NightPhase::Deciding);
    }

    #[tokio::test]
    async fn reserve_is_clamped_to_the_floor() {
        let config = AutomationConfig::default();
        let clamped = clamp_night_plan(plan("sbg", 5.0, 500.0).unwrap(), config.min_soc_percent);
        assert_eq!(clamped.reserve_soc, config.min_soc_percent);
        assert_eq!(clamped.recheck_minutes, 120);
    }

    #[tokio::test]
    async fn verifying_confirms_and_stays_on_battery() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![plan("sbg", 30.0, 90.0)]);
        let mut memory = night_memory();
        memory.night.phase = NightPhase::Verifying;
        memory.night.effective_mode = Some(SBG_MODE);
        memory.night.verify_started_at = Some(at(26, 21, 0));
        memory.night.verify_samples = vec![10.0; 4];
        night_tick(&h.engine(&agent), &mut memory, &reading(70.0, SOLAR_MODE, 500.0), &ctx(at(26, 21, 10))).await;

        assert_eq!(memory.night.phase, NightPhase::OnBattery);
        assert_eq!(memory.night.next_check_at, Some(at(26, 22, 40)));
        assert_eq!(h.state.status().await.phase, Phase::NightOnBattery);
    }

    #[tokio::test]
    async fn verifying_can_change_its_mind_and_revert() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![plan("solar", 50.0, 30.0)]);
        let mut memory = night_memory();
        memory.night.phase = NightPhase::Verifying;
        memory.night.effective_mode = Some(SBG_MODE);
        memory.night.verify_started_at = Some(at(26, 21, 0));
        memory.night.verify_samples = vec![30.0; 4];
        night_tick(&h.engine(&agent), &mut memory, &reading(70.0, SOLAR_MODE, 1500.0), &ctx(at(26, 21, 10))).await;

        assert_eq!(memory.night.phase, NightPhase::Deciding);
        assert_eq!(memory.night.effective_mode, Some(SOLAR_MODE));
    }

    #[tokio::test]
    async fn reaching_the_reserve_switches_to_solar_for_the_rest_of_the_night() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = night_memory();
        memory.night.phase = NightPhase::OnBattery;
        memory.night.effective_mode = Some(SBG_MODE);
        memory.night.sim_soc = Some(39.0);
        memory.night.sim_updated_at = Some(at(27, 3, 0));
        memory.night.plan = Some(ActivePlan { reserve_soc: 40.0, reason: "test".into() });
        memory.night.next_check_at = Some(at(27, 4, 0));
        night_tick(&h.engine(&agent), &mut memory, &reading(80.0, SBG_MODE, 300.0), &ctx(at(27, 3, 0))).await;

        assert_eq!(memory.night.phase, NightPhase::ReserveKept);
        assert_eq!(memory.night.effective_mode, Some(SOLAR_MODE));
        assert_eq!(h.state.status().await.phase, Phase::NightReserve);
        assert!(h.notifier.sent.lock().unwrap()[0].contains("reserve"));
    }

    #[tokio::test]
    async fn battery_stops_early_enough_for_the_standby_drain_to_end_at_the_floor() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = night_memory();
        memory.night.phase = NightPhase::OnBattery;
        memory.night.effective_mode = Some(SBG_MODE);
        memory.night.sim_soc = Some(23.0);
        memory.night.sim_updated_at = Some(at(27, 3, 0));
        memory.night.plan = Some(ActivePlan { reserve_soc: 20.0, reason: "test".into() });
        memory.night.next_check_at = Some(at(27, 4, 0));
        night_tick(&h.engine(&agent), &mut memory, &reading(80.0, SBG_MODE, 300.0), &ctx(at(27, 3, 0))).await;

        assert_eq!(memory.night.phase, NightPhase::ReserveKept, "3 h to sunrise at 1 A on 100 Ah needs 23%");
        assert_eq!(memory.night.effective_mode, Some(SOLAR_MODE));
        assert_eq!(h.decisions()[0].reserve_soc, Some(23.0));
    }

    #[tokio::test]
    async fn agent_reserve_is_raised_to_cover_the_standby_drain() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![plan("sbg", 20.0, 60.0)]);
        let mut memory = night_memory();
        night_tick(&h.engine(&agent), &mut memory, &reading(70.0, SOLAR_MODE, 600.0), &ctx(at(27, 0, 0))).await;

        assert_eq!(memory.night.plan.as_ref().unwrap().reserve_soc, 26.0);
    }

    #[tokio::test]
    async fn dry_run_revert_is_not_undone_by_the_physical_inverter_still_on_sbg() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = night_memory();
        memory.night.effective_mode = Some(SOLAR_MODE);
        memory.night.next_check_at = Some(at(26, 23, 0));
        night_tick(&h.engine(&agent), &mut memory, &reading(70.0, SBG_MODE, 600.0), &ctx(at(26, 22, 0))).await;

        assert_eq!(memory.night.phase, NightPhase::Deciding, "must not jump back into verifying");
        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn simulated_soc_drains_while_dry_run_is_on_battery() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = night_memory();
        memory.night.phase = NightPhase::OnBattery;
        memory.night.effective_mode = Some(SBG_MODE);
        memory.night.sim_soc = Some(60.0);
        memory.night.sim_updated_at = Some(at(26, 22, 0));
        memory.night.plan = Some(ActivePlan { reserve_soc: 30.0, reason: "test".into() });
        memory.night.next_check_at = Some(at(27, 1, 0));
        night_tick(&h.engine(&agent), &mut memory, &reading(90.0, SOLAR_MODE, 512.0 * 0.9), &ctx(at(26, 23, 0))).await;

        let drained = 60.0 - memory.night.sim_soc.unwrap();
        assert!((drained - 10.0).abs() < 1e-6, "512 W·0.9 / 51.2 V / 0.9 = 10 A = 10%/h, drained {drained}");
        assert_eq!(memory.night.phase, NightPhase::OnBattery);
    }

    fn without_bms(mode: u32, load_w: f64) -> EngineReading {
        EngineReading { soc: None, battery_a: None, source: "inverter", ..reading(0.0, mode, load_w) }
    }

    #[test]
    fn estimate_carries_the_last_bms_soc_through_a_dropout() {
        let context = ctx(at(27, 1, 0));
        let mut night = NightMemory::default();
        update_est_soc(&mut night, &reading(33.0, SBG_MODE, 460.8), &context, at(27, 0, 0));
        update_est_soc(&mut night, &without_bms(SBG_MODE, 460.8), &context, at(27, 1, 0));
        assert!((night.est_soc.unwrap() - 22.0).abs() < 1e-6, "10 A from the load × 1.1 = 11%/h");

        update_est_soc(&mut night, &without_bms(SOLAR_MODE, 460.8), &context, at(27, 2, 0));
        assert!((night.est_soc.unwrap() - 21.0).abs() < 1e-6, "Solar mode only loses the 1 A standby draw");
        assert_eq!(night_soc(&night, &without_bms(SOLAR_MODE, 460.8), false), Some(night.est_soc.unwrap()));

        update_est_soc(&mut night, &reading(25.0, SOLAR_MODE, 460.8), &context, at(27, 3, 0));
        assert_eq!(night.est_soc, Some(25.0), "a BMS reading replaces the estimate");
    }

    #[tokio::test]
    async fn an_estimated_soc_never_starts_the_battery() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![plan("sbg", 30.0, 60.0)]);
        let mut memory = night_memory();
        memory.night.effective_mode = Some(SOLAR_MODE);
        memory.night.est_soc = Some(90.0);
        memory.night.est_updated_at = Some(at(26, 22, 0));
        night_tick(&h.engine(&agent), &mut memory, &without_bms(SOLAR_MODE, 300.0), &ctx(at(26, 22, 5))).await;

        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 0);
        assert_eq!(memory.night.phase, NightPhase::Deciding);
        assert!(h.notifier.sent.lock().unwrap()[0].contains("Battery monitor disconnected"));
        assert_eq!(h.notifier.importance.lock().unwrap()[0], Importance::Alert, "a failure needs attention");
    }

    #[tokio::test]
    async fn repeated_ai_failures_on_battery_revert_to_solar() {
        let h = Harness::new(true);
        let failures = (0..3).map(|_| Err("down".to_string())).collect();
        let agent = FakeAgent::new(failures);
        let mut memory = night_memory();
        memory.night.phase = NightPhase::OnBattery;
        memory.night.effective_mode = Some(SBG_MODE);
        memory.night.sim_soc = Some(70.0);
        memory.night.plan = Some(ActivePlan { reserve_soc: 30.0, reason: "test".into() });
        let engine = h.engine(&agent);
        for minute in [0, 20, 40] {
            memory.night.next_check_at = None;
            night_tick(&engine, &mut memory, &reading(70.0, SOLAR_MODE, 300.0), &ctx(at(26, 23, minute))).await;
        }
        assert_eq!(memory.night.phase, NightPhase::Deciding);
        assert_eq!(memory.night.effective_mode, Some(SOLAR_MODE));
    }

    #[tokio::test]
    async fn floor_breach_pauses_for_the_rest_of_the_night() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = night_memory();
        night_tick(&h.engine(&agent), &mut memory, &reading(15.0, SOLAR_MODE, 300.0), &ctx(at(26, 22, 0))).await;
        assert_eq!(memory.night.phase, NightPhase::Paused);
    }

    #[tokio::test]
    async fn user_takeover_keeps_their_mode_then_decides_again() {
        let h = Harness::new(false);
        let agent = FakeAgent::new(vec![plan("solar", 30.0, 60.0)]);
        let mut memory = night_memory();
        memory.night.last_written_mode = Some(SBG_MODE);
        let engine = h.engine(&agent);
        night_tick(&engine, &mut memory, &reading(80.0, SOLAR_MODE, 300.0), &ctx(at(26, 22, 0))).await;
        assert_eq!(memory.night.phase, NightPhase::UserHold);
        assert_eq!(memory.night.last_written_mode, Some(SOLAR_MODE));
        assert_eq!(memory.night.next_check_at, Some(at(26, 22, 10)));

        night_tick(&engine, &mut memory, &reading(80.0, SOLAR_MODE, 300.0), &ctx(at(26, 22, 5))).await;
        assert_eq!(memory.night.phase, NightPhase::UserHold);

        night_tick(&engine, &mut memory, &reading(80.0, SOLAR_MODE, 300.0), &ctx(at(26, 22, 10))).await;
        assert_eq!(memory.night.user_hold_until, None);
        assert_ne!(memory.night.phase, NightPhase::UserHold);
        assert_ne!(memory.night.phase, NightPhase::Paused);
    }

    #[tokio::test]
    async fn engagement_cap_pauses_deciding() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![plan("sbg", 30.0, 60.0)]);
        let mut memory = night_memory();
        memory.night.engagements = guardrails::MAX_ENGAGEMENTS_PER_NIGHT;
        night_tick(&h.engine(&agent), &mut memory, &reading(80.0, SOLAR_MODE, 300.0), &ctx(at(26, 22, 0))).await;
        assert_eq!(memory.night.phase, NightPhase::Paused);
    }

    #[test]
    fn the_evening_hold_writes_solar_only_when_it_has_to() {
        let minutes = |minutes: u64| Some(Duration::from_secs(minutes * 60));
        assert_eq!(hold_action(false, false, Some(true), Some(SBG_MODE), None), HoldAction::Idle);
        assert_eq!(hold_action(false, true, Some(true), Some(SBG_MODE), None), HoldAction::WriteSolar);
        assert_eq!(hold_action(true, true, Some(true), Some(SBG_MODE), minutes(1)), HoldAction::Keep, "a mode reading lags the write");
        assert_eq!(hold_action(true, true, Some(true), Some(SBG_MODE), minutes(4)), HoldAction::WriteSolar, "a write that didn't take is tried again");
        assert_eq!(hold_action(true, true, Some(true), Some(SOLAR_MODE), None), HoldAction::Keep);
        assert_eq!(hold_action(true, true, Some(false), Some(SBG_MODE), None), HoldAction::Keep, "with the grid off the mode doesn't matter");
        assert_eq!(hold_action(true, false, Some(true), Some(SOLAR_MODE), None), HoldAction::Release);
    }

    #[tokio::test]
    async fn the_evening_run_switches_sbg_to_solar_skips_the_night_plan_and_hands_the_night_back() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![plan("solar", 40.0, 60.0)]);
        let mut memory = night_memory();
        memory.night.effective_mode = Some(SBG_MODE);
        memory.night.phase = NightPhase::OnBattery;
        memory.night.engagements = 1;
        memory.loads.want_evening_solar(at(26, 21, 31));
        let engine = h.engine(&agent);

        night_tick(&engine, &mut memory, &reading(80.0, SBG_MODE, 300.0), &ctx(at(26, 21, 31))).await;
        assert_eq!(memory.night.effective_mode, Some(SOLAR_MODE));
        assert!(memory.night.geyser_hold && memory.night.held_from_sbg);
        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 0, "the night plan stays out of the way");
        let written = memory.night.geyser_write_at;

        night_tick(&engine, &mut memory, &reading(80.0, SBG_MODE, 300.0), &ctx(at(26, 21, 32))).await;
        assert_eq!(memory.night.geyser_write_at, written, "no second write while the reading lags");

        night_tick(&engine, &mut memory, &reading(80.0, SOLAR_MODE, 300.0), &ctx(at(26, 22, 50))).await;
        assert!(!memory.night.geyser_hold);
        assert_eq!(memory.night.engagements, 0, "the interrupted SBG plan doesn't count against the night's cap");
        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 1, "the night engine decides the mode again");
    }

    fn day_memory(effective: u32) -> EngineMemory {
        EngineMemory {
            window: Some(Window::Day),
            day: DayMemory {
                effective_mode: Some(effective),
                ..DayMemory::default()
            },
            ..EngineMemory::default()
        }
    }

    fn dry_run_solar_reading(soc: f64, load_w: f64, pv_w: f64) -> EngineReading {
        EngineReading {
            battery_a: Some(-0.7),
            pv_w: Some(pv_w),
            ..reading(soc, SOLAR_MODE, load_w)
        }
    }

    #[tokio::test]
    async fn near_sunset_with_no_sun_goes_to_grid_without_asking() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = day_memory(SBG_MODE);
        day_tick(&h.engine(&agent), &mut memory, &dry_run_solar_reading(97.0, 101.0, 14.0), &ctx(at(26, 17, 43))).await;
        assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE));
    }

    fn sbg_reading(soc: f64, load_w: f64, pv_w: f64, battery_a: f64) -> EngineReading {
        EngineReading {
            battery_a: Some(battery_a),
            pv_w: Some(pv_w),
            ..reading(soc, SBG_MODE, load_w)
        }
    }

    #[tokio::test]
    async fn a_short_drain_while_the_panels_ramp_up_keeps_sbg() {
        let h = Harness::new(false);
        let agent = FakeAgent::new(vec![]);
        let mut memory = day_memory(SBG_MODE);
        let engine = h.engine(&agent);
        day_tick(&engine, &mut memory, &sbg_reading(100.0, 1500.0, 900.0, -12.0), &ctx(at(26, 12, 29))).await;
        day_tick(&engine, &mut memory, &sbg_reading(100.0, 1500.0, 1400.0, -2.0), &ctx(at(26, 12, 44))).await;
        assert_eq!(memory.day.effective_mode, Some(SBG_MODE));
        assert!(h.decisions().is_empty(), "no switch, no decision");
    }

    #[tokio::test]
    async fn a_full_battery_with_throttled_panels_is_not_no_sun() {
        let h = Harness::new(false);
        let agent = FakeAgent::new(vec![]);
        let mut memory = day_memory(SBG_MODE);
        let engine = h.engine(&agent);
        for now in [at(26, 12, 0), at(26, 12, 30), at(26, 13, 0)] {
            day_tick(&engine, &mut memory, &sbg_reading(100.0, 110.0, 120.0, 0.0), &ctx(now)).await;
        }
        assert_eq!(memory.day.effective_mode, Some(SBG_MODE));
    }

    fn low_solar_alerts(h: &Harness) -> usize {
        h.notifier.sent.lock().unwrap().iter().filter(|body| body.starts_with("Solar is only making")).count()
    }

    fn failing_day_agent() -> FakeAgent {
        FakeAgent::with_day((0..20).map(|_| Err("down".into())).collect())
    }

    #[tokio::test]
    async fn no_sun_on_sbg_with_the_battery_draining_for_30_minutes_alerts_once() {
        let h = Harness::new(true);
        let agent = failing_day_agent();
        let mut memory = day_memory(SBG_MODE);
        let engine = h.engine(&agent);
        let dark = sbg_reading(70.0, 500.0, 60.0, -10.0);
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 0))).await;
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 20))).await;
        assert_eq!(low_solar_alerts(&h), 0);
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 30))).await;
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 35))).await;
        assert_eq!(low_solar_alerts(&h), 1);
    }

    #[tokio::test]
    async fn a_break_in_the_drain_restarts_the_low_solar_wait() {
        let h = Harness::new(true);
        let agent = failing_day_agent();
        let mut memory = day_memory(SBG_MODE);
        let engine = h.engine(&agent);
        let dark = sbg_reading(70.0, 500.0, 60.0, -10.0);
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 0))).await;
        day_tick(&engine, &mut memory, &sbg_reading(70.0, 50.0, 60.0, 0.0), &ctx(at(26, 11, 20))).await;
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 25))).await;
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 40))).await;
        assert_eq!(low_solar_alerts(&h), 0);
    }

    #[tokio::test]
    async fn low_solar_alert_re_arms_once_the_sun_is_back() {
        let h = Harness::new(true);
        let agent = failing_day_agent();
        let mut memory = day_memory(SBG_MODE);
        let engine = h.engine(&agent);
        let dark = sbg_reading(70.0, 500.0, 60.0, -10.0);
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 0))).await;
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 30))).await;
        day_tick(&engine, &mut memory, &sbg_reading(70.0, 500.0, 800.0, 5.0), &ctx(at(26, 12, 0))).await;
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 13, 0))).await;
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 13, 30))).await;
        assert_eq!(low_solar_alerts(&h), 2);
    }

    #[tokio::test]
    async fn low_solar_on_solar_mode_never_alerts() {
        let h = Harness::new(true);
        let agent = failing_day_agent();
        let mut memory = day_memory(SOLAR_MODE);
        let engine = h.engine(&agent);
        let dark = EngineReading { battery_a: Some(-10.0), pv_w: Some(60.0), ..reading(70.0, SOLAR_MODE, 500.0) };
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 0))).await;
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 45))).await;
        assert_eq!(low_solar_alerts(&h), 0);
    }

    #[tokio::test]
    async fn cloudy_but_some_sun_keeps_sbg_even_while_draining() {
        let h = Harness::new(false);
        let agent = FakeAgent::new(vec![]);
        let mut memory = day_memory(SBG_MODE);
        let engine = h.engine(&agent);
        for hour in [11, 12, 13] {
            day_tick(&engine, &mut memory, &sbg_reading(70.0, 700.0, 250.0, -18.0), &with_forecast(at(26, hour, 0), 500.0)).await;
        }
        assert_eq!(memory.day.effective_mode, Some(SBG_MODE));
    }

    #[tokio::test]
    async fn when_the_agent_fails_no_sun_for_45_minutes_goes_to_solar_and_the_sun_brings_sbg_back() {
        let h = Harness::new(true);
        let agent = FakeAgent::with_day(vec![Err("down".into()), Err("down".into())]);
        let mut memory = day_memory(SBG_MODE);
        let engine = h.engine(&agent);
        let dark = sbg_reading(70.0, 500.0, 60.0, -18.0);
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 0))).await;
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 30))).await;
        assert_eq!(memory.day.effective_mode, Some(SBG_MODE), "30 minutes isn't long enough");
        assert_eq!(memory.day.next_check_at, Some(at(26, 11, 45)));
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 45))).await;
        assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE));

        let bright = EngineReading { pv_w: Some(800.0), ..reading(65.0, SOLAR_MODE, 500.0) };
        day_tick(&engine, &mut memory, &bright, &ctx(at(26, 12, 30))).await;
        assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE), "the sun has to hold for 15 minutes");
        day_tick(&engine, &mut memory, &bright, &ctx(at(26, 12, 45))).await;
        assert_eq!(memory.day.effective_mode, Some(SBG_MODE));
        let modes: Vec<String> = h.decisions().into_iter().map(|row| row.mode).collect();
        assert_eq!(modes, vec!["sbg", "solar"], "newest first");
    }

    fn with_forecast(now: NaiveDateTime, radiation_w_m2: f64) -> Context {
        let mut context = ctx(now);
        let hourly = (0..24)
            .map(|hour| weather::HourWeather {
                at: now.date().and_hms_opt(0, 0, 0).unwrap() + chrono::Duration::hours(hour + 1),
                temp_c: None,
                cloud_pct: None,
                radiation_w_m2: Some(radiation_w_m2),
            })
            .collect();
        context.forecast = Some(Forecast { hourly, daily: Vec::new(), ..Forecast::default() });
        context
    }

    #[test]
    fn the_forecast_sets_how_long_a_dim_sky_must_last() {
        assert_eq!(sun_outlook(&with_forecast(at(26, 11, 0), 90.0)), Some(Outlook::Dark));
        assert_eq!(sun_outlook(&with_forecast(at(26, 11, 0), 600.0)), Some(Outlook::Sunny));
        assert_eq!(sun_outlook(&ctx(at(26, 11, 0))), None);
        assert_eq!(day_switch_after(Sky::Dark, Some(Outlook::Dark)), Some(15));
        assert_eq!(day_switch_after(Sky::Dark, Some(Outlook::Sunny)), Some(90));
        assert_eq!(day_switch_after(Sky::Dark, None), Some(45));
        assert_eq!(day_switch_after(Sky::Grey, Some(Outlook::Dark)), Some(45));
        assert_eq!(day_switch_after(Sky::Grey, Some(Outlook::Mixed)), None);
    }

    #[tokio::test]
    async fn a_dark_forecast_switches_after_15_minutes() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = day_memory(SBG_MODE);
        let engine = h.engine(&agent);
        let dark = sbg_reading(70.0, 500.0, 60.0, -18.0);
        day_tick(&engine, &mut memory, &dark, &with_forecast(at(26, 11, 0), 80.0)).await;
        assert_eq!(memory.day.next_check_at, Some(at(26, 11, 15)));
        day_tick(&engine, &mut memory, &dark, &with_forecast(at(26, 11, 15), 80.0)).await;
        assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE));
    }

    #[tokio::test]
    async fn a_grey_day_that_stays_grey_goes_to_solar_but_not_when_sun_is_forecast() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let engine = h.engine(&agent);
        let grey = sbg_reading(70.0, 700.0, 220.0, -18.0);
        let mut sunny_later = day_memory(SBG_MODE);
        for now in [at(26, 11, 0), at(26, 11, 45), at(26, 12, 30)] {
            day_tick(&engine, &mut sunny_later, &grey, &with_forecast(now, 500.0)).await;
        }
        assert_eq!(sunny_later.day.effective_mode, Some(SBG_MODE));
        let mut stays_grey = day_memory(SBG_MODE);
        day_tick(&engine, &mut stays_grey, &grey, &with_forecast(at(26, 11, 0), 120.0)).await;
        day_tick(&engine, &mut stays_grey, &grey, &with_forecast(at(26, 11, 45), 120.0)).await;
        assert_eq!(stays_grey.day.effective_mode, Some(SOLAR_MODE));
    }

    fn with_sun_curve(now: NaiveDateTime, watts: impl Fn(u32) -> f64) -> Context {
        let mut context = ctx(now);
        let midnight = now.date().and_hms_opt(0, 0, 0).unwrap();
        context.today_pv = (0..96)
            .map(|step| {
                let at = midnight + chrono::Duration::minutes(step * 15);
                solar::PvPoint { at, watts: watts(at.hour()) }
            })
            .collect();
        context
    }

    fn budget_harness() -> Harness {
        let mut h = Harness::new(true);
        h.config.pv_array_watts = 3000.0;
        h
    }

    #[test]
    fn the_battery_may_lend_what_the_sun_left_can_put_back() {
        let config = AutomationConfig { pv_array_watts: 3000.0, ..AutomationConfig::default() };
        let grey = sbg_reading(85.0, 400.0, 180.0, -5.0);
        let sunny_later = with_sun_curve(at(26, 11, 0), |hour| if (12..15).contains(&hour) { 1400.0 } else { 150.0 });
        let lend = lend_budget(&sunny_later, &grey, &config).unwrap();
        assert!(lend > 5.0, "{lend}");
        let dull = with_sun_curve(at(26, 14, 30), |_| 250.0);
        assert!(lend_budget(&dull, &grey, &config).unwrap() < 0.0);
        assert_eq!(lend_budget(&ctx(at(26, 14, 30)), &grey, &config), None);
    }

    #[tokio::test]
    async fn a_cloudy_afternoon_the_sun_cant_refill_goes_to_solar_at_once() {
        let h = budget_harness();
        let agent = failing_day_agent();
        let engine = h.engine(&agent);
        let mut memory = day_memory(SBG_MODE);
        let grey = sbg_reading(85.0, 400.0, 180.0, -5.0);
        day_tick(&engine, &mut memory, &grey, &with_sun_curve(at(26, 14, 30), |_| 250.0)).await;
        assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE));
    }

    #[tokio::test]
    async fn a_cloudy_morning_lends_until_the_afternoon_sun_cant_refill_more() {
        let h = budget_harness();
        let agent = failing_day_agent();
        let engine = h.engine(&agent);
        let mut memory = day_memory(SBG_MODE);
        let sunny_later = |hour: u32| if (12..15).contains(&hour) { 1400.0 } else { 150.0 };
        let grey = sbg_reading(85.0, 400.0, 180.0, -5.0);
        day_tick(&engine, &mut memory, &grey, &with_sun_curve(at(26, 10, 0), sunny_later)).await;
        assert_eq!(memory.day.effective_mode, Some(SBG_MODE), "the afternoon sun refills what it lends");

        let drained = sbg_reading(40.0, 400.0, 180.0, -5.0);
        day_tick(&engine, &mut memory, &drained, &with_sun_curve(at(26, 10, 30), sunny_later)).await;
        assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE), "the afternoon can't refill from 40%");
    }

    #[tokio::test]
    async fn solar_goes_back_to_sbg_only_with_room_to_lend_for_15_minutes() {
        let h = budget_harness();
        let agent = failing_day_agent();
        let engine = h.engine(&agent);
        let mut memory = day_memory(SOLAR_MODE);
        let on_solar = EngineReading { pv_w: Some(900.0), ..reading(85.0, SOLAR_MODE, 400.0) };
        let thin = |_: u32| 450.0;
        day_tick(&engine, &mut memory, &on_solar, &with_sun_curve(at(26, 15, 0), thin)).await;
        assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE), "too little sun left to lend");

        let sunny = |hour: u32| if hour < 15 { 1400.0 } else { 300.0 };
        day_tick(&engine, &mut memory, &on_solar, &with_sun_curve(at(26, 11, 0), sunny)).await;
        assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE));
        assert_eq!(memory.day.next_check_at, Some(at(26, 11, 15)));
        day_tick(&engine, &mut memory, &on_solar, &with_sun_curve(at(26, 11, 15), sunny)).await;
        assert_eq!(memory.day.effective_mode, Some(SBG_MODE));
    }

    #[test]
    fn one_bright_reading_doesnt_count_as_the_sun_coming_back() {
        let now = at(26, 14, 30);
        let mut dim = ctx(now);
        dim.samples = (1..10)
            .map(|minutes| Sample {
                at: now - chrono::Duration::minutes(minutes),
                soc: Some(85.0),
                load_w: Some(400.0),
                pv_w: Some(120.0),
                battery_a: Some(-6.0),
                battery_v: Some(51.2),
                grid_on: Some(true),
                grid_basis: "ac_input".into(),
                mode: Some("SBG".into()),
                source: "inverter+bms".into(),
            })
            .collect();
        let spike = sbg_reading(85.0, 400.0, 520.0, 1.0);
        assert_eq!(sky_now(Some(SBG_MODE), &dim, &spike), Some(Sky::Grey));
        assert_eq!(sky_now(Some(SBG_MODE), &ctx(now), &spike), Some(Sky::Sun));
    }

    #[tokio::test]
    async fn a_moment_of_sun_restarts_the_no_sun_wait() {
        let h = Harness::new(false);
        let agent = FakeAgent::with_day(vec![day_decision("sbg", 30.0)]);
        let mut memory = day_memory(SBG_MODE);
        let engine = h.engine(&agent);
        let dark = sbg_reading(70.0, 500.0, 60.0, -18.0);
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 0))).await;
        day_tick(&engine, &mut memory, &sbg_reading(70.0, 500.0, 600.0, 3.0), &ctx(at(26, 11, 30))).await;
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 11, 45))).await;
        day_tick(&engine, &mut memory, &dark, &ctx(at(26, 12, 5))).await;
        assert_eq!(memory.day.effective_mode, Some(SBG_MODE));
        assert_eq!(memory.day.next_check_at, Some(at(26, 12, 35)));
        assert_eq!(agent.day_calls.load(Ordering::SeqCst), 1);
    }

    fn grey() -> EngineReading {
        sbg_reading(70.0, 700.0, 220.0, -18.0)
    }

    #[tokio::test]
    async fn clear_cases_never_call_the_agent() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let engine = h.engine(&agent);
        let mut sunny = day_memory(SBG_MODE);
        for minute in [0, 20, 40] {
            day_tick(&engine, &mut sunny, &sbg_reading(70.0, 500.0, 900.0, 5.0), &ctx(at(26, 11, minute))).await;
        }
        let mut dark_forecast = day_memory(SBG_MODE);
        day_tick(&engine, &mut dark_forecast, &sbg_reading(70.0, 500.0, 60.0, -18.0), &with_forecast(at(26, 11, 0), 80.0)).await;
        day_tick(&engine, &mut dark_forecast, &sbg_reading(70.0, 500.0, 60.0, -18.0), &with_forecast(at(26, 11, 20), 80.0)).await;
        assert_eq!(dark_forecast.day.effective_mode, Some(SOLAR_MODE));
        let mut near_sunset = day_memory(SBG_MODE);
        day_tick(&engine, &mut near_sunset, &dry_run_solar_reading(97.0, 101.0, 14.0), &ctx(at(26, 17, 43))).await;
        assert_eq!(agent.day_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn the_unclear_middle_asks_once_then_only_at_the_recheck_time() {
        let h = Harness::new(true);
        let agent = FakeAgent::with_day(vec![day_decision("sbg", 30.0), day_decision("solar", 30.0)]);
        let engine = h.engine(&agent);
        let mut memory = day_memory(SBG_MODE);
        let mixed = |minute| with_forecast(at(26, 11, minute), 250.0);
        day_tick(&engine, &mut memory, &grey(), &mixed(0)).await;
        assert_eq!(agent.day_calls.load(Ordering::SeqCst), 0, "dim for under 15 minutes");
        day_tick(&engine, &mut memory, &grey(), &mixed(15)).await;
        assert_eq!(agent.day_calls.load(Ordering::SeqCst), 1);
        assert_eq!(memory.day.effective_mode, Some(SBG_MODE));
        assert_eq!(memory.day.next_check_at, Some(at(26, 11, 45)));
        day_tick(&engine, &mut memory, &grey(), &mixed(20)).await;
        day_tick(&engine, &mut memory, &grey(), &mixed(40)).await;
        assert_eq!(agent.day_calls.load(Ordering::SeqCst), 1);
        day_tick(&engine, &mut memory, &grey(), &mixed(45)).await;
        assert_eq!(agent.day_calls.load(Ordering::SeqCst), 2);
        assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE));
        let row = &h.decisions()[0];
        assert_eq!((row.mode.as_str(), row.model.as_deref(), row.applied), ("solar", Some("llama-test"), true));
        assert_eq!(h.state.status().await.ai_model.as_deref(), Some("llama-test"));
    }

    #[tokio::test]
    async fn the_agent_cannot_reverse_a_switch_made_minutes_ago() {
        let h = Harness::new(true);
        let agent = FakeAgent::with_day(vec![day_decision("solar", 15.0), day_decision("solar", 15.0)]);
        let engine = h.engine(&agent);
        let mut memory = day_memory(SBG_MODE);
        memory.day.last_switch_at = Some(at(26, 11, 5));
        memory.day.sky = Some((Sky::Grey, at(26, 11, 0)));
        day_tick(&engine, &mut memory, &grey(), &with_forecast(at(26, 11, 15), 250.0)).await;
        assert_eq!(memory.day.effective_mode, Some(SBG_MODE), "10 minutes after a switch");
        assert_eq!(memory.day.next_check_at, Some(at(26, 11, 35)));
        day_tick(&engine, &mut memory, &grey(), &with_forecast(at(26, 11, 35), 250.0)).await;
        assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE));
    }

    #[tokio::test]
    async fn a_fifth_switch_in_a_day_is_refused() {
        let h = Harness::new(true);
        let agent = FakeAgent::with_day(vec![day_decision("solar", 15.0)]);
        let engine = h.engine(&agent);
        let mut memory = day_memory(SBG_MODE);
        memory.day.switches_today = MAX_DAY_SWITCHES;
        memory.day.last_switch_at = Some(at(26, 8, 0));
        memory.day.sky = Some((Sky::Grey, at(26, 11, 0)));
        day_tick(&engine, &mut memory, &grey(), &with_forecast(at(26, 11, 20), 250.0)).await;
        assert_eq!(memory.day.effective_mode, Some(SBG_MODE));
        assert_eq!(memory.day.switches_today, MAX_DAY_SWITCHES);
    }

    #[tokio::test]
    async fn a_short_drain_in_the_history_never_asks_the_agent() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let engine = h.engine(&agent);
        let mut memory = day_memory(SBG_MODE);
        let drain = sbg_reading(70.0, 1500.0, 200.0, -18.0);
        day_tick(&engine, &mut memory, &drain, &ctx(at(26, 12, 30))).await;
        day_tick(&engine, &mut memory, &sbg_reading(70.0, 1500.0, 1400.0, 2.0), &ctx(at(26, 12, 35))).await;
        day_tick(&engine, &mut memory, &drain, &ctx(at(26, 12, 50))).await;
        assert_eq!(agent.day_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_dim_spell_on_sbg_ticks_every_five_minutes() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let engine = h.engine(&agent);
        let mut memory = day_memory(SBG_MODE);
        let sleep = day_tick(&engine, &mut memory, &grey(), &with_forecast(at(26, 11, 0), 250.0)).await;
        assert_eq!(sleep, DIM_TICK);
        let sunny = day_tick(&engine, &mut memory, &sbg_reading(70.0, 500.0, 900.0, 5.0), &ctx(at(26, 11, 5))).await;
        assert_eq!(sunny, normal_interval(&h.config));
    }

    #[test]
    fn the_day_input_has_the_last_90_minutes_oldest_first_and_todays_switches() {
        let now = at(26, 12, 30);
        let sample = |minute: i64, pv: f64| Sample {
            at: now - chrono::Duration::minutes(minute),
            soc: Some(80.0),
            load_w: Some(600.0),
            pv_w: Some(pv),
            battery_a: Some(-4.0),
            battery_v: Some(52.0),
            grid_on: Some(true),
            grid_basis: String::new(),
            mode: Some("SBG".into()),
            source: "inverter".into(),
        };
        let samples = vec![sample(120, 900.0), sample(85, 800.0), sample(80, 750.0), sample(30, 300.0), sample(26, 250.0), sample(5, 100.0)];
        let mut context = with_forecast(now, 200.0);
        context.samples = samples;
        let decision = |hour: u32, mode: &str, window: &str| DecisionRow {
            at: at(26, hour, 0),
            window: window.into(),
            mode: mode.into(),
            reserve_soc: None,
            recheck_minutes: None,
            confidence: None,
            dry_run: true,
            applied: true,
            reason: format!("{mode} at {hour}"),
            model: None,
        };
        let decisions = vec![decision(10, "solar", "day"), decision(9, "sbg", "day"), decision(3, "solar", "night")];
        let memory = DayMemory { effective_mode: Some(SBG_MODE), switches_today: 2, last_switch_at: Some(at(26, 10, 0)), ..DayMemory::default() };
        let input = build_day_input(&context, &sbg_reading(80.0, 600.0, 100.0, -4.0), &memory, Sky::Dark, 40, &decisions, &AutomationConfig::default());

        assert_eq!(input.last_90_min.len(), 4, "the 120-minute-old sample is out; 30 and 26 minutes ago share a bucket");
        assert!(input.last_90_min.windows(2).all(|pair| pair[0].time < pair[1].time));
        assert_eq!(input.last_90_min[0].pv_w, Some(800.0));
        assert_eq!(input.last_90_min.last().unwrap().pv_w, Some(100.0));
        let switches: Vec<(&str, &str)> = input.today_switches.iter().map(|row| (row.time.as_str(), row.mode.as_str())).collect();
        assert_eq!(switches, vec![("09:00", "sbg"), ("10:00", "solar")]);
        assert_eq!((input.sky.as_str(), input.dim_minutes, input.switches_today, input.minutes_since_last_switch), ("dark", 40, 2, Some(150)));
        assert_eq!(input.forecast.first().map(|row| row.time.as_str()), Some("13:00"));
        assert_eq!(input.forecast.last().map(|row| row.time.as_str()), Some("18:00"));
    }

    #[tokio::test]
    async fn a_low_battery_waits_for_the_usual_night_start_without_asking() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = night_memory();
        night_tick(&h.engine(&agent), &mut memory, &reading(55.0, SOLAR_MODE, 400.0), &ctx(at(26, 18, 30))).await;
        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 0);
        assert_eq!(memory.night.effective_mode, Some(SOLAR_MODE));
        assert_eq!(memory.night.next_check_at, Some(at(26, 21, 0)));
    }

    #[tokio::test]
    async fn a_low_battery_still_on_sbg_at_sunset_goes_to_solar() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = night_memory();
        night_tick(&h.engine(&agent), &mut memory, &reading(50.0, SBG_MODE, 400.0), &ctx(at(26, 18, 5))).await;
        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 0);
        assert_eq!(memory.night.effective_mode, Some(SOLAR_MODE));
        assert_eq!(h.decisions()[0].mode, "solar");
    }

    fn quiet_nights(now: NaiveDateTime) -> Context {
        let mut context = ctx(now);
        context.profile = NightProfile {
            nights_with_data: 3,
            hourly: (0..24).map(|hour| history::HourLoad { hour, load_w: 120.0, nights: 3 }).collect(),
        };
        context
    }

    #[tokio::test]
    async fn a_full_battery_lets_the_agent_start_the_evening_on_battery() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![plan("sbg", 30.0, 45.0)]);
        let mut memory = night_memory();
        night_tick(&h.engine(&agent), &mut memory, &reading(92.0, SOLAR_MODE, 450.0), &quiet_nights(at(26, 18, 40))).await;
        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 1);
        assert_eq!(memory.night.effective_mode, Some(SBG_MODE));
        assert_eq!(memory.night.phase, NightPhase::Verifying);
        assert_eq!(memory.night.on_battery_since, Some(at(26, 18, 40)));
    }

    #[test]
    fn evening_input_says_what_waiting_would_leave_at_sunrise() {
        let config = AutomationConfig::default();
        let mut context = ctx(at(26, 18, 30));
        context.profile = NightProfile {
            nights_with_data: 3,
            hourly: (0..24).map(|hour| history::HourLoad { hour, load_w: 120.0, nights: 3 }).collect(),
        };
        let evening = build_night_input(&context, &reading(95.0, SOLAR_MODE, 450.0), &EngineMemory::default(), &config, 95.0, 9.0, false);
        assert!(evening.before_usual_start);
        assert_eq!(evening.usual_night_start, "21:00");
        let waiting = evening.sunrise_soc_if_waiting.unwrap();
        assert!(waiting > 60.0 && waiting < 95.0, "a quiet night from 21:00 leaves most of it: {waiting}");
        let late = build_night_input(&ctx(at(26, 21, 30)), &reading(95.0, SOLAR_MODE, 450.0), &EngineMemory::default(), &config, 95.0, 9.0, false);
        assert!(!late.before_usual_start);
        assert_eq!(late.sunrise_soc_if_waiting, None);
    }

    #[tokio::test]
    async fn an_early_start_that_saves_nothing_is_overruled() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![plan("sbg", 30.0, 45.0)]);
        let mut memory = night_memory();
        night_tick(&h.engine(&agent), &mut memory, &reading(68.0, SOLAR_MODE, 450.0), &ctx(at(26, 18, 40))).await;
        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 1);
        assert_eq!(memory.night.effective_mode, Some(SOLAR_MODE), "a busy night from 21:00 uses the whole battery anyway");
        assert_eq!(memory.night.next_check_at, Some(at(26, 19, 25)));
        let row = &h.decisions()[0];
        assert_eq!((row.mode.as_str(), row.applied, row.model.clone()), ("solar", false, None));
    }

    #[tokio::test]
    async fn early_evening_waiting_asks_again_at_the_agents_recheck() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![plan("solar", 30.0, 40.0), plan("sbg", 30.0, 60.0)]);
        let mut memory = night_memory();
        let engine = h.engine(&agent);
        night_tick(&engine, &mut memory, &reading(85.0, SOLAR_MODE, 900.0), &quiet_nights(at(26, 18, 30))).await;
        assert_eq!(memory.night.next_check_at, Some(at(26, 19, 10)));
        night_tick(&engine, &mut memory, &reading(85.0, SOLAR_MODE, 500.0), &quiet_nights(at(26, 19, 10))).await;
        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 2);
        assert_eq!(memory.night.effective_mode, Some(SBG_MODE));
    }

    #[test]
    fn trajectory_uses_the_current_load_for_this_hour_then_the_profile() {
        let mut context = ctx(at(26, 21, 0));
        context.profile = NightProfile {
            nights_with_data: 3,
            hourly: (0..24)
                .map(|hour| history::HourLoad { hour, load_w: if hour == 21 || hour == 22 { 900.0 } else { 230.0 }, nights: 3 })
                .collect(),
        };
        let config = AutomationConfig::default();
        let (points, basis) = night_trajectory(&context, &reading(70.0, SOLAR_MODE, 1800.0), &config, at(26, 21, 0), 70.0, Some(1800.0));
        assert_eq!(basis, "history");
        let first_hour_drop = 70.0 - points[1].soc;
        let second_hour_drop = points[1].soc - points[2].soc;
        assert!(first_hour_drop > second_hour_drop * 1.9, "family still awake uses the measured load first");
    }

    fn sbg_drain(amps: f64) -> EngineReading {
        reading(70.0, SBG_MODE, amps * 51.2 * INVERTER_EFFICIENCY)
    }

    fn outage_drain(amps: f64) -> EngineReading {
        let mut outage = EngineReading { battery_a: Some(-amps), ..reading(70.0, SOLAR_MODE, 300.0) };
        outage.grid.on = Some(false);
        outage
    }

    fn on_battery() -> EngineMemory {
        let mut memory = night_memory();
        memory.night.effective_mode = Some(SBG_MODE);
        memory
    }

    async fn drain_minutes(
        engine: &Engine<'_>,
        memory: &mut EngineMemory,
        from: NaiveDateTime,
        amps: &[f64],
        read: fn(f64) -> EngineReading,
    ) -> Option<Duration> {
        let mut cap = None;
        for (minute, amps) in amps.iter().enumerate() {
            cap = apply_smart_load(engine, memory, &read(*amps), &ctx(from + chrono::Duration::minutes(minute as i64))).await;
        }
        cap
    }

    #[tokio::test]
    async fn a_light_winter_night_on_battery_never_turns_smart_load_on() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = on_battery();
        let cap = drain_minutes(&h.engine(&agent), &mut memory, at(26, 21, 0), &[12.0; 60], sbg_drain).await;
        assert_eq!(memory.night.smart_load_applied, None);
        assert!(h.notifier.sent.lock().unwrap().is_empty());
        assert_eq!(cap, Some(SMART_LOAD_POLL), "keeps watching the drain while the battery carries the house");
    }

    #[tokio::test]
    async fn ten_minutes_of_heavy_drain_turns_smart_load_on_and_it_stays_on() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let engine = h.engine(&agent);
        let mut memory = on_battery();
        drain_minutes(&engine, &mut memory, at(26, 21, 0), &[30.0; 10], sbg_drain).await;
        assert_eq!(memory.night.smart_load_applied, None, "not before the full 10 minutes");

        drain_minutes(&engine, &mut memory, at(26, 21, 10), &[30.0], sbg_drain).await;
        assert_eq!(memory.night.smart_load_applied, Some(true));
        assert!(h.notifier.sent.lock().unwrap()[0].contains("about 30 A for 10 minutes"));

        let cut = EngineReading { smart_load: Some(true), ..sbg_drain(8.0) };
        let cap = apply_smart_load(&engine, &mut memory, &cut, &ctx(at(26, 23, 0))).await;
        assert!(cap.is_none());
        assert_eq!(memory.night.smart_load_applied, Some(true), "the lower drain with heavy loads cut doesn't turn it off");
        assert_eq!(h.notifier.sent.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn smart_load_waits_out_a_hand_started_geyser_run_and_times_the_drain_afresh() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let engine = h.engine(&agent);
        let mut memory = on_battery();
        memory.loads.set_hand_run_for_test(at(26, 21, 0), true);
        drain_minutes(&engine, &mut memory, at(26, 21, 0), &[30.0; 15], sbg_drain).await;
        assert_eq!(memory.night.smart_load_applied, None, "not during the run");

        memory.loads.set_hand_run_for_test(at(26, 21, 15), false);
        drain_minutes(&engine, &mut memory, at(26, 21, 16), &[30.0; 14], sbg_drain).await;
        assert_eq!(memory.night.smart_load_applied, None, "the run's own drain doesn't count");

        drain_minutes(&engine, &mut memory, at(26, 21, 30), &[30.0; 3], sbg_drain).await;
        assert_eq!(memory.night.smart_load_applied, Some(true), "a drain that goes on still turns it on");
    }

    #[tokio::test]
    async fn a_few_minutes_of_oven_does_not_turn_smart_load_on() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = on_battery();
        let mut amps = vec![10.0; 3];
        amps.extend([70.0; 5]);
        amps.extend([10.0; 20]);
        drain_minutes(&h.engine(&agent), &mut memory, at(26, 21, 0), &amps, sbg_drain).await;
        assert_eq!(memory.night.smart_load_applied, None, "averaged it is 40 A, but only 5 of the 10 minutes were high");
    }

    #[tokio::test]
    async fn ac_through_an_outage_turns_smart_load_on() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = night_memory();
        memory.night.effective_mode = Some(SOLAR_MODE);
        let mut amps = vec![40.0; 11];
        amps[4] = 15.0;
        drain_minutes(&h.engine(&agent), &mut memory, at(26, 22, 0), &amps, outage_drain).await;
        assert_eq!(memory.night.smart_load_applied, Some(true), "a short dip doesn't restart the wait");
    }

    #[tokio::test]
    async fn on_the_grid_smart_load_is_left_off_and_not_polled() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = night_memory();
        memory.night.effective_mode = Some(SOLAR_MODE);
        let standby = EngineReading { battery_a: Some(-1.0), ..reading(70.0, SOLAR_MODE, 1500.0) };
        let cap = apply_smart_load(&h.engine(&agent), &mut memory, &standby, &ctx(at(26, 22, 0))).await;
        assert!(cap.is_none());
        assert_eq!(memory.night.smart_load_applied, None);
    }

    #[tokio::test]
    async fn a_gap_in_the_readings_starts_the_wait_over() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let engine = h.engine(&agent);
        let mut memory = on_battery();
        drain_minutes(&engine, &mut memory, at(26, 21, 0), &[30.0; 6], sbg_drain).await;
        drain_minutes(&engine, &mut memory, at(26, 21, 12), &[30.0; 3], sbg_drain).await;
        assert_eq!(memory.night.smart_load_applied, None);
    }

    #[test]
    fn the_drain_trigger_can_be_turned_off() {
        let config = AutomationConfig { smart_load_drain_amps: 0.0, ..AutomationConfig::default() };
        let samples: VecDeque<_> = (0..=10).map(|minute| (at(26, 21, minute), 60.0)).collect();
        assert_eq!(sustained_drain(&samples, at(26, 21, 10), &config), None);
        assert_eq!(sustained_drain(&samples, at(26, 21, 10), &AutomationConfig::default()), Some(60.0));
    }

    #[tokio::test]
    async fn a_daytime_outage_warns_first_then_turns_smart_load_on() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = day_memory(SBG_MODE);
        let engine = h.engine(&agent);
        let minutes = AutomationConfig::default().smart_load_drain_minutes;
        let drain = vec![40.0; minutes as usize + 1];
        drain_minutes(&engine, &mut memory, at(26, 11, 0), &drain, outage_drain).await;
        assert!(memory.day.outage_warned_at.is_some());
        assert_ne!(memory.day.smart_load_applied, Some(true), "the family gets a chance first");
        assert!(h.notifier.sent.lock().unwrap().iter().any(|body| body.contains("The grid is off")));
        let warning = h.notifier.sent.lock().unwrap().iter().position(|body| body.contains("The grid is off")).unwrap();
        assert_eq!(h.notifier.importance.lock().unwrap()[warning], Importance::Action, "the family has to switch things off");
        drain_minutes(&engine, &mut memory, at(26, 11, minutes + 1), &drain, outage_drain).await;
        assert_eq!(memory.day.smart_load_applied, Some(true));
        apply_smart_load(&engine, &mut memory, &reading(80.0, SBG_MODE, 300.0), &ctx(at(26, 12, 0))).await;
        assert_eq!(memory.day.smart_load_applied, Some(false), "the grid is back");
    }

    fn without_battery_source(h: &mut Harness, source: BatterySource) {
        h.config.battery_source = source;
    }

    #[tokio::test]
    async fn smart_load_the_app_turned_on_is_released_when_the_battery_source_goes_away() {
        let mut h = Harness::new(true);
        without_battery_source(&mut h, BatterySource::None);
        let agent = FakeAgent::new(vec![]);
        let engine = h.engine(&agent);
        let mut memory = day_memory(SOLAR_MODE);
        memory.day.smart_load_applied = Some(true);
        let cut = EngineReading { smart_load: Some(true), ..reading(80.0, SOLAR_MODE, 300.0) };

        let mut outage = EngineReading { smart_load: Some(true), ..reading(80.0, SOLAR_MODE, 300.0) };
        outage.grid.on = Some(false);
        automate(&engine, &mut memory, &outage, &ctx(at(26, 11, 0))).await;
        assert_eq!(memory.day.smart_load_applied, Some(true), "the grid is still off, so it stays");

        automate(&engine, &mut memory, &cut, &ctx(at(26, 11, 5))).await;
        assert_eq!(memory.day.smart_load_applied, Some(false));
        assert!(h.notifier.sent.lock().unwrap().iter().any(|body| body.contains("disable smart load")));
    }

    #[tokio::test]
    async fn smart_load_is_released_when_the_inverter_stops_reporting_current() {
        let mut h = Harness::new(true);
        without_battery_source(&mut h, BatterySource::Inverter);
        let agent = FakeAgent::new(vec![]);
        let engine = h.engine(&agent);
        let mut memory = day_memory(SOLAR_MODE);
        memory.day.smart_load_applied = Some(true);
        let no_current = EngineReading { battery_a: None, smart_load: Some(true), ..reading(80.0, SOLAR_MODE, 300.0) };
        assert!(!smart_load_allowed(BatterySource::Inverter, &no_current));
        release_smart_load(&engine, &mut memory, &no_current, at(26, 11, 0)).await;
        assert_eq!(memory.day.smart_load_applied, Some(false));

        let mut untouched = day_memory(SOLAR_MODE);
        release_smart_load(&engine, &mut untouched, &no_current, at(26, 11, 0)).await;
        assert_eq!(untouched.day.smart_load_applied, None, "only what the app set is undone");
    }

    #[tokio::test]
    async fn an_output_mode_the_app_set_is_put_back_when_the_battery_source_goes_away() {
        let mut h = Harness::new(true);
        without_battery_source(&mut h, BatterySource::Unset);
        let agent = FakeAgent::new(vec![]);
        let engine = h.engine(&agent);
        let mut memory = night_memory();
        memory.night.last_written_mode = Some(SBG_MODE);
        memory.night.effective_mode = Some(SBG_MODE);
        automate(&engine, &mut memory, &reading(70.0, SBG_MODE, 300.0), &ctx(at(26, 23, 0))).await;
        assert_eq!(memory.night.effective_mode, Some(SOLAR_MODE));
        assert!(h.decisions().iter().any(|row| row.mode == "solar"));

        let mut theirs = night_memory();
        theirs.night.last_written_mode = Some(SBG_MODE);
        automate(&engine, &mut theirs, &reading(70.0, SOLAR_MODE, 300.0), &ctx(at(26, 23, 5))).await;
        assert_eq!(theirs.night.last_written_mode, None, "the family already changed it");
    }

    #[test]
    fn a_source_change_clears_the_old_batterys_state_but_keeps_what_the_app_set() {
        let mut memory = day_memory(SBG_MODE);
        memory.day.last_written_mode = Some(SBG_MODE);
        memory.day.smart_load_applied = Some(true);
        memory.day.outage_drain.push_back((at(26, 11, 0), 40.0));
        memory.day.outage_warned_at = Some(at(26, 11, 0));
        memory.day.lend_since = Some(at(26, 11, 0));
        memory.night.last_written_mode = Some(SBG_MODE);
        memory.night.smart_load_applied = Some(true);
        memory.night.est_soc = Some(55.0);
        memory.loads.set_grid_now(Some("the geyser"));
        memory.battery_source_changed();
        assert!(memory.day.outage_drain.is_empty() && memory.day.outage_warned_at.is_none() && memory.day.lend_since.is_none());
        assert_eq!(memory.night.est_soc, None);
        assert_eq!((memory.day.last_written_mode, memory.day.smart_load_applied), (Some(SBG_MODE), Some(true)));
        assert_eq!((memory.night.last_written_mode, memory.night.smart_load_applied), (Some(SBG_MODE), Some(true)));
        assert!(memory.loads.grid_now().is_some(), "load state is left alone");
    }

    #[test]
    fn the_inverter_without_current_estimates_the_draw_from_the_house_during_load_shedding() {
        let mut shedding = EngineReading { battery_a: None, pv_w: Some(300.0), ..reading(70.0, SOLAR_MODE, 1100.0) };
        shedding.grid.on = Some(false);
        assert_eq!(battery_watts(BatterySource::Inverter, &shedding), Some(-800.0));
        shedding.pv_w = Some(1500.0);
        assert_eq!(battery_watts(BatterySource::Inverter, &shedding), Some(0.0));
        let on_grid = EngineReading { battery_a: None, ..reading(70.0, SOLAR_MODE, 1100.0) };
        assert_eq!(battery_watts(BatterySource::Inverter, &on_grid), None);
        let measured = EngineReading { battery_a: Some(-10.0), ..reading(70.0, SOLAR_MODE, 1100.0) };
        assert_eq!(battery_watts(BatterySource::Inverter, &measured), Some(-512.0));
    }

    #[tokio::test]
    async fn a_required_load_the_battery_cant_lend_holds_solar_mode() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = day_memory(SBG_MODE);
        memory.loads.set_grid_now(Some("the geyser"));
        let engine = h.engine(&agent);
        day_tick(&engine, &mut memory, &sbg_reading(70.0, 1100.0, 1500.0, 5.0), &ctx(at(26, 11, 0))).await;
        assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE));
        assert!(h.decisions().iter().any(|row| row.mode == "solar" && row.reason.contains("the geyser needs more")));
    }

    #[tokio::test]
    async fn day_turns_smart_load_off_once_and_leaves_manual_changes_alone() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = day_memory(SOLAR_MODE);
        let on = EngineReading { smart_load: Some(true), ..reading(80.0, SOLAR_MODE, 300.0) };
        let engine = h.engine(&agent);
        apply_smart_load(&engine, &mut memory, &on, &ctx(at(26, 7, 0))).await;
        apply_smart_load(&engine, &mut memory, &on, &ctx(at(26, 8, 0))).await;
        assert_eq!(memory.day.smart_load_applied, Some(false));
        assert_eq!(h.notifier.sent.lock().unwrap().len(), 1, "a manual re-enable after that is left alone");
    }

    #[tokio::test]
    async fn smart_load_already_on_is_left_alone_at_night() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = on_battery();
        let on = |amps| EngineReading { smart_load: Some(true), ..sbg_drain(amps) };
        drain_minutes(&h.engine(&agent), &mut memory, at(26, 21, 0), &[30.0; 15], on).await;
        assert_eq!(memory.night.smart_load_applied, None);
        assert!(h.notifier.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn without_a_battery_reading_smart_load_is_left_alone_at_night() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = night_memory();
        let no_soc = EngineReading { soc: None, battery_a: None, ..reading(0.0, SBG_MODE, 118.0) };
        apply_smart_load(&h.engine(&agent), &mut memory, &no_soc, &ctx(at(28, 6, 24))).await;
        assert_eq!(memory.night.smart_load_applied, None, "this morning's 6:24 AM enable came from a missing battery %");
        assert!(h.notifier.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn near_morning_with_enough_battery_smart_load_is_disabled_not_enabled() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let engine = h.engine(&agent);
        let mut memory = night_memory();
        memory.night.last_reserve_soc = Some(28.0);
        let enabled = EngineReading { smart_load: Some(true), ..reading(52.0, SBG_MODE, 120.0) };

        apply_smart_load(&engine, &mut memory, &enabled, &ctx(at(27, 3, 0))).await;
        assert!(!memory.night.smart_load_released, "3 hours before sunrise the battery still needs protecting");

        let mut morning = night_memory();
        morning.night.last_reserve_soc = Some(28.0);
        apply_smart_load(&engine, &mut morning, &enabled, &ctx(at(27, 5, 30))).await;
        assert!(morning.night.smart_load_released);
        assert_eq!(morning.night.smart_load_applied, Some(false), "this morning's 5:30 AM restart must not enable it");

        let lower = EngineReading { smart_load: Some(false), ..reading(30.0, SBG_MODE, 120.0) };
        apply_smart_load(&engine, &mut morning, &lower, &ctx(at(27, 5, 45))).await;
        assert_eq!(morning.night.smart_load_applied, Some(false), "once released it stays disabled until day");
    }

    fn oven(load_w: f64) -> EngineReading {
        EngineReading {
            smart_load: Some(true),
            ..reading(70.0, SOLAR_MODE, load_w)
        }
    }

    fn deciding_on_grid(reserve: f64) -> EngineMemory {
        let mut memory = night_memory();
        memory.night.effective_mode = Some(SOLAR_MODE);
        memory.night.last_reserve_soc = Some(reserve);
        memory.night.next_check_at = Some(at(26, 23, 30));
        memory
    }

    #[tokio::test]
    async fn oven_load_on_grid_runs_from_the_battery_for_three_minutes_then_back() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = deciding_on_grid(40.0);
        let engine = h.engine(&agent);

        let wait = night_tick(&engine, &mut memory, &oven(3000.0), &ctx(at(26, 22, 0))).await;
        assert_eq!(memory.night.effective_mode, Some(SBG_MODE));
        assert_eq!(memory.night.boost.as_ref().unwrap().until, at(26, 22, 3));
        assert!(memory.night.boost.as_ref().unwrap().smart_load_was_on);
        assert!(wait <= Duration::from_secs(180));

        night_tick(&engine, &mut memory, &oven(3000.0), &ctx(at(26, 22, 1))).await;
        assert_eq!(memory.night.phase, NightPhase::Deciding, "the boost must not be mistaken for a night plan");
        assert!(memory.night.boost.is_some());

        night_tick(&engine, &mut memory, &oven(3000.0), &ctx(at(26, 22, 3))).await;
        assert_eq!(memory.night.effective_mode, Some(SOLAR_MODE), "back to Solar even if the load is still high");
        assert!(memory.night.boost.is_none());
        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn no_boost_for_normal_loads_or_at_the_reserve() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let engine = h.engine(&agent);
        let mut memory = deciding_on_grid(40.0);
        night_tick(&engine, &mut memory, &oven(800.0), &ctx(at(26, 22, 0))).await;
        assert!(memory.night.boost.is_none());

        let mut at_reserve = deciding_on_grid(69.0);
        night_tick(&engine, &mut at_reserve, &oven(3000.0), &ctx(at(26, 22, 0))).await;
        assert!(at_reserve.night.boost.is_none(), "never dips into tonight's backup");
    }

    #[tokio::test]
    async fn no_boost_before_the_usual_night_start() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let mut memory = deciding_on_grid(40.0);
        night_tick(&h.engine(&agent), &mut memory, &oven(3000.0), &ctx(at(26, 19, 30))).await;
        assert!(memory.night.boost.is_none());
        assert_eq!(memory.night.effective_mode, Some(SOLAR_MODE));
    }

    #[tokio::test]
    async fn boosts_wait_between_runs_and_stop_after_four() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(vec![]);
        let engine = h.engine(&agent);
        let mut memory = deciding_on_grid(40.0);
        memory.night.last_boost_end = Some(at(26, 21, 58));
        night_tick(&engine, &mut memory, &oven(3000.0), &ctx(at(26, 22, 0))).await;
        assert!(memory.night.boost.is_none(), "5-minute gap between boosts");

        memory.night.last_boost_end = None;
        memory.night.boosts = MAX_BOOSTS_PER_NIGHT;
        night_tick(&engine, &mut memory, &oven(3000.0), &ctx(at(26, 22, 0))).await;
        assert!(memory.night.boost.is_none());
    }

    #[test]
    fn outage_hours_count_only_the_small_hours_before_the_sun_takes_over() {
        let take_over = chrono::NaiveTime::from_hms_opt(8, 0, 0).unwrap();
        let day = |d: u32, h: u32, m: u32| NaiveDate::from_ymd_opt(2026, 11, d).unwrap().and_hms_opt(h, m, 0).unwrap();
        let hours = |start, minutes| (before_sun_hours(start, minutes, take_over) * 100.0).round() / 100.0;
        assert_eq!(hours(day(10, 3, 45), 87.0), 1.45);
        assert_eq!(hours(day(10, 20, 33), 142.0), 0.0);
        assert_eq!(hours(day(10, 23, 30), 60.0), 0.5);
        assert_eq!(hours(day(10, 12, 56), 65.0), 0.0);
        assert_eq!(hours(day(8, 6, 35), 456.0), 1.42);
    }

    #[test]
    fn refill_summary_finds_the_darkest_and_wettest_days_that_still_filled() {
        let day = |d: u32, radiation: f64, rain: f64, low: f64, full_at: Option<&str>| weather::RecentDay {
            date: NaiveDate::from_ymd_opt(2026, 11, d).unwrap(),
            radiation_kwh_m2: Some(radiation),
            cloud_pct: Some(50.0),
            rain_prob_pct: Some(rain),
            morning_low_soc: Some(low),
            max_soc: Some(if full_at.is_some() { 100.0 } else { 80.0 }),
            full_at: full_at.map(str::to_string),
        };
        let summary = WeatherSummary {
            next_day: None,
            recent_avg_radiation_kwh_m2: None,
            recent_days: vec![
                day(4, 4.5, 10.0, 24.0, Some("09:50")),
                day(5, 2.1, 80.0, 17.0, Some("11:17")),
                day(6, 3.0, 40.0, 30.0, Some("10:10")),
                day(7, 1.0, 90.0, 40.0, None),
            ],
            tonight_min_temp_c: None,
            recent_nights_min_temp_c: None,
            expected_pv_kwh_next_day: None,
            hours_until_sunset: Vec::new(),
            today_pv: Vec::new(),
            today_measured: Vec::new(),
            forecast_check: None,
            fetched_at: None,
        };
        let refill = refill_summary(&summary).unwrap();
        assert_eq!((refill.days, refill.full_days), (4, 3));
        assert_eq!(refill.latest_full_at.as_deref(), Some("11:17"));
        assert_eq!(refill.lowest_start_filled, Some(17.0));
        assert_eq!(refill.darkest_full.unwrap().date, "Thu 05 Nov");
        assert_eq!(refill.wettest_full.unwrap().rain_prob_pct, Some(80.0));
    }

    fn inverter_snapshot(fields: &[(&str, &str)], mode: u32) -> InverterSnapshot {
        let fields = fields.iter().map(|(name, value)| ((*name).to_string(), serde_json::json!({ "value": value }))).collect();
        InverterSnapshot {
            device_id: "test".into(),
            fields,
            groups: vec![],
            firing_alarms: vec![],
            settings: Some(crate::inverter::types::InverterSettings {
                output_source_priority: output_mode_name(mode),
                output_source_priority_value: Some(mode),
                charger_source_priority: "Solar".into(),
                charger_source_priority_value: Some(0),
                ac_input_range: None,
                battery_power_limiting: None,
                low_battery_cutoff_voltage: None,
                high_cutoff_voltage: None,
                low_dc_cutoff_soc: None,
                max_total_charge_current: None,
                max_utility_charge_current: None,
                smart_load: Some(0),
            }),
            pv_panel_flow: None,
            grid_flow: None,
            load_flow: None,
            energy_flow_stale: false,
            grid: None,
        }
    }

    fn bms_snapshot(soc: u8, current: f64) -> BatterySnapshot {
        let mut bms = BatterySnapshot::new("id".into(), "BMS".into());
        bms.soc = soc;
        bms.current = current;
        bms.voltage = 26.4;
        bms.remaining_capacity = f64::from(soc);
        bms.rated_capacity = 100.0;
        bms
    }

    const NIGHT_FIELDS: [(&str, &str); 4] =
        [("batterySOC", "80"), ("batteryVoltage", "25.9"), ("outputActivePower", "400"), ("pvInputPower", "0")];

    fn battery_for(source: BatterySource, snapshot: &InverterSnapshot, bms: Option<&BatterySnapshot>, config: &AutomationConfig) -> BatteryReading {
        use crate::battery::reading::{resolve, BleInput, InverterInput};
        let ble = BleInput { snapshot: bms, connected: bms.is_some(), reconnecting: false, frame_age: bms.map(|_| Duration::ZERO) };
        let feed = InverterInput { snapshot, captured_at: Utc::now(), online: Some(true) };
        resolve(source, Some(&ble), Some(&feed), config, Utc::now())
    }

    fn tick_reading(source: BatterySource, snapshot: &InverterSnapshot, bms: Option<&BatterySnapshot>, config: &AutomationConfig) -> EngineReading {
        engine_reading(source, snapshot, bms, &battery_for(source, snapshot, bms, config), config)
    }

    #[tokio::test]
    async fn a_tick_runs_the_night_on_each_battery_source() {
        let snapshot = inverter_snapshot(&NIGHT_FIELDS, SOLAR_MODE);
        let bms = bms_snapshot(80, -6.0);
        for (source, night_calls) in [
            (BatterySource::Ble, 1),
            (BatterySource::Inverter, 1),
            (BatterySource::None, 0),
            (BatterySource::Unset, 0),
        ] {
            let mut harness = Harness::new(true);
            harness.config.battery_source = source;
            let reading = tick_reading(source, &snapshot, Some(&bms), &harness.config);
            let agent = FakeAgent::new(vec![plan("sbg", 41.0, 60.0)]);
            let mut memory = night_memory();
            automate(&harness.engine(&agent), &mut memory, &reading, &ctx(at(26, 21, 0))).await;
            assert_eq!(agent.night_calls.load(Ordering::SeqCst), night_calls, "{source:?}");
            let status = harness.state.status().await;
            if source.reads_battery() {
                assert_eq!(memory.night.effective_mode, Some(SBG_MODE), "{source:?}");
                assert_ne!(status.phase, Phase::NoBattery, "{source:?}");
            } else {
                assert_eq!(status.phase, Phase::NoBattery, "{source:?}");
                assert!(status.ai_reason.unwrap().starts_with("No battery"));
                assert_eq!(memory.night.effective_mode, None);
                assert!(harness.notifier.sent.lock().unwrap().is_empty(), "{source:?}");
                assert!(harness.decisions().is_empty());
            }
        }
    }

    #[tokio::test]
    async fn without_a_battery_the_day_makes_no_mode_switch_either() {
        let snapshot = inverter_snapshot(&[("outputActivePower", "400"), ("pvInputPower", "100")], SBG_MODE);
        let mut harness = Harness::new(false);
        harness.config.battery_source = BatterySource::None;
        let reading = tick_reading(BatterySource::None, &snapshot, None, &harness.config);
        let agent = FakeAgent::new(vec![]);
        let mut memory = EngineMemory { window: Some(Window::Day), ..EngineMemory::default() };
        automate(&harness.engine(&agent), &mut memory, &reading, &ctx(at(26, 14, 0))).await;
        assert_eq!(harness.state.status().await.phase, Phase::NoBattery);
        assert_eq!(agent.day_calls.load(Ordering::SeqCst), 0);
        assert_eq!(memory.day.effective_mode, None);
        assert!(harness.decisions().is_empty());
    }

    #[test]
    fn each_source_builds_the_engine_reading_from_its_own_battery() {
        let config = AutomationConfig { battery_nominal_v: 51.2, ..AutomationConfig::default() };
        let snapshot = inverter_snapshot(&NIGHT_FIELDS, SOLAR_MODE);
        let bms = bms_snapshot(55, -7.5);

        let ble = tick_reading(BatterySource::Ble, &snapshot, Some(&bms), &config);
        let owner = EngineReading::from_snapshot(&snapshot, Some(&bms), &config);
        assert_eq!((ble.soc, ble.battery_a, ble.discharge_a, ble.source), (owner.soc, owner.battery_a, owner.discharge_a, owner.source));
        assert_eq!((ble.usable_capacity_ah, ble.rated_capacity_ah, ble.batt_v), (owner.usable_capacity_ah, owner.rated_capacity_ah, owner.batt_v));
        assert_eq!((ble.soc, ble.source, ble.estimates_draw), (Some(55.0), "bms", false));

        let owner_without_bms = tick_reading(BatterySource::Ble, &snapshot, None, &config);
        assert_eq!((owner_without_bms.soc, owner_without_bms.source, owner_without_bms.estimates_draw), (Some(80.0), "inverter", false));

        let inverter = tick_reading(BatterySource::Inverter, &snapshot, Some(&bms), &config);
        assert_eq!((inverter.soc, inverter.battery_a, inverter.source, inverter.estimates_draw), (Some(80.0), None, "inverter", true));
        assert_eq!(inverter.nominal_v, 51.2);

        let with_current = inverter_snapshot(
            &[("batterySOC", "80"), ("batteryChargeCurrent", "0"), ("batteryDischargeCurrent", "12"), ("outputActivePower", "400")],
            SOLAR_MODE,
        );
        let measured = tick_reading(BatterySource::Inverter, &with_current, None, &config);
        assert_eq!((measured.battery_a, measured.discharge_a, measured.estimates_draw), (Some(-12.0), 12.0, false));

        for source in [BatterySource::None, BatterySource::Unset] {
            let none = tick_reading(source, &snapshot, Some(&bms), &config);
            assert_eq!((none.soc, none.battery_a, none.charge_a), (None, None, None), "{source:?}");
        }
    }

    #[test]
    fn the_nominal_voltage_comes_from_the_household() {
        let config = AutomationConfig { battery_nominal_v: 51.2, ..AutomationConfig::default() };
        let snapshot = inverter_snapshot(&[("batterySOC", "80")], SOLAR_MODE);
        let reading = tick_reading(BatterySource::Inverter, &snapshot, None, &config);
        assert_eq!(pack_volts(&reading), 51.2);
        let measured = inverter_snapshot(&[("batterySOC", "80"), ("batteryVoltage", "49.8")], SOLAR_MODE);
        assert_eq!(pack_volts(&tick_reading(BatterySource::Inverter, &measured, None, &config)), 49.8);
    }

    #[test]
    fn without_a_battery_the_grid_is_read_from_the_voltage_or_the_load_beyond_the_panels() {
        let config = AutomationConfig::default();
        let on = inverter_snapshot(&[("outputActivePower", "900"), ("pvInputPower", "100")], SOLAR_MODE);
        let none = tick_reading(BatterySource::None, &on, None, &config);
        assert_eq!((none.grid_on(), none.grid_basis()), (Some(true), GridBasis::LoadWithoutBattery));
        let ac = inverter_snapshot(&[("outputActivePower", "900"), ("pvInputPower", "100"), ("acInputVoltage", "5")], SOLAR_MODE);
        assert_eq!(tick_reading(BatterySource::None, &ac, None, &config).grid_on(), Some(false));
        let covered = inverter_snapshot(&[("outputActivePower", "300"), ("pvInputPower", "290")], SOLAR_MODE);
        assert_eq!(tick_reading(BatterySource::None, &covered, None, &config).grid_on(), None);
    }

    #[test]
    fn the_estimate_and_the_night_are_cleared_when_the_source_changes() {
        let mut memory = night_memory();
        watch_source(&mut memory, 0);
        memory.night.est_soc = Some(61.0);
        memory.night.est_updated_at = Some(at(26, 22, 0));
        memory.night.sim_soc = Some(58.0);
        memory.night.est_notified = true;
        memory.night.phase = NightPhase::OnBattery;
        memory.night.plan = Some(ActivePlan { reserve_soc: 40.0, reason: "x".into() });
        assert!(!watch_source(&mut memory, 0), "the same source keeps its memory");
        assert_eq!(memory.night.est_soc, Some(61.0));
        assert!(watch_source(&mut memory, 1));
        assert_eq!((memory.night.est_soc, memory.night.sim_soc, memory.night.est_updated_at), (None, None, None));
        assert!(!memory.night.est_notified && memory.night.plan.is_none() && memory.night.phase == NightPhase::Deciding);
    }

    #[test]
    fn the_press_check_uses_the_battery_only_for_bluetooth() {
        for (night, mode, connected) in [(true, Some(SOLAR_MODE), true), (false, Some(SBG_MODE), true), (false, Some(SOLAR_MODE), true), (true, None, false)] {
            for source in [BatterySource::Inverter, BatterySource::None, BatterySource::Unset] {
                assert_eq!(press_check(source, night, false, mode, connected), PressCheck::HouseLoad, "{source:?} night={night}");
            }
        }
        assert_eq!(press_check(BatterySource::Ble, true, false, Some(SOLAR_MODE), true), PressCheck::NightProbe);
        assert_eq!(press_check(BatterySource::Ble, false, false, Some(SBG_MODE), true), PressCheck::DaySbg);
        assert_eq!(press_check(BatterySource::Ble, false, false, Some(SBG_MODE), false), PressCheck::HouseLoad);
        assert_eq!(press_check(BatterySource::Ble, false, false, Some(SOLAR_MODE), true), PressCheck::HouseLoad);
        assert_eq!(press_check(BatterySource::Ble, true, true, Some(SOLAR_MODE), true), PressCheck::HouseLoad, "dry run");
    }

    #[test]
    fn smart_load_runs_for_bluetooth_for_an_inverter_with_current_and_never_without_a_battery() {
        let snapshot = inverter_snapshot(&NIGHT_FIELDS, SOLAR_MODE);
        let config = AutomationConfig::default();
        let bms = bms_snapshot(80, -6.0);
        assert!(smart_load_allowed(BatterySource::Ble, &tick_reading(BatterySource::Ble, &snapshot, Some(&bms), &config)));
        assert!(smart_load_allowed(BatterySource::Ble, &tick_reading(BatterySource::Ble, &snapshot, None, &config)));
        assert!(!smart_load_allowed(BatterySource::Inverter, &tick_reading(BatterySource::Inverter, &snapshot, None, &config)));
        let with_current = inverter_snapshot(&[("batterySOC", "80"), ("batteryChargeCurrent", "0"), ("batteryDischargeCurrent", "9")], SOLAR_MODE);
        assert!(smart_load_allowed(BatterySource::Inverter, &tick_reading(BatterySource::Inverter, &with_current, None, &config)));
        for source in [BatterySource::None, BatterySource::Unset] {
            assert!(!smart_load_allowed(source, &tick_reading(source, &with_current, None, &config)));
        }
    }

    #[tokio::test]
    async fn an_inverter_without_current_still_plans_the_night_from_its_percent_and_the_house_load() {
        let snapshot = inverter_snapshot(&NIGHT_FIELDS, SOLAR_MODE);
        let mut harness = Harness::new(true);
        harness.config.battery_source = BatterySource::Inverter;
        let reading = tick_reading(BatterySource::Inverter, &snapshot, None, &harness.config);
        assert_eq!(reading.battery_a, None);
        assert!(night_discharge_a(&reading, false) > 0.0, "the draw is worked out from the 400 W load");
        let agent = FakeAgent::new(vec![plan("sbg", 41.0, 60.0)]);
        let mut memory = night_memory();
        automate(&harness.engine(&agent), &mut memory, &reading, &ctx(at(26, 21, 0))).await;
        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 1);
        assert!(harness.notifier.sent.lock().unwrap().iter().all(|body| !body.contains("estimating")));
    }

    #[tokio::test]
    async fn a_lost_inverter_battery_reading_is_estimated_and_said_in_its_own_words() {
        let snapshot = inverter_snapshot(&[("outputActivePower", "400")], SOLAR_MODE);
        let mut harness = Harness::new(true);
        harness.config.battery_source = BatterySource::Inverter;
        let reading = tick_reading(BatterySource::Inverter, &snapshot, None, &harness.config);
        assert_eq!(reading.soc, None);
        let agent = FakeAgent::new(vec![]);
        let mut memory = night_memory();
        memory.night.est_soc = Some(70.0);
        memory.night.est_updated_at = Some(at(26, 20, 0));
        automate(&harness.engine(&agent), &mut memory, &reading, &ctx(at(26, 22, 0))).await;
        let sent = harness.notifier.sent.lock().unwrap().clone();
        assert!(sent.iter().any(|body| body.contains("The inverter's battery reading is missing — estimating")), "{sent:?}");
    }

    #[tokio::test]
    async fn bluetooth_says_the_battery_monitor_disconnected_as_before() {
        let snapshot = inverter_snapshot(&[("outputActivePower", "400")], SOLAR_MODE);
        let mut harness = Harness::new(true);
        harness.config.battery_source = BatterySource::Ble;
        let reading = tick_reading(BatterySource::Ble, &snapshot, None, &harness.config);
        let agent = FakeAgent::new(vec![]);
        let mut memory = night_memory();
        memory.night.est_soc = Some(70.0);
        memory.night.est_updated_at = Some(at(26, 20, 0));
        automate(&harness.engine(&agent), &mut memory, &reading, &ctx(at(26, 22, 0))).await;
        let sent = harness.notifier.sent.lock().unwrap().clone();
        assert!(sent.iter().any(|body| body.contains("Battery monitor disconnected — estimating")), "{sent:?}");
    }

    #[test]
    fn a_sample_records_the_battery_source() {
        let snapshot = inverter_snapshot(&NIGHT_FIELDS, SOLAR_MODE);
        let config = AutomationConfig::default();
        let bms = bms_snapshot(80, -6.0);
        assert_eq!(sample_source(BatterySource::Ble, &tick_reading(BatterySource::Ble, &snapshot, Some(&bms), &config)), "inverter+bms");
        assert_eq!(sample_source(BatterySource::Ble, &tick_reading(BatterySource::Ble, &snapshot, None, &config)), "inverter");
        assert_eq!(sample_source(BatterySource::Ble, &EngineReading::from_bms_only(&bms, None, &config)), "bms_only");
        assert_eq!(sample_source(BatterySource::Inverter, &tick_reading(BatterySource::Inverter, &snapshot, None, &config)), "inverter_battery");
        for source in [BatterySource::None, BatterySource::Unset] {
            assert_eq!(sample_source(source, &tick_reading(source, &snapshot, None, &config)), "no_battery");
        }
    }

    #[test]
    fn the_notifier_is_fed_what_each_source_can_vouch_for() {
        let snapshot = inverter_snapshot(&[("batterySOC", "18"), ("batteryVoltage", "25.2"), ("outputActivePower", "400")], SOLAR_MODE);
        let config = AutomationConfig::default();
        let bms = bms_snapshot(55, -7.5);

        let ble = notice_reading(BatterySource::Ble, &tick_reading(BatterySource::Ble, &snapshot, Some(&bms), &config));
        assert_eq!((ble.soc, ble.current_a), (None, None), "the BMS publishes its own");
        let ble_without_bms = notice_reading(BatterySource::Ble, &tick_reading(BatterySource::Ble, &snapshot, None, &config));
        assert_eq!(ble_without_bms.soc, Some(18.0));
        assert!(ble_without_bms.current_a.is_some());

        let inverter = notice_reading(BatterySource::Inverter, &tick_reading(BatterySource::Inverter, &snapshot, None, &config));
        assert_eq!((inverter.soc, inverter.current_a), (Some(18.0), None));
        let measured = inverter_snapshot(&[("batterySOC", "18"), ("batteryChargeCurrent", "0"), ("batteryDischargeCurrent", "6")], SOLAR_MODE);
        let measured = notice_reading(BatterySource::Inverter, &tick_reading(BatterySource::Inverter, &measured, None, &config));
        assert_eq!((measured.soc, measured.current_a), (Some(18.0), Some(-6.0)));

        for source in [BatterySource::None, BatterySource::Unset] {
            let none = notice_reading(source, &tick_reading(source, &snapshot, None, &config));
            assert_eq!((none.soc, none.current_a, none.max_temp_c, none.protection), (None, None, None, None));
        }
    }

    #[test]
    fn an_inverter_without_current_reads_the_sky_from_the_shortfall_while_on_sbg() {
        let dim = |estimates_draw| EngineReading {
            battery_a: None,
            estimates_draw,
            pv_w: Some(100.0),
            ..reading(70.0, SBG_MODE, 2000.0)
        };
        let context = ctx(at(26, 14, 0));
        assert_eq!(sky_now(Some(SBG_MODE), &context, &dim(true)), Some(Sky::Dark));
        assert_eq!(sky_now(Some(SBG_MODE), &context, &dim(false)), Some(Sky::Sun), "Bluetooth without its BMS stays as it was");
        assert!(draining_on_sbg(&dim(true)));
        assert!(!draining_on_sbg(&dim(false)));
    }
    fn recording_state(config: AutomationConfig) -> (AutomationState, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("solar-hub-recording-{}", uuid::Uuid::new_v4()));
        (AutomationState::new(config, HistoryStore::new(dir.clone()), crate::automation::SavedDays::default()), dir)
    }

    #[test]
    fn samples_are_recorded_with_the_automation_off_in_dry_run_and_with_no_ai_provider() {
        let off = AutomationConfig { enabled: false, dry_run: false, ..AutomationConfig::default() };
        let dry = AutomationConfig { enabled: true, dry_run: true, ..AutomationConfig::default() };
        let no_ai = AutomationConfig { enabled: true, dry_run: false, ..AutomationConfig::default() };
        for (index, config) in [off, dry, no_ai].into_iter().enumerate() {
            let (state, dir) = recording_state(config);
            if index == 2 {
                state.init_ai_providers(0);
                assert!(!state.ai_configured());
            }
            let mut memory = EngineMemory::default();
            record_sample(&state, &mut memory, &reading(80.0, SOLAR_MODE, 450.0), BatterySource::Ble, at(26, 12, 0));
            record_sample(&state, &mut memory, &reading(80.0, SOLAR_MODE, 450.0), BatterySource::Ble, at(26, 12, 1));
            let samples = state.history.recent_samples(at(26, 12, 0).date());
            assert_eq!(samples.len(), 1, "case {index}");
            assert_eq!(samples[0].load_w, Some(450.0));
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn what_the_app_switched_on_the_inverter_is_still_undone_after_a_restart() {
        let mut before = EngineMemory::default();
        before.day.smart_load_applied = Some(true);
        before.night.last_written_mode = Some(SBG_MODE);
        let saved = before.saved_modes(at(26, 20, 0));
        let json = serde_json::to_string(&saved).unwrap();

        let mut after = EngineMemory { restored_modes: serde_json::from_str(&json).ok(), ..EngineMemory::default() };
        after.apply_restored_modes(at(26, 22, 30));
        assert_eq!(after.day.smart_load_applied, Some(true));
        assert_eq!(after.night.last_written_mode, Some(SBG_MODE));
        assert!(after.restored_modes.is_none());

        let mut next_day = EngineMemory { restored_modes: Some(saved.clone()), ..EngineMemory::default() };
        next_day.apply_restored_modes(at(28, 9, 0));
        assert_eq!(next_day.day.smart_load_applied, None);
        assert_eq!(next_day.night.last_written_mode, None);

        let mut early = EngineMemory { restored_modes: Some(saved), ..EngineMemory::default() };
        early.apply_restored_modes(at(26, 19, 0));
        assert_eq!(early.day.smart_load_applied, None, "a clock that went backwards isn't a restart");
    }

    #[tokio::test]
    async fn a_restored_smart_load_marker_lets_the_app_release_it() {
        let h = Harness::new(true);
        let agent = FakeAgent::new(Vec::new());
        let mut before = EngineMemory::default();
        before.day.smart_load_applied = Some(true);
        let mut memory = EngineMemory { restored_modes: Some(before.saved_modes(at(26, 14, 0))), ..EngineMemory::default() };
        memory.apply_restored_modes(at(26, 15, 0));
        let on = EngineReading { smart_load: Some(true), ..reading(80.0, SOLAR_MODE, 450.0) };
        release_smart_load(&h.engine(&agent), &mut memory, &on, at(26, 15, 0)).await;
        assert_eq!(memory.day.smart_load_applied, Some(false));
    }

    fn bell_forecast(date: NaiveDate, radiation_kwh_m2: f64, rain: f64) -> Forecast {
        let weights: Vec<(u32, f64)> = (7..=18).map(|hour| (hour, (std::f64::consts::PI * (hour as f64 - 6.0) / 12.0).sin())).collect();
        let total: f64 = weights.iter().map(|(_, weight)| weight).sum();
        let hourly = (0..24)
            .map(|hour| {
                let share = weights.iter().find(|(h, _)| *h == hour).map_or(0.0, |(_, weight)| weight / total);
                weather::HourWeather {
                    at: date.and_hms_opt(hour, 0, 0).unwrap(),
                    temp_c: Some(15.0),
                    cloud_pct: Some(50.0),
                    radiation_w_m2: Some(share * radiation_kwh_m2 * 1000.0),
                }
            })
            .collect();
        Forecast {
            hourly,
            daily: vec![weather::DayWeather {
                date,
                radiation_kwh_m2: Some(radiation_kwh_m2),
                sunshine_h: Some(4.0),
                rain_prob_pct: Some(rain),
                temp_min_c: Some(10.0),
                sunrise: None,
                sunset: None,
            }],
            ..Forecast::default()
        }
    }

    fn night_config() -> AutomationConfig {
        AutomationConfig { pv_array_watts: 3000.0, ..AutomationConfig::default() }
    }

    fn evening_ctx(radiation_kwh_m2: f64, rain: f64, house_w: f64) -> Context {
        let now = at(26, 21, 5);
        let forecast = bell_forecast(now.date().succ_opt().unwrap(), radiation_kwh_m2, rain);
        let mut context = Context::build(clock(now), 31.5, Vec::new(), Some(forecast), &night_config());
        context.day_base = (6..=19).map(|hour| history::HourLoad { hour, load_w: house_w, nights: 7 }).collect();
        context
    }

    fn evening_reading(soc: f64) -> EngineReading {
        EngineReading { batt_v: Some(25.6), ..reading(soc, SOLAR_MODE, 400.0) }
    }

    fn night_harness() -> Harness {
        let mut h = Harness::new(true);
        h.config.pv_array_watts = 3000.0;
        h
    }

    fn night_log_lines(h: &Harness) -> Vec<serde_json::Value> {
        let path = h.dir.join("night").join("2026-09-26.jsonl");
        std::fs::read_to_string(path).unwrap_or_default().lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    #[test]
    fn last_nights_dark_forecast_refills_next_to_nothing_and_asks_for_a_big_reserve() {
        let context = evening_ctx(0.8, 80.0, 150.0);
        let outlook = refill_outlook(&context, &evening_reading(84.0), &night_config()).unwrap();
        assert!(outlook.dark_day());
        assert!(outlook.refill_pts < 20.0, "{outlook:?}");
        assert!((outlook.expected_pv_kwh - 1.8).abs() < 0.01);
        let requirement = night_requirement(Some(&outlook), 24.0, 84.0);
        assert!(requirement.min_reserve >= 80.0, "{requirement:?}");
        assert!(!requirement.stay_solar);
    }

    #[test]
    fn a_house_that_eats_all_the_sun_leaves_no_refill_and_stays_on_solar() {
        let context = evening_ctx(0.8, 80.0, 600.0);
        let outlook = refill_outlook(&context, &evening_reading(84.0), &night_config()).unwrap();
        assert_eq!(outlook.refill_pts, 0.0);
        let requirement = night_requirement(Some(&outlook), 24.0, 84.0);
        assert!(requirement.stay_solar);
        assert_eq!(requirement.min_reserve, MAX_RESERVE_SOC);
    }

    #[test]
    fn a_sunny_day_refills_the_battery_and_asks_for_nothing_extra() {
        let context = evening_ctx(5.0, 5.0, 300.0);
        let outlook = refill_outlook(&context, &evening_reading(84.0), &night_config()).unwrap();
        assert!(!outlook.dark_day());
        assert!(outlook.refill_pts >= 75.0, "{outlook:?}");
        let requirement = night_requirement(Some(&outlook), 24.0, 84.0);
        assert_eq!(requirement, NightRequirement { min_reserve: 24.0, stay_solar: false });
    }

    #[test]
    fn rain_alone_does_not_raise_the_reserve_when_the_radiation_is_decent() {
        let context = evening_ctx(3.0, 90.0, 300.0);
        let outlook = refill_outlook(&context, &evening_reading(84.0), &night_config()).unwrap();
        assert!(outlook.dark_day(), "a high rain chance still makes it a dark day for the cap");
        assert!(outlook.refill_pts >= 70.0, "{outlook:?}");
        let requirement = night_requirement(Some(&outlook), 24.0, 84.0);
        assert!(requirement.min_reserve <= 30.0, "{requirement:?}");
        assert!(!requirement.stay_solar);
    }

    #[test]
    fn on_a_dark_day_the_evening_spend_is_capped_by_the_refill() {
        let outlook = RefillOutlook { radiation_kwh_m2: 0.9, rain_prob_pct: Some(20.0), expected_pv_kwh: 2.0, refill_pts: 30.0 };
        let requirement = night_requirement(Some(&outlook), 24.0, 98.0);
        assert_eq!(requirement.min_reserve, 68.0, "98% down to 68% is the 30 points the sun can put back");
        let bright = RefillOutlook { radiation_kwh_m2: 2.0, rain_prob_pct: Some(20.0), expected_pv_kwh: 4.0, refill_pts: 30.0 };
        assert_eq!(night_requirement(Some(&bright), 24.0, 98.0).min_reserve, 65.0, "a bright day only needs it back to full");
        assert_eq!(night_requirement(None, 24.0, 98.0), NightRequirement { min_reserve: 24.0, stay_solar: false });
    }

    #[tokio::test]
    async fn a_too_low_reserve_on_a_dark_day_is_sent_back_once_with_the_problem() {
        let h = night_harness();
        let agent = FakeAgent::new(vec![plan("sbg", 35.0, 60.0), plan("sbg", 90.0, 60.0)]);
        let mut memory = night_memory();
        night_tick(&h.engine(&agent), &mut memory, &evening_reading(84.0), &evening_ctx(0.8, 80.0, 150.0)).await;

        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 2);
        let inputs = agent.night_inputs.lock().unwrap();
        assert!(inputs[0].problems.is_empty());
        assert!(inputs[1].problems.iter().any(|problem| problem.contains("35% reserve can't be back to 95% by sunset")), "{:?}", inputs[1].problems);
        assert!(inputs[0].refill_check.as_ref().is_some_and(|check| check.dark_day && check.required_reserve_soc >= 80.0));
        assert_ne!(memory.night.effective_mode, Some(SBG_MODE), "84% is under a 90% reserve, so nothing runs on battery");
        let rows = h.decisions();
        assert_eq!((rows[0].mode.as_str(), rows[0].reserve_soc), ("solar", Some(90.0)));
        assert_eq!(rows[0].model.as_deref(), Some("gemini-3.5-flash-lite"));
    }

    #[tokio::test]
    async fn two_answers_that_fail_the_check_fall_back_to_solar_with_an_accepted_reserve() {
        let h = night_harness();
        let agent = FakeAgent::new(vec![plan("sbg", 35.0, 60.0), plan("sbg", 40.0, 60.0)]);
        let mut memory = night_memory();
        night_tick(&h.engine(&agent), &mut memory, &evening_reading(84.0), &evening_ctx(0.8, 80.0, 150.0)).await;

        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 2, "retried once, not more");
        assert_ne!(memory.night.effective_mode, Some(SBG_MODE));
        let rows = h.decisions();
        assert_eq!(rows[0].mode, "solar");
        assert!(rows[0].reserve_soc.is_some_and(|reserve| reserve >= 80.0));
        assert!(rows[0].model.is_none(), "the app's own rule decided");
        assert!(rows[0].reason.starts_with("Solar mode"), "{}", rows[0].reason);
        let log = night_log_lines(&h);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0]["fallback"], true);
    }

    #[tokio::test]
    async fn on_a_dark_day_with_no_refill_the_house_is_not_put_on_battery() {
        let h = night_harness();
        let agent = FakeAgent::new(vec![plan("sbg", 60.0, 60.0), plan("sbg", 60.0, 60.0)]);
        let mut memory = night_memory();
        night_tick(&h.engine(&agent), &mut memory, &evening_reading(84.0), &evening_ctx(0.8, 80.0, 600.0)).await;

        let inputs = agent.night_inputs.lock().unwrap();
        assert!(inputs[0].refill_check.as_ref().is_some_and(|check| check.stay_solar));
        assert!(inputs[1].problems.iter().any(|problem| problem.contains("don't run the house on battery tonight")), "{:?}", inputs[1].problems);
        assert_ne!(memory.night.effective_mode, Some(SBG_MODE));
        assert_eq!(h.decisions()[0].mode, "solar");
    }

    #[tokio::test]
    async fn a_sunny_forecast_accepts_the_agents_reserve_at_once() {
        let h = night_harness();
        let agent = FakeAgent::new(vec![plan("sbg", 35.0, 60.0)]);
        let mut memory = night_memory();
        night_tick(&h.engine(&agent), &mut memory, &evening_reading(84.0), &evening_ctx(5.0, 10.0, 300.0)).await;

        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 1);
        assert_eq!(memory.night.effective_mode, Some(SBG_MODE));
        assert_eq!(memory.night.plan.as_ref().unwrap().reserve_soc, 35.0);
    }

    #[tokio::test]
    async fn every_night_decision_logs_the_forecast_numbers_and_the_required_reserve() {
        let h = night_harness();
        let agent = FakeAgent::new(vec![plan("sbg", 90.0, 60.0)]);
        let mut memory = night_memory();
        let mut context = evening_ctx(0.8, 80.0, 150.0);
        context.long_outages = vec![Outage { start: at(25, 23, 3), minutes: 427.0, ongoing: false }];
        night_tick(&h.engine(&agent), &mut memory, &evening_reading(84.0), &context).await;

        let log = night_log_lines(&h);
        assert_eq!(log.len(), 1);
        let line = &log[0];
        assert_eq!(line["radiation_kwh_m2"], 0.8);
        assert_eq!(line["rain_prob_pct"], 80.0);
        assert_eq!(line["expected_pv_kwh"], 1.8);
        assert!(line["refill_soc_points"].as_f64().is_some_and(|pts| pts < 20.0));
        assert!(line["longest_outage_h"].as_f64().is_some_and(|hours| hours >= 6.0), "{line}");
        assert!(line["min_reserve_required"].as_f64().is_some_and(|reserve| reserve >= 80.0));
        assert_eq!(line["dark_day"], true);
        assert!(h.decisions()[0].reason.len() < 100, "the decisions CSV keeps its plain reason");
    }

    fn grid_off(start: NaiveDateTime, minutes: i64) -> Vec<Sample> {
        let sample = |at: NaiveDateTime, grid_on: bool| Sample {
            at,
            soc: Some(60.0),
            load_w: Some(150.0),
            pv_w: Some(0.0),
            battery_a: Some(-6.0),
            battery_v: Some(25.6),
            grid_on: Some(grid_on),
            grid_basis: "ac_input".into(),
            mode: Some("Solar".into()),
            source: "inverter+bms".into(),
        };
        let mut samples: Vec<Sample> = (0..minutes / 5).map(|step| sample(start + chrono::Duration::minutes(step * 5), false)).collect();
        samples.push(sample(start + chrono::Duration::minutes(minutes), true));
        samples
    }

    #[test]
    fn the_longest_outage_before_the_sun_is_the_one_that_counts_not_the_typical_one() {
        let take_over = chrono::NaiveTime::from_hms_opt(7, 0, 0).unwrap();
        let outages = vec![
            Outage { start: at(20, 1, 0), minutes: 36.0, ongoing: false },
            Outage { start: at(22, 23, 3), minutes: 427.0, ongoing: false },
            Outage { start: at(23, 14, 0), minutes: 600.0, ongoing: false },
            Outage { start: at(24, 3, 0), minutes: 90.0, ongoing: false },
        ];
        let longest = longest_outage_before_sun(&outages, take_over).unwrap();
        assert_eq!(longest.start, at(22, 23, 3));
        assert!((before_sun_hours(longest.start, longest.minutes, take_over) - 6.17).abs() < 0.01);
        assert!(longest_outage_before_sun(&outages[2..3], take_over).is_none(), "a daytime outage needs no reserve");
        assert!(longest_outage_before_sun(&[], take_over).is_none());
    }

    #[test]
    fn a_kept_percent_is_given_only_for_a_usual_outage_in_the_small_hours() {
        let mut samples = Vec::new();
        let mut moment = at(20, 0, 0);
        while moment < at(27, 0, 0) {
            let off = matches!(moment.hour(), 4 | 15);
            samples.push(history::Sample {
                at: moment,
                load_w: Some(300.0),
                pv_w: None,
                soc: Some(60.0),
                battery_a: None,
                battery_v: Some(52.0),
                grid_on: Some(!off),
                grid_basis: String::new(),
                mode: None,
                source: String::new(),
            });
            moment += chrono::Duration::minutes(5);
        }
        let mut context = ctx(at(27, 13, 0));
        context.profile = history::night_profile(&samples, context.clock.night(), HISTORY_NIGHTS);
        context.samples = samples;
        let usual = usual_outage_status(&context, &reading(60.0, SOLAR_MODE, 300.0), &AutomationConfig { battery_source: BatterySource::Ble, ..AutomationConfig::default() });
        assert_eq!(usual.iter().map(|outage| (outage.from.as_str(), outage.keep_soc.is_some())).collect::<Vec<_>>(), vec![("04:00", true), ("15:00", false)]);
    }

    #[test]
    fn the_outage_window_reaches_back_fourteen_nights_while_the_listed_outages_stay_at_seven() {
        let mut samples = grid_off(at(14, 1, 0), 276);
        samples.extend(grid_off(at(24, 2, 0), 30));
        let context = Context::build(clock(at(26, 20, 3)), 31.5, samples, None, &night_config());
        assert_eq!(context.outages.len(), 1);
        assert_eq!(context.long_outages.len(), 2);
        let take_over = (context.clock.sunrise_today + context.clock.morning_buffer).time();
        let longest = longest_outage_before_sun(&context.long_outages, take_over).unwrap();
        assert_eq!(longest.start, at(14, 1, 0));
        let input = build_night_input(
            &context,
            &evening_reading(84.0),
            &EngineMemory::default(),
            &night_config(),
            84.0,
            5.0,
            true,
        );
        assert_eq!(input.outage_window_days, 14);
        assert_eq!(input.longest_outage.unwrap().before_sun_hours, 4.6);
        assert_eq!(input.outages.len(), 1);
    }

    async fn esp32_saying(body: &'static str) -> AutomationConfig {
        let router = axum::Router::new().route("/status", axum::routing::get(move || async move { body }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        AutomationConfig { geyser_esp32_host: host, ..AutomationConfig::default() }
    }

    fn unanswered_800(memory: &mut EngineMemory) {
        let command = GeyserCommand { intent: loads::GeyserIntent::On(800.0), buttons: vec![Button::W800] };
        memory.loads.geyser_sent(&command, at(3, 11, 0), loads::Sent::Unsure);
    }

    #[tokio::test]
    async fn an_app_press_waits_while_the_esp32_shows_the_unanswered_one_went_out() {
        let config = esp32_saying(r#"{"ok":true,"uptime_s":5000,"last_button":"800","last_pressed_s_ago":8}"#).await;
        let mut memory = EngineMemory::default();
        unanswered_800(&mut memory);
        assert!(!clear_to_press(&mut memory, &config, at(3, 11, 0) + chrono::Duration::seconds(12)).await);
        assert!(memory.loads.unsure_press().is_none(), "taken as pressed, so the load check carries on from there");
    }

    #[tokio::test]
    async fn an_app_press_goes_ahead_when_the_esp32_shows_the_unanswered_one_never_took_effect() {
        let config = esp32_saying(r#"{"ok":true,"uptime_s":5000,"last_button":"800","last_pressed_s_ago":600}"#).await;
        let mut memory = EngineMemory::default();
        unanswered_800(&mut memory);
        assert!(clear_to_press(&mut memory, &config, at(3, 11, 0) + chrono::Duration::seconds(12)).await);
        assert!(memory.loads.unsure_press().is_none());
    }

    #[tokio::test]
    async fn an_app_press_waits_while_the_unanswered_one_cannot_be_checked() {
        let config = AutomationConfig { geyser_esp32_host: "127.0.0.1:1".into(), ..AutomationConfig::default() };
        let mut memory = EngineMemory::default();
        unanswered_800(&mut memory);
        assert!(!clear_to_press(&mut memory, &config, at(3, 11, 5)).await);
        assert!(memory.loads.unsure_press().is_some());
    }

    #[tokio::test]
    async fn with_no_unanswered_press_nothing_is_checked() {
        let config = AutomationConfig { geyser_esp32_host: "127.0.0.1:1".into(), ..AutomationConfig::default() };
        assert!(clear_to_press(&mut EngineMemory::default(), &config, at(3, 11, 5)).await);
    }

    struct FakePort {
        calls: StdMutex<Vec<u32>>,
        replies: StdMutex<VecDeque<Result<Option<u32>, String>>>,
    }

    impl FakePort {
        fn new() -> Self {
            Self::scripted(Vec::new())
        }

        fn scripted(replies: Vec<Result<Option<u32>, String>>) -> Self {
            Self { calls: StdMutex::new(Vec::new()), replies: StdMutex::new(replies.into()) }
        }

        fn calls(&self) -> Vec<u32> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl gridcharge::ChargerPort for FakePort {
        fn write_priority(&self, value: u32) -> BoxFuture<'_, Result<Option<u32>, String>> {
            self.calls.lock().unwrap().push(value);
            let reply = self.replies.lock().unwrap().pop_front().unwrap_or(Ok(Some(value)));
            Box::pin(async move { reply })
        }
    }

    fn grid_harness(dry_run: bool) -> Harness {
        let mut h = Harness::new(dry_run);
        h.config.grid_charge_enabled = true;
        h.config.battery_source = BatterySource::Ble;
        h
    }

    fn sleeping_ctx(now: NaiveDateTime, sleeping_w: f64, outage: bool) -> Context {
        let mut context = ctx(now);
        context.profile = NightProfile {
            nights_with_data: 3,
            hourly: (0..24).map(|hour| history::HourLoad { hour, load_w: sleeping_w, nights: 3 }).collect(),
        };
        if outage {
            context.long_outages = vec![Outage { start: at(25, 1, 0), minutes: 300.0, ongoing: false }];
        }
        context
    }

    fn grid_ctx(now: NaiveDateTime) -> Context {
        sleeping_ctx(now, 120.0, true)
    }

    fn with_pv(mut context: Context, watts: impl Fn(u32) -> f64) -> Context {
        let midnight = context.clock.now.date().and_hms_opt(0, 0, 0).unwrap();
        context.today_pv = (0..96)
            .map(|step| {
                let at = midnight + chrono::Duration::minutes(step * 15);
                solar::PvPoint { at, watts: watts(at.hour()) }
            })
            .collect();
        context
    }

    fn grid_reading(soc: f64) -> EngineReading {
        EngineReading { batt_v: Some(25.6), charger_priority: None, utility_charge_a: Some(20.0), ..reading(soc, SOLAR_MODE, 300.0) }
    }

    fn day_reading(soc: f64, pv_w: f64, load_w: f64) -> EngineReading {
        EngineReading { pv_w: Some(pv_w), load_w: Some(load_w), ..grid_reading(soc) }
    }

    async fn grid_step_in(h: &Harness, memory: &mut EngineMemory, reading: &EngineReading, context: &Context, port: &FakePort) -> Option<Duration> {
        let agent = FakeAgent::new(Vec::new());
        let mut reading = reading.clone();
        reading.charger_priority = reading.charger_priority.or(Some(u32::from(memory.grid.real.active)));
        grid_charge_step(&h.engine(&agent), memory, &reading, context, port).await
    }

    async fn grid_step(h: &Harness, memory: &mut EngineMemory, reading: &EngineReading, now: NaiveDateTime, port: &FakePort) -> Option<Duration> {
        grid_step_in(h, memory, reading, &grid_ctx(now), port).await
    }

    async fn grid_release(h: &Harness, memory: &mut EngineMemory, reading: &EngineReading, now: NaiveDateTime, port: &FakePort) -> Option<Duration> {
        let agent = FakeAgent::new(Vec::new());
        grid_charge_release(&h.engine(&agent), memory, reading, now, port).await
    }

    fn alerts(h: &Harness) -> usize {
        h.notifier.importance.lock().unwrap().iter().filter(|importance| **importance == Importance::Alert).count()
    }

    fn grid_rows(h: &Harness) -> Vec<DecisionRow> {
        h.decisions().into_iter().filter(|row| row.mode.starts_with("grid_charge")).collect()
    }

    fn rows_say(rows: &[DecisionRow], text: &str) -> bool {
        rows.iter().any(|row| row.reason.contains(text))
    }

    fn said(h: &Harness, text: &str) -> bool {
        h.notifier.sent.lock().unwrap().iter().any(|body| body.contains(text))
    }

    fn charging(memory: &EngineMemory) -> bool {
        memory.grid.real.active
    }

    fn grid_state(h: &Harness) -> crate::automation::GridChargeState {
        h.state.status.try_lock().unwrap().grid_charge.state
    }

    async fn charging_since_ten_pm(h: &Harness, memory: &mut EngineMemory, port: &FakePort) {
        grid_step(h, memory, &grid_reading(38.0), at(26, 22, 0), port).await;
        assert!(charging(memory));
    }

    #[tokio::test]
    async fn a_night_outage_reserve_shortfall_switches_grid_charging_on_and_records_why() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        let cap = grid_step(&h, &mut memory, &EngineReading { charger_priority: Some(0), ..grid_reading(38.0) }, at(26, 22, 0), &port).await;
        assert_eq!(port.calls(), vec![1]);
        assert_eq!(cap, Some(FAST_TICK), "while the battery monitor hasn't confirmed it");
        assert_eq!(memory.grid.real.target_soc, Some(50.0), "the reserve is 55, the cap 50");
        assert_eq!(memory.grid.real.since, Some(at(26, 22, 0)));
        assert_eq!(memory.grid.real.starts, 1);
        assert!(!memory.grid.real.adopted);
        let rows = grid_rows(&h);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].mode.as_str(), rows[0].reserve_soc, rows[0].applied, rows[0].dry_run), ("grid_charge_on", Some(50.0), true, false));
        assert_eq!(
            rows[0].reason,
            "Charging from the grid to 50% for tonight's outage reserve (limited to 50%) — battery 38%, grid on, about 16%/h"
        );
        let status = h.state.status().await.grid_charge;
        assert_eq!(status.state, crate::automation::GridChargeState::Charging);
        assert_eq!(status.rate_pct_per_hour, Some(16.0));
        assert!(status.text.unwrap().starts_with("Charging from the grid to 50% for tonight's outage reserve (limited to 50%) · about 16%/h · until"));
        assert_eq!(alerts(&h), 0, "starting is routine, in-app only");
    }

    #[tokio::test]
    async fn a_reserve_above_the_cap_charges_to_the_cap_then_stops_without_a_failure_or_a_restart() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        charging_since_ten_pm(&h, &mut memory, &port).await;
        grid_step(&h, &mut memory, &grid_reading(49.0), at(26, 22, 30), &port).await;
        assert_eq!(port.calls(), vec![1]);
        let cap = grid_step(&h, &mut memory, &grid_reading(50.0), at(26, 23, 0), &port).await;
        assert_eq!(port.calls(), vec![1, 0]);
        assert_eq!(cap, None);
        assert!(!charging(&memory));
        assert_eq!(memory.grid.real.failed_on, None, "reaching the cap is not a failure");
        let rows = grid_rows(&h);
        assert_eq!(rows[0].mode, "grid_charge_off");
        assert_eq!(rows[0].reason, "Grid charging off — the battery reached the 50% target; battery 50%");
        assert_eq!(alerts(&h), 0);
        assert_eq!(grid_state(&h), crate::automation::GridChargeState::Off);

        grid_step(&h, &mut memory, &grid_reading(50.0), at(26, 23, 20), &port).await;
        grid_step(&h, &mut memory, &grid_reading(49.5), at(26, 23, 40), &port).await;
        assert_eq!(port.calls(), vec![1, 0], "no restart while it is within a point or two of the cap");
        assert_eq!(h.state.status().await.grid_charge.state, crate::automation::GridChargeState::Off);
    }

    #[tokio::test]
    async fn the_cap_setting_moves_the_target() {
        for (cap, target) in [(40.0, 40.0), (60.0, 55.0)] {
            let mut h = grid_harness(false);
            h.config.grid_charge_max_soc = cap;
            let port = FakePort::new();
            let mut memory = EngineMemory::default();
            charging_since_ten_pm(&h, &mut memory, &port).await;
            assert_eq!(memory.grid.real.target_soc, Some(target), "cap {cap}");
            let stop_at = target;
            grid_step(&h, &mut memory, &grid_reading(stop_at), at(26, 23, 0), &port).await;
            assert_eq!(port.calls(), vec![1, 0]);
        }
    }

    fn dark_noon() -> Context {
        with_pv(sleeping_ctx(at(26, 12, 0), 40.0, true), |hour| if (12..14).contains(&hour) { 200.0 } else { 0.0 })
    }

    #[tokio::test]
    async fn a_dark_day_low_battery_charges_to_the_reserve_when_the_sun_left_cannot_lift_it() {
        let mut h = grid_harness(false);
        h.config.pv_array_watts = 3000.0;
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        grid_step_in(&h, &mut memory, &day_reading(26.0, 200.0, 100.0), &dark_noon(), &port).await;
        assert_eq!(port.calls(), vec![1]);
        assert_eq!(memory.grid.real.target_soc, Some(47.0), "the reserve is under the cap, so it is the target");
        assert!(rows_say(&grid_rows(&h), "sun left today can't lift the battery"));
    }

    #[tokio::test]
    async fn a_sunny_day_starting_at_thirty_percent_does_not_charge_from_the_grid() {
        let mut h = grid_harness(false);
        h.config.pv_array_watts = 3000.0;
        let port = FakePort::new();
        let sunny = with_pv(sleeping_ctx(at(26, 12, 0), 40.0, true), |hour| if (8..17).contains(&hour) { 3000.0 } else { 0.0 });
        grid_step_in(&h, &mut EngineMemory::default(), &day_reading(30.0, 100.0, 300.0), &sunny, &port).await;
        assert!(port.calls().is_empty(), "the projection reaches the reserve");
        let unknown = sleeping_ctx(at(26, 12, 0), 40.0, true);
        grid_step_in(&h, &mut EngineMemory::default(), &day_reading(30.0, 0.0, 300.0), &unknown, &port).await;
        assert!(port.calls().is_empty(), "no pv curve: not allowed by day");
    }

    #[tokio::test]
    async fn an_evening_at_eighty_four_percent_does_not_charge() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let context = sleeping_ctx(at(26, 20, 3), 40.0, true);
        grid_step_in(&h, &mut EngineMemory::default(), &grid_reading(84.0), &context, &port).await;
        assert!(port.calls().is_empty());
    }

    #[tokio::test]
    async fn a_refill_minimum_above_the_outage_reserve_keeps_solar_mode_and_never_charges() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let context = sleeping_ctx(at(26, 22, 0), 40.0, true);
        let reading = grid_reading(40.0);
        let need = gridcharge::grid_need(&context, &reading, &h.config, Window::Night, None).unwrap();
        assert!(need.critical_soc.unwrap() < 40.0, "{:?}", need.critical_soc);
        grid_step_in(&h, &mut EngineMemory::default(), &reading, &context, &port).await;
        assert!(port.calls().is_empty());
    }

    #[tokio::test]
    async fn with_no_recorded_outage_nothing_is_charged_however_low_the_battery_is() {
        let h = grid_harness(false);
        let port = FakePort::new();
        grid_step_in(&h, &mut EngineMemory::default(), &grid_reading(21.0), &sleeping_ctx(at(26, 22, 0), 120.0, false), &port).await;
        assert!(port.calls().is_empty());
    }

    #[tokio::test]
    async fn a_late_grid_return_with_few_hours_left_does_not_charge() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut context = grid_ctx(at(27, 6, 10));
        context.clock.morning_buffer = chrono::Duration::hours(2);
        grid_step_in(&h, &mut EngineMemory::default(), &grid_reading(38.0), &context, &port).await;
        assert!(port.calls().is_empty());
    }

    #[tokio::test]
    async fn spare_sun_by_day_stops_a_grid_charge() {
        let mut h = grid_harness(false);
        h.config.pv_array_watts = 3000.0;
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        grid_step_in(&h, &mut memory, &day_reading(26.0, 200.0, 100.0), &dark_noon(), &port).await;
        assert!(charging(&memory));
        let later = with_pv(sleeping_ctx(at(26, 12, 30), 40.0, true), |hour| if (12..14).contains(&hour) { 200.0 } else { 0.0 });
        grid_step_in(&h, &mut memory, &day_reading(30.0, 150.0, 100.0), &later, &port).await;
        assert!(charging(&memory), "50 W spare is not enough");
        grid_step_in(&h, &mut memory, &day_reading(31.0, 600.0, 300.0), &later, &port).await;
        assert_eq!(port.calls(), vec![1, 0]);
        assert!(!charging(&memory));
        assert!(rows_say(&grid_rows(&h), "spare sun"));
    }

    #[tokio::test]
    async fn the_peak_window_pauses_charging_unless_the_battery_is_nearly_empty() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        grid_step(&h, &mut memory, &grid_reading(38.0), at(26, 19, 0), &port).await;
        assert!(port.calls().is_empty());
        let status = h.state.status().await.grid_charge;
        assert_eq!(status.state, crate::automation::GridChargeState::PausedPeak);
        assert_eq!(status.text.as_deref(), Some("Grid charging paused: peak hours until 10 PM"));

        grid_step(&h, &mut memory, &grid_reading(25.0), at(26, 19, 5), &port).await;
        assert_eq!(port.calls(), vec![1], "min 20 + 5: charging despite the peak");
        assert!(rows_say(&grid_rows(&h), "in peak hours because the battery is at 25%"));

        grid_step(&h, &mut memory, &grid_reading(26.0), at(26, 19, 10), &port).await;
        assert_eq!(port.calls(), vec![1, 0], "the battery is high enough to wait for the peak to pass");
        assert_eq!(grid_state(&h), crate::automation::GridChargeState::PausedPeak);
        assert!(rows_say(&grid_rows(&h), "peak hours 6–10 PM avoided"));

        grid_step(&h, &mut memory, &grid_reading(26.0), at(26, 22, 0), &port).await;
        assert_eq!(port.calls(), vec![1, 0, 1], "after the peak it charges again");
    }

    #[tokio::test]
    async fn with_the_grid_off_an_active_charge_waits_then_stops_after_the_plan_end() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        charging_since_ten_pm(&h, &mut memory, &port).await;
        let off = EngineReading { grid: GridStatus { on: Some(false), ..grid_reading(40.0).grid }, ..grid_reading(40.0) };
        let cap = grid_step(&h, &mut memory, &off, at(27, 1, 0), &port).await;
        assert_eq!(cap, Some(gridcharge::GRID_ACTIVE_TICK));
        assert!(charging(&memory));
        assert_eq!(port.calls(), vec![1]);
        let status = h.state.status().await.grid_charge;
        assert_eq!(status.state, crate::automation::GridChargeState::WaitingForGrid);
        assert_eq!(status.text.as_deref(), Some("Waiting for the grid to come back — charging to 50%"));

        grid_step(&h, &mut memory, &off, at(27, 6, 0), &port).await;
        assert_eq!(port.calls(), vec![1, 0]);
        assert!(!charging(&memory));
    }

    fn battery_at(memory: &mut EngineMemory, priority: u32, soc: f64) -> EngineReading {
        memory.grid.startup_pending = false;
        EngineReading { charger_priority: Some(priority), ..grid_reading(soc) }
    }

    #[tokio::test]
    async fn a_charge_the_user_started_is_adopted_and_stopped_at_the_cap() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        let quiet = sleeping_ctx(at(26, 19, 0), 120.0, false);
        let mut reading = EngineReading { battery_a: Some(16.0), ..battery_at(&mut memory, 1, 20.0) };
        grid_step_in(&h, &mut memory, &reading, &quiet, &port).await;
        assert!(port.calls().is_empty(), "adopting writes nothing");
        assert!(charging(&memory));
        assert!(memory.grid.real.adopted);
        assert_eq!(memory.grid.real.target_soc, Some(50.0));
        assert_eq!(memory.grid.real.end, Some(at(27, 7, 0)));
        assert_eq!(memory.grid.real.reason.as_deref(), Some("charging you started"));
        let rows = grid_rows(&h);
        assert_eq!((rows[0].mode.as_str(), rows[0].reserve_soc, rows[0].applied), ("grid_charge_on", Some(50.0), true));
        assert_eq!(rows[0].reason, "Charging you started: kept going to 50%");
        assert_eq!(alerts(&h), 0);
        let status = h.state.status().await.grid_charge;
        assert_eq!(status.state, crate::automation::GridChargeState::Charging);
        assert!(status.text.unwrap().starts_with("Charging you started: kept going to 50% · about 16%/h"));

        let quiet_later = sleeping_ctx(at(26, 19, 30), 120.0, false);
        reading = EngineReading { battery_a: Some(16.0), ..grid_reading(36.0) };
        grid_step_in(&h, &mut memory, &reading, &quiet_later, &port).await;
        assert!(charging(&memory), "the peak window and the missing outage reserve do not matter to it");
        assert!(port.calls().is_empty());

        let done = sleeping_ctx(at(26, 20, 0), 120.0, false);
        grid_step_in(&h, &mut memory, &EngineReading { battery_a: Some(16.0), ..grid_reading(50.0) }, &done, &port).await;
        assert_eq!(port.calls(), vec![0]);
        assert!(!charging(&memory));
        assert!(!memory.grid.real.adopted);
        assert_eq!(grid_rows(&h)[0].reason, "Grid charging off — the battery reached the 50% target; battery 50%");
    }

    #[tokio::test]
    async fn a_setting_left_on_above_the_cap_is_switched_off_at_once() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        let reading = battery_at(&mut memory, 1, 62.0);
        grid_step(&h, &mut memory, &reading, at(26, 22, 0), &port).await;
        assert_eq!(port.calls(), vec![0]);
        assert!(!charging(&memory));
        assert!(rows_say(&grid_rows(&h), "past the 50% limit"));
        grid_step(&h, &mut memory, &EngineReading { charger_priority: Some(1), ..grid_reading(62.0) }, at(26, 22, 1), &port).await;
        assert_eq!(port.calls(), vec![0, 0], "still showing on within the settle time: switched off again, never adopted");
        assert!(!charging(&memory));
    }

    #[tokio::test]
    async fn adoption_is_skipped_for_dry_run_and_when_the_feature_or_automation_is_off() {
        let on = EngineReading { charger_priority: Some(1), ..grid_reading(20.0) };

        let dry = grid_harness(true);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        grid_step(&dry, &mut memory, &on, at(26, 22, 0), &port).await;
        assert!(port.calls().is_empty());
        assert!(!charging(&memory) && !memory.grid.sim.adopted);

        let off = Harness::new(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        grid_release(&off, &mut memory, &on, at(26, 22, 0), &port).await;
        assert!(port.calls().is_empty());
        assert!(!charging(&memory));
        assert!(grid_rows(&off).is_empty());
    }

    #[tokio::test]
    async fn an_adopted_charge_ends_when_the_user_turns_it_off_and_is_not_adopted_again_right_after_our_stop() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        let quiet = |minutes: i64| sleeping_ctx(at(26, 22, 0) + chrono::Duration::minutes(minutes), 120.0, false);
        let started = EngineReading { battery_a: Some(16.0), charger_priority: Some(1), ..grid_reading(20.0) };
        grid_step_in(&h, &mut memory, &started, &quiet(0), &port).await;
        assert!(memory.grid.real.adopted);
        grid_step_in(&h, &mut memory, &EngineReading { charger_priority: Some(0), ..started.clone() }, &quiet(10), &port).await;
        assert!(!charging(&memory));
        assert!(port.calls().is_empty(), "the user stopped it: no write");

        let again = FakePort::new();
        let mut memory = EngineMemory::default();
        grid_step_in(&h, &mut memory, &started, &quiet(0), &again).await;
        grid_step_in(&h, &mut memory, &EngineReading { battery_a: Some(16.0), ..grid_reading(50.0) }, &quiet(30), &again).await;
        assert_eq!(again.calls(), vec![0]);
        grid_step_in(&h, &mut memory, &EngineReading { battery_a: Some(16.0), charger_priority: Some(1), ..grid_reading(30.0) }, &quiet(31), &again).await;
        assert!(!charging(&memory), "a stale reading within two minutes of our stop is not a new charge");
        assert_eq!(again.calls(), vec![0]);
    }

    #[tokio::test]
    async fn an_adopted_charge_stops_at_its_twelve_hour_end_and_when_automation_is_switched_off() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        let started = EngineReading { battery_a: Some(16.0), charger_priority: Some(1), ..grid_reading(20.0) };
        grid_step_in(&h, &mut memory, &started, &sleeping_ctx(at(26, 22, 0), 120.0, false), &port).await;
        grid_step_in(&h, &mut memory, &EngineReading { battery_a: Some(16.0), ..grid_reading(30.0) }, &sleeping_ctx(at(27, 10, 0), 120.0, false), &port).await;
        assert_eq!(port.calls(), vec![0]);
        assert!(!charging(&memory));

        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        grid_step_in(&h, &mut memory, &started, &sleeping_ctx(at(26, 22, 0), 120.0, false), &port).await;
        grid_release(&h, &mut memory, &grid_reading(25.0), at(26, 22, 30), &port).await;
        assert_eq!(port.calls(), vec![0]);
        assert!(!charging(&memory));
    }

    #[tokio::test]
    async fn an_adopted_charge_the_battery_monitor_never_sees_is_stopped_with_one_alert() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        let flat = |soc: f64| EngineReading { battery_a: Some(0.1), ..grid_reading(soc) };
        grid_step_in(&h, &mut memory, &EngineReading { charger_priority: Some(1), ..flat(20.0) }, &sleeping_ctx(at(26, 22, 0), 120.0, false), &port).await;
        for minute in 1..=12 {
            grid_step_in(&h, &mut memory, &flat(20.0), &sleeping_ctx(at(26, 22, 0) + chrono::Duration::minutes(minute), 120.0, false), &port).await;
        }
        assert_eq!(port.calls(), vec![0]);
        assert!(!charging(&memory));
        assert_eq!(alerts(&h), 1);
    }

    #[tokio::test]
    async fn a_start_the_inverter_does_not_confirm_is_retried_once_then_fails_with_one_alert() {
        let h = grid_harness(false);
        let port = FakePort::scripted(vec![Ok(Some(0)), Ok(Some(0))]);
        let mut memory = EngineMemory::default();
        let reading = EngineReading { charger_priority: Some(0), ..grid_reading(38.0) };
        grid_step(&h, &mut memory, &reading, at(26, 22, 0), &port).await;
        assert_eq!(port.calls(), vec![1, 1]);
        assert!(!charging(&memory));
        assert_eq!(memory.grid.real.failed_on, Some(at(26, 0, 0).date()));
        assert_eq!(alerts(&h), 1);
        let status = h.state.status().await.grid_charge;
        assert_eq!(status.state, crate::automation::GridChargeState::Failed);
        assert_eq!(status.text.as_deref(), Some("Grid charging failed (the inverter did not accept the setting)"));

        grid_step(&h, &mut memory, &reading, at(26, 22, 20), &port).await;
        assert_eq!(port.calls(), vec![1, 1], "no retry storm");
        assert_eq!(alerts(&h), 1);

        grid_step(&h, &mut memory, &reading, at(27, 22, 0), &port).await;
        assert_eq!(port.calls(), vec![1, 1, 1], "the next night is a fresh start");
    }

    #[tokio::test]
    async fn a_start_that_cannot_be_read_back_is_put_back_to_solar_if_it_shows_up_on() {
        let h = grid_harness(false);
        let port = FakePort::scripted(vec![Err("offline".into()), Err("offline".into())]);
        let mut memory = EngineMemory::default();
        grid_step(&h, &mut memory, &EngineReading { charger_priority: Some(0), ..grid_reading(38.0) }, at(26, 22, 0), &port).await;
        assert_eq!(port.calls(), vec![1, 1]);
        assert!(memory.grid.release_pending);
        grid_step(&h, &mut memory, &EngineReading { charger_priority: Some(1), ..grid_reading(38.0) }, at(26, 22, 1), &port).await;
        assert_eq!(port.calls(), vec![1, 1, 0], "the inverter took the write after all: back to Solar, not adopted");
        assert!(!charging(&memory));
        assert!(!memory.grid.release_pending);
    }

    #[tokio::test]
    async fn a_start_that_works_on_the_second_try_counts_as_a_start() {
        let h = grid_harness(false);
        let port = FakePort::scripted(vec![Ok(Some(0)), Ok(Some(1))]);
        let mut memory = EngineMemory::default();
        charging_since_ten_pm(&h, &mut memory, &port).await;
        assert_eq!(port.calls(), vec![1, 1]);
        assert_eq!(alerts(&h), 0);
    }

    #[tokio::test]
    async fn a_failed_stop_keeps_the_charge_and_retries_on_the_next_tick_with_one_alert() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        charging_since_ten_pm(&h, &mut memory, &port).await;
        *port.replies.lock().unwrap() = VecDeque::from([Err("offline".to_string()), Ok(Some(1))]);
        let cap = grid_step(&h, &mut memory, &grid_reading(51.0), at(26, 23, 0), &port).await;
        assert_eq!(port.calls(), vec![1, 0, 0]);
        assert!(charging(&memory), "the inverter may still be at 1");
        assert_eq!(cap, Some(FAST_TICK));
        assert_eq!(alerts(&h), 1);

        *port.replies.lock().unwrap() = VecDeque::from([Err("offline".to_string()), Err("offline".to_string())]);
        grid_step(&h, &mut memory, &grid_reading(51.0), at(26, 23, 1), &port).await;
        assert!(charging(&memory));
        assert_eq!(alerts(&h), 1, "one alert for the same trouble");

        grid_step(&h, &mut memory, &grid_reading(51.0), at(26, 23, 2), &port).await;
        assert!(!charging(&memory));
        assert_eq!(port.calls().last(), Some(&0));
        assert_eq!(alerts(&h), 1);
    }

    async fn run_minutes(h: &Harness, memory: &mut EngineMemory, port: &FakePort, battery_a: f64, pv_w: f64, minutes: i64) {
        for minute in 1..=minutes {
            let at = at(26, 22, 0) + chrono::Duration::minutes(minute);
            let reading = EngineReading { battery_a: Some(battery_a), pv_w: Some(pv_w), ..grid_reading(40.0) };
            grid_step(h, memory, &reading, at, port).await;
        }
    }

    #[tokio::test]
    async fn charging_the_battery_monitor_never_sees_is_stopped_once_with_one_alert_and_not_restarted() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        charging_since_ten_pm(&h, &mut memory, &port).await;
        run_minutes(&h, &mut memory, &port, 0.2, 0.0, 9).await;
        assert!(charging(&memory), "not before 10 minutes");
        run_minutes(&h, &mut memory, &port, 0.2, 0.0, 12).await;
        assert_eq!(port.calls(), vec![1, 0]);
        assert!(!charging(&memory));
        assert_eq!(alerts(&h), 1);
        assert!(said(&h, "Grid charging not seen on the battery monitor, stopped for tonight"));
        let status = h.state.status().await.grid_charge;
        assert_eq!(status.state, crate::automation::GridChargeState::NotSeen);
        assert_eq!(status.text.as_deref(), Some("Grid charging not seen on the battery monitor, stopped for tonight"));

        for minute in [30, 60, 120] {
            grid_step(&h, &mut memory, &EngineReading { charger_priority: Some(0), ..grid_reading(38.0) }, at(26, 22, 0) + chrono::Duration::minutes(minute), &port).await;
        }
        assert_eq!(port.calls(), vec![1, 0], "no restart that night");
        assert_eq!(alerts(&h), 1);
        assert_eq!(memory.grid.real.failed_on, Some(at(26, 0, 0).date()));
    }

    #[tokio::test]
    async fn charging_the_battery_monitor_sees_is_kept_and_its_rate_remembered_only_without_sun() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        charging_since_ten_pm(&h, &mut memory, &port).await;
        run_minutes(&h, &mut memory, &port, 16.1, 0.0, 12).await;
        assert!(charging(&memory));
        assert!(memory.grid.verified);
        assert_eq!(port.calls(), vec![1]);
        let measured = memory.grid.real.measured_charge_a.unwrap();
        assert!((measured - 16.1).abs() < 1e-9, "{measured}");
        let cap = grid_step(&h, &mut memory, &EngineReading { battery_a: Some(16.1), ..grid_reading(41.0) }, at(26, 22, 14), &port).await;
        assert_eq!(cap, Some(gridcharge::GRID_ACTIVE_TICK), "no fast ticks once it is confirmed");

        let sunny = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        charging_since_ten_pm(&sunny, &mut memory, &port).await;
        run_minutes(&sunny, &mut memory, &port, 18.0, 800.0, 12).await;
        assert!(memory.grid.verified);
        assert_eq!(memory.grid.real.measured_charge_a, None, "the sun was charging too");
    }

    #[tokio::test]
    async fn a_remembered_rate_sizes_the_plan() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        memory.grid.real.measured_charge_a = Some(15.0);
        grid_step(&h, &mut memory, &EngineReading { charger_priority: Some(0), ..grid_reading(38.0) }, at(26, 22, 0), &port).await;
        assert!(rows_say(&grid_rows(&h), "about 15%/h (measured)"));
    }

    #[tokio::test]
    async fn dry_run_writes_nothing_but_records_and_simulates_the_charge() {
        let h = grid_harness(true);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        grid_step(&h, &mut memory, &grid_reading(38.0), at(26, 22, 0), &port).await;
        assert!(port.calls().is_empty());
        assert!(memory.grid.sim.active);
        assert!(!memory.grid.real.active, "simulated state never reaches the saved one");
        let rows = grid_rows(&h);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].mode.as_str(), rows[0].applied, rows[0].dry_run), ("grid_charge_on", false, true));
        assert!(said(&h, "[Dry run] Would switch grid charging on"));
        assert!(h.state.status().await.grid_charge.simulated);

        grid_step(&h, &mut memory, &grid_reading(38.0), at(26, 22, 30), &port).await;
        assert!((memory.grid.sim_gain - 8.0).abs() < 1e-9, "{}", memory.grid.sim_gain);
        grid_step(&h, &mut memory, &grid_reading(38.0), at(26, 23, 0), &port).await;
        assert!(port.calls().is_empty());
        assert!(!memory.grid.sim.active, "the simulated charge reached its target");
        assert_eq!(grid_rows(&h)[0].mode, "grid_charge_off");
        assert!(!grid_rows(&h)[0].applied);
        assert_eq!(memory.grid.real, SavedGridCharge::default());
    }

    #[tokio::test]
    async fn switching_automation_off_while_charging_switches_grid_charging_off() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        charging_since_ten_pm(&h, &mut memory, &port).await;
        let cap = grid_release(&h, &mut memory, &grid_reading(41.0), at(26, 22, 30), &port).await;
        assert_eq!(port.calls(), vec![1, 0]);
        assert_eq!(cap, None);
        assert!(!charging(&memory));
        assert_eq!(grid_state(&h), crate::automation::GridChargeState::Off);
        assert!(rows_say(&grid_rows(&h), "automation no longer manages grid charging"));

        grid_release(&h, &mut memory, &grid_reading(41.0), at(26, 22, 31), &port).await;
        assert_eq!(port.calls(), vec![1, 0], "nothing more to release");
    }

    #[tokio::test]
    async fn a_release_that_fails_is_retried() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        charging_since_ten_pm(&h, &mut memory, &port).await;
        *port.replies.lock().unwrap() = VecDeque::from([Err("offline".to_string()), Err("offline".to_string())]);
        assert_eq!(grid_release(&h, &mut memory, &grid_reading(41.0), at(26, 22, 30), &port).await, Some(FAST_TICK));
        assert!(charging(&memory));
        grid_release(&h, &mut memory, &grid_reading(41.0), at(26, 22, 31), &port).await;
        assert!(!charging(&memory));
    }

    #[tokio::test]
    async fn sbg_mode_blocks_a_start_and_stops_a_charge() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        let on_battery = EngineReading { mode: Some(SBG_MODE), charger_priority: Some(0), ..grid_reading(38.0) };
        grid_step(&h, &mut memory, &on_battery, at(26, 22, 0), &port).await;
        assert!(port.calls().is_empty());

        charging_since_ten_pm(&h, &mut memory, &port).await;
        grid_step(&h, &mut memory, &EngineReading { mode: Some(SBG_MODE), ..grid_reading(40.0) }, at(26, 22, 30), &port).await;
        assert_eq!(port.calls(), vec![1, 0]);
        assert!(rows_say(&grid_rows(&h), "no longer on Solar output mode"));
    }

    #[tokio::test]
    async fn a_night_plan_that_just_chose_sbg_stops_the_charge_before_the_inverter_shows_it() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        memory.night.effective_mode = Some(SBG_MODE);
        grid_step(&h, &mut memory, &EngineReading { charger_priority: Some(0), ..grid_reading(38.0) }, at(26, 22, 0), &port).await;
        assert!(port.calls().is_empty());
    }

    #[tokio::test]
    async fn a_setting_changed_elsewhere_ends_the_charge_without_a_write_and_is_left_alone() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        charging_since_ten_pm(&h, &mut memory, &port).await;
        let off = |soc: f64| EngineReading { charger_priority: Some(0), ..grid_reading(soc) };
        grid_step(&h, &mut memory, &off(39.0), at(26, 22, 1), &port).await;
        assert!(charging(&memory), "right after our own write the reading may be stale");
        grid_step(&h, &mut memory, &off(39.0), at(26, 22, 10), &port).await;
        assert!(!charging(&memory));
        assert_eq!(port.calls(), vec![1], "no write");
        assert!(said(&h, "changed outside the app"));

        grid_step(&h, &mut memory, &off(38.0), at(26, 23, 30), &port).await;
        assert_eq!(port.calls(), vec![1], "the app doesn't fight a hand change for the night");
        assert!(h.state.status().await.grid_charge.text.unwrap().contains("switched off by hand"));
    }

    #[tokio::test]
    async fn a_restart_during_a_charge_continues_it() {
        let h = grid_harness(false);
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        memory.grid.real = SavedGridCharge {
            active: true,
            since: Some(at(26, 22, 0)),
            target_soc: Some(50.0),
            reason: Some("tonight's outage reserve".into()),
            started_soc: Some(38.0),
            end: Some(at(27, 6, 0)),
            starts: 1,
            starts_night: Some(at(26, 0, 0).date()),
            ..SavedGridCharge::default()
        };
        memory.grid.startup_pending = true;
        let cap = grid_step(&h, &mut memory, &grid_reading(44.0), at(26, 23, 30), &port).await;
        assert!(port.calls().is_empty());
        assert!(charging(&memory));
        assert_eq!(cap, Some(FAST_TICK), "the monitor check starts over after a restart");
        assert_eq!(grid_state(&h), crate::automation::GridChargeState::Charging);

        let mut stale = EngineMemory::default();
        stale.grid.real = memory.grid.real.clone();
        grid_step(&h, &mut stale, &grid_reading(44.0), at(27, 7, 0), &port).await;
        assert_eq!(port.calls(), vec![0], "a charge that outlived its plan is stopped");

        let mut gone = EngineMemory::default();
        gone.grid.real = memory.grid.real.clone();
        gone.grid.startup_pending = true;
        let off = FakePort::new();
        grid_step(&h, &mut gone, &EngineReading { charger_priority: Some(0), ..grid_reading(44.0) }, at(26, 23, 30), &off).await;
        assert!(!charging(&gone), "the setting was already off at start");
        assert_eq!(gone.grid.real.user_off_on, None);
        assert!(off.calls().is_empty());
    }

    #[tokio::test]
    async fn an_ai_plan_takes_precedence_until_it_expires_but_only_inside_the_allowed_set() {
        let plan = |on: bool, target: f64, until: NaiveDateTime| gridcharge::AiGridPlan {
            on,
            target_soc: target,
            valid_until: until,
            reason: "a storm is forecast".into(),
            model: Some("test-model".into()),
        };
        let down = |soc: f64| EngineReading { charger_priority: Some(0), ..grid_reading(soc) };

        let mut h = grid_harness(false);
        h.config.grid_charge_max_soc = 70.0;
        let port = FakePort::new();
        let mut memory = EngineMemory::default();
        memory.grid.ai_plan = Some(plan(true, 57.0, at(27, 6, 0)));
        grid_step(&h, &mut memory, &down(54.0), at(26, 22, 0), &port).await;
        assert_eq!(port.calls(), vec![1], "the AI wants it though the code rule alone would wait");
        assert_eq!(memory.grid.real.target_soc, Some(57.0));
        let rows = grid_rows(&h);
        assert_eq!(rows[0].model.as_deref(), Some("test-model"));
        assert!(rows[0].reason.contains("the AI's plan (a storm is forecast)"));

        let h = grid_harness(false);
        let off = FakePort::new();
        let mut memory = EngineMemory::default();
        memory.grid.ai_plan = Some(plan(false, 55.0, at(27, 6, 0)));
        grid_step(&h, &mut memory, &down(38.0), at(26, 22, 0), &off).await;
        assert!(off.calls().is_empty(), "the AI's off beats the code rule while its plan stands");

        let expired = FakePort::new();
        let mut memory = EngineMemory::default();
        memory.grid.ai_plan = Some(plan(false, 55.0, at(26, 21, 59)));
        grid_step(&h, &mut memory, &down(38.0), at(26, 22, 0), &expired).await;
        assert_eq!(expired.calls(), vec![1], "an expired plan hands the decision back to the code");
        assert!(memory.grid.ai_plan.is_none());

        let capped = FakePort::new();
        let mut memory = EngineMemory::default();
        memory.grid.ai_plan = Some(plan(true, 90.0, at(27, 6, 0)));
        grid_step(&h, &mut memory, &down(30.0), at(26, 22, 0), &capped).await;
        assert_eq!(memory.grid.real.target_soc, Some(50.0), "the AI cannot go above the cap");

        let nothing_missing = FakePort::new();
        let mut memory = EngineMemory::default();
        memory.grid.ai_plan = Some(plan(true, 60.0, at(27, 6, 0)));
        grid_step(&h, &mut memory, &down(70.0), at(26, 22, 0), &nothing_missing).await;
        assert!(nothing_missing.calls().is_empty(), "the code ignores an on when the battery is not critical");

        let no_outage = FakePort::new();
        let mut memory = EngineMemory::default();
        memory.grid.ai_plan = Some(plan(true, 50.0, at(27, 6, 0)));
        grid_step_in(&h, &mut memory, &down(25.0), &sleeping_ctx(at(26, 22, 0), 120.0, false), &no_outage).await;
        assert!(no_outage.calls().is_empty(), "no recorded outage: the AI cannot start a charge either");
    }

    #[test]
    fn grid_decision_rows_do_not_count_as_the_days_switches() {
        let h = Harness::new(false);
        let now = at(26, 12, 0);
        for (mode, applied) in [("grid_charge_on", true), ("grid_charge_off", true), ("solar", true)] {
            h.state
                .history
                .append_decision(&DecisionRow {
                    at: now - chrono::Duration::minutes(10),
                    window: "day".into(),
                    mode: mode.into(),
                    reserve_soc: None,
                    recheck_minutes: None,
                    confidence: None,
                    dry_run: false,
                    applied,
                    reason: "test".into(),
                    model: None,
                })
                .unwrap();
        }
        let decisions = h.decisions();
        let input = build_day_input(&ctx(now), &reading(80.0, SOLAR_MODE, 300.0), &DayMemory::default(), Sky::Dark, 20, &decisions, &h.config);
        let modes: Vec<&str> = input.today_switches.iter().map(|row| row.mode.as_str()).collect();
        assert_eq!(modes, vec!["solar"]);
    }

    fn plan_with_grid(mode: &str, reserve: f64, on: bool, target: f64) -> Result<agent::NightPlan, String> {
        plan(mode, reserve, 60.0).map(|plan| agent::NightPlan { grid_charge: Some(agent::GridChargeAnswer { on, target_soc: target }), ..plan })
    }

    fn night_grid_harness() -> Harness {
        let mut h = grid_harness(true);
        h.config.battery_source = BatterySource::Inverter;
        h
    }

    async fn night_grid(h: &Harness, agent: &FakeAgent, memory: &mut EngineMemory, soc: f64, context: &Context) {
        night_tick(&h.engine(agent), memory, &grid_reading(soc), context).await;
    }

    fn first_problems(agent: &FakeAgent, call: usize) -> Vec<String> {
        agent.night_inputs.lock().unwrap()[call].problems.clone()
    }

    fn night_brief(h: &Harness, memory: &EngineMemory, soc: f64, context: &Context) -> Option<agent::GridChargeBrief> {
        build_night_input(context, &grid_reading(soc), memory, &h.config, soc, 5.0, true).grid_charge
    }

    #[test]
    fn the_night_brief_carries_the_cap_the_rate_the_peak_window_and_why_charging_is_blocked() {
        let h = night_grid_harness();
        let mut memory = night_memory();
        memory.grid.real.measured_charge_a = Some(12.0);
        let brief = night_brief(&h, &memory, 38.0, &grid_ctx(at(26, 22, 0))).unwrap();
        assert!(brief.enabled && brief.allowed, "{brief:?}");
        assert_eq!(brief.blocked_reason, None);
        assert_eq!((brief.required_soc, brief.max_target_soc, brief.shortfall_pct), (50.0, 50.0, 12.0));
        assert!(brief.outage_reserve_soc.is_some_and(|reserve| reserve > 50.0), "{brief:?}");
        assert_eq!((brief.rate_pct_per_hour, brief.rate_measured), (12.0, true));
        assert_eq!(brief.peak_window.as_deref(), Some("18:00–22:00"));
        assert!(!brief.in_peak_now && brief.peak_ends_at.is_none());
        assert_eq!((brief.grid_on, brief.charging_now, brief.failed_tonight, brief.sun_can_fix), (Some(true), false, false, None));

        let unmeasured = night_brief(&h, &night_memory(), 38.0, &grid_ctx(at(26, 22, 0))).unwrap();
        assert_eq!((unmeasured.rate_pct_per_hour, unmeasured.rate_measured), (16.0, false), "80% of the 20 A utility current");

        let peak = night_brief(&h, &night_memory(), 38.0, &grid_ctx(at(26, 20, 30))).unwrap();
        assert!(!peak.allowed && peak.in_peak_now);
        assert_eq!(peak.peak_ends_at.as_deref(), Some("10 PM"));
        assert_eq!(peak.blocked_reason.as_deref(), Some("peak hours 6–10 PM until 10 PM"));

        let mut failed = night_memory();
        failed.grid.sim.failed_on = Some(at(26, 22, 0).date());
        let failed = night_brief(&h, &failed, 38.0, &grid_ctx(at(26, 22, 0))).unwrap();
        assert!(failed.failed_tonight && !failed.allowed);
        assert_eq!(failed.blocked_reason.as_deref(), Some("already tried tonight and the battery did not charge"));

        let sbg = EngineMemory { night: NightMemory { effective_mode: Some(SBG_MODE), ..NightMemory::default() }, ..night_memory() };
        let sbg = night_brief(&h, &sbg, 38.0, &grid_ctx(at(26, 22, 0))).unwrap();
        assert_eq!(sbg.blocked_reason.as_deref(), Some("battery mode (SBG) is on"));

        let none = night_brief(&h, &night_memory(), 38.0, &sleeping_ctx(at(26, 22, 0), 120.0, false)).unwrap();
        assert_eq!(none.blocked_reason.as_deref(), Some("no outage recorded"));
        assert_eq!((none.required_soc, none.outage_reserve_soc), (0.0, None));
    }

    #[test]
    fn the_brief_is_absent_when_grid_charging_is_off() {
        let mut h = night_grid_harness();
        h.config.grid_charge_enabled = false;
        assert!(night_brief(&h, &night_memory(), 38.0, &grid_ctx(at(26, 22, 0))).is_none());
    }

    #[test]
    fn the_brief_serialises_with_the_names_the_prompt_reads() {
        let h = night_grid_harness();
        let brief = night_brief(&h, &night_memory(), 38.0, &grid_ctx(at(26, 22, 0))).unwrap();
        let json = serde_json::to_value(&brief).unwrap();
        for key in [
            "enabled", "allowed", "blocked_reason", "charging_now", "grid_on", "required_soc", "outage_reserve_soc", "refill_reserve_soc", "shortfall_pct",
            "rate_pct_per_hour", "rate_measured", "hours_left", "reachable_soc", "max_target_soc", "sun_can_fix", "peak_window", "in_peak_now", "peak_ends_at",
            "failed_tonight",
        ] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
    }

    #[test]
    fn an_answer_without_grid_charge_still_parses() {
        let plan: agent::NightPlan = serde_json::from_str(r#"{"mode":"solar","reserve_soc":30,"recheck_minutes":60,"confidence":0.8,"reason":"x"}"#).unwrap();
        assert!(plan.grid_charge.is_none());
        let plan: agent::NightPlan =
            serde_json::from_str(r#"{"mode":"solar","reserve_soc":30,"recheck_minutes":60,"confidence":0.8,"reason":"x","grid_charge":{"on":true,"target_soc":50}}"#).unwrap();
        assert_eq!(plan.grid_charge, Some(agent::GridChargeAnswer { on: true, target_soc: 50.0 }));
    }

    #[tokio::test]
    async fn grid_charging_on_with_no_shortfall_on_a_sunny_day_is_sent_back_then_accepted_off() {
        let h = night_grid_harness();
        let agent = FakeAgent::new(vec![plan_with_grid("solar", 30.0, true, 50.0), plan_with_grid("solar", 30.0, false, 0.0)]);
        let mut memory = night_memory();
        night_grid(&h, &agent, &mut memory, 84.0, &evening_ctx(5.0, 5.0, 300.0)).await;

        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 2);
        let problems = first_problems(&agent, 1);
        assert!(problems.iter().any(|problem| problem.contains("Grid charging can't be on") && problem.contains("no outage is recorded")), "{problems:?}");
        let plan = memory.grid.ai_plan.as_ref().expect("the accepted answer is kept");
        assert!(!plan.on);
        assert_eq!(plan.valid_until, at(26, 21, 5) + chrono::Duration::minutes(60));
        assert_eq!(plan.model.as_deref(), Some("gemini-3.5-flash-lite"));
        let log = night_log_lines(&h);
        assert_eq!((log[0]["fallback"].clone(), log[0]["grid_charge_on"].clone(), log[0]["ai_attempts"].clone()), (false.into(), false.into(), 2.into()));
    }

    #[tokio::test]
    async fn two_wrong_grid_charge_answers_fall_back_to_the_code_rule_and_clear_the_plan() {
        let h = night_grid_harness();
        let agent = FakeAgent::new(vec![plan_with_grid("solar", 30.0, true, 50.0), plan_with_grid("solar", 30.0, true, 50.0)]);
        let mut memory = night_memory();
        memory.grid.ai_plan = Some(gridcharge::AiGridPlan {
            on: true,
            target_soc: 50.0,
            valid_until: at(26, 23, 0),
            reason: "old".into(),
            model: None,
        });
        night_grid(&h, &agent, &mut memory, 84.0, &evening_ctx(5.0, 5.0, 300.0)).await;

        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 2, "retried once, not more");
        assert!(memory.grid.ai_plan.is_none(), "the code rule decides after a fallback");
        let log = night_log_lines(&h);
        assert_eq!(log[0]["fallback"], true);
        assert!(log[0]["grid_charge_on"].is_null());
        assert!(log[0]["problems"].as_array().unwrap().iter().any(|problem| problem.as_str().unwrap().contains("Grid charging can't be on")));
    }

    #[tokio::test]
    async fn grid_charging_off_while_critical_and_allowed_is_sent_back_with_the_numbers_then_accepted_on() {
        let h = night_grid_harness();
        let agent = FakeAgent::new(vec![plan_with_grid("solar", 30.0, false, 0.0), plan_with_grid("solar", 30.0, true, 50.0)]);
        let mut memory = night_memory();
        night_grid(&h, &agent, &mut memory, 45.0, &grid_ctx(at(26, 22, 0))).await;

        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 2);
        let problems = first_problems(&agent, 1);
        assert!(problems.iter().any(|problem| problem.contains("45%") && problem.contains("answer grid_charge on true with target_soc 50")), "{problems:?}");
        let plan = memory.grid.ai_plan.as_ref().unwrap();
        assert!(plan.on);
        assert_eq!(plan.target_soc, 50.0);
        let log = night_log_lines(&h);
        assert_eq!((log[0]["grid_charge_on"].clone(), log[0]["grid_allowed"].clone(), log[0]["grid_required_soc"].clone()), (true.into(), true.into(), 50.0.into()));
    }

    #[tokio::test]
    async fn a_target_above_the_cap_or_below_the_reserve_is_rejected() {
        for target in [60.0, 96.0, 40.0] {
            let h = night_grid_harness();
            let agent = FakeAgent::new(vec![plan_with_grid("solar", 30.0, true, target), plan_with_grid("solar", 30.0, true, 50.0)]);
            let mut memory = night_memory();
            night_grid(&h, &agent, &mut memory, 45.0, &grid_ctx(at(26, 22, 0))).await;

            let problems = first_problems(&agent, 1);
            assert!(problems.iter().any(|problem| problem.contains("target_soc")), "{target}: {problems:?}");
            assert_eq!(memory.grid.ai_plan.as_ref().unwrap().target_soc, 50.0);
        }
    }

    #[tokio::test]
    async fn grid_charging_on_together_with_battery_mode_above_the_reserve_is_rejected() {
        let h = night_grid_harness();
        let agent = FakeAgent::new(vec![plan_with_grid("sbg", 30.0, true, 50.0), plan_with_grid("solar", 30.0, true, 50.0)]);
        let mut memory = night_memory();
        night_grid(&h, &agent, &mut memory, 45.0, &grid_ctx(at(26, 22, 0))).await;

        let problems = first_problems(&agent, 1);
        assert!(problems.iter().any(|problem| problem.contains("only happens in \"solar\" mode")), "{problems:?}");
        assert!(memory.grid.ai_plan.as_ref().unwrap().on);
    }

    #[tokio::test]
    async fn grid_charging_on_while_only_the_peak_window_blocks_it_is_accepted() {
        let h = night_grid_harness();
        let agent = FakeAgent::new(vec![plan_with_grid("solar", 30.0, true, 50.0)]);
        let mut memory = night_memory();
        night_grid(&h, &agent, &mut memory, 45.0, &grid_ctx(at(26, 21, 30))).await;

        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 1);
        assert!(memory.grid.ai_plan.as_ref().unwrap().on);
        let log = night_log_lines(&h);
        assert_eq!(log[0]["grid_allowed"], false);
        assert_eq!(log[0]["grid_blocked_reason"], "peak hours 6–10 PM until 10 PM");
    }

    #[tokio::test]
    async fn a_missing_grid_charge_answer_is_asked_for_once_and_counts_as_off_on_the_retry() {
        let h = night_grid_harness();
        let agent = FakeAgent::new(vec![plan("solar", 30.0, 60.0), plan("solar", 30.0, 60.0)]);
        let mut memory = night_memory();
        night_grid(&h, &agent, &mut memory, 84.0, &evening_ctx(5.0, 5.0, 300.0)).await;

        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 2);
        assert!(first_problems(&agent, 1).iter().any(|problem| problem.starts_with("Answer grid_charge")));
        assert!(!memory.grid.ai_plan.as_ref().unwrap().on);
    }

    #[tokio::test]
    async fn with_grid_charging_switched_off_the_answers_grid_charge_is_ignored() {
        let mut h = night_grid_harness();
        h.config.grid_charge_enabled = false;
        let agent = FakeAgent::new(vec![plan_with_grid("solar", 30.0, true, 80.0)]);
        let mut memory = night_memory();
        night_grid(&h, &agent, &mut memory, 84.0, &evening_ctx(5.0, 5.0, 300.0)).await;

        assert_eq!(agent.night_calls.load(Ordering::SeqCst), 1);
        assert!(agent.night_inputs.lock().unwrap()[0].grid_charge.is_none());
        assert!(memory.grid.ai_plan.is_none());
        let log = night_log_lines(&h);
        assert!(log[0]["grid_charge_on"].is_null() && log[0]["grid_allowed"].is_null());
    }

    #[tokio::test]
    async fn the_december_evening_at_84_percent_never_charges_even_when_the_ai_asks() {
        let h = night_grid_harness();
        let agent = FakeAgent::new(vec![plan_with_grid("solar", 47.0, true, 50.0), plan_with_grid("solar", 47.0, false, 0.0)]);
        let mut memory = night_memory();
        let mut context = grid_ctx(at(26, 21, 5));
        context.long_outages = vec![Outage { start: at(25, 23, 3), minutes: 427.0, ongoing: false }];
        let brief = night_brief(&h, &memory, 84.0, &context).unwrap();
        assert_eq!(brief.shortfall_pct, 0.0);
        assert!(!brief.allowed && brief.outage_reserve_soc.is_some());
        night_grid(&h, &agent, &mut memory, 84.0, &context).await;

        assert!(first_problems(&agent, 1).iter().any(|problem| problem.contains("already at or above")), "{:?}", first_problems(&agent, 1));
        assert!(!memory.grid.ai_plan.as_ref().unwrap().on);
        let port = FakePort::new();
        grid_step_in(&h, &mut memory, &grid_reading(84.0), &context, &port).await;
        assert!(port.calls().is_empty(), "nothing is written to the charger");
        assert!(!charging(&memory) && !memory.grid.sim.active);
    }

    struct FakeEsp32 {
        host: String,
        presses: std::sync::Arc<StdMutex<Vec<String>>>,
        arms: std::sync::Arc<StdMutex<Vec<(String, u32)>>>,
        on: std::sync::Arc<StdMutex<(bool, bool)>>,
    }

    impl FakeEsp32 {
        async fn start() -> FakeEsp32 {
            use axum::extract::Query;
            use axum::routing::{get, post};
            use std::collections::BTreeMap;
            let presses = std::sync::Arc::new(StdMutex::new(Vec::new()));
            let arms = std::sync::Arc::new(StdMutex::new(Vec::new()));
            let on = std::sync::Arc::new(StdMutex::new((false, false)));
            let (pressed, state) = (presses.clone(), on.clone());
            let armed = arms.clone();
            let router = axum::Router::new()
                .route("/status", get(|| async { r#"{"ok":true,"auto_off_supported":true,"auto_off_armed":false}"# }))
                .route(
                    "/press",
                    post(move |Query(params): Query<BTreeMap<String, String>>| {
                        let (pressed, state) = (pressed.clone(), state.clone());
                        async move {
                            let button = params.get("button").cloned().unwrap_or_default();
                            let mut on = state.lock().unwrap();
                            match button.as_str() {
                                "800" => on.0 = !on.0,
                                "1200" => on.1 = !on.1,
                                _ => {}
                            }
                            pressed.lock().unwrap().push(button);
                            r#"{"ok":true}"#
                        }
                    }),
                )
                .route(
                    "/auto-off",
                    post(move |Query(params): Query<BTreeMap<String, String>>| {
                        let armed = armed.clone();
                        async move {
                            let buttons = params.get("buttons").cloned().unwrap_or_default();
                            let minutes = params.get("minutes").and_then(|minutes| minutes.parse().ok()).unwrap_or(0);
                            armed.lock().unwrap().push((buttons, minutes));
                            r#"{"ok":true}"#
                        }
                    }),
                )
                .route("/auto-off/cancel", post(|| async { r#"{"ok":true}"# }));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let host = listener.local_addr().unwrap().to_string();
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            FakeEsp32 { host, presses, arms, on }
        }

        fn house_w(&self, now: NaiveDateTime) -> f64 {
            let on = *self.on.lock().unwrap();
            300.0 + f64::from(chrono::Timelike::minute(&now) % 7) + f64::from(on.0) * 800.0 + f64::from(on.1) * 1200.0
        }
    }

    #[tokio::test]
    async fn a_manual_night_press_goes_through_the_remote_and_the_app_switches_it_off_after_15_minutes() {
        let esp = FakeEsp32::start().await;
        let harness = Harness::new(false);
        let config = AutomationConfig {
            enabled: true,
            dry_run: false,
            geyser_auto_control: true,
            geyser_winter_only: false,
            geyser_esp32_host: esp.host.clone(),
            ..AutomationConfig::default()
        };
        let mut memory = EngineMemory::default();
        let typical = |_: u32| Some(300.0);
        let started = at(10, 22, 50);
        let (request_at, deadline) = (at(10, 23, 0), at(10, 23, 15));
        let mut press_times = Vec::new();
        let mut arm_times = Vec::new();
        let mut now = started;
        while now <= at(10, 23, 59) {
            let load = esp.house_w(now);
            let request = (now == request_at).then_some(loads::GeyserRequest::Switch(loads::GeyserIntent::On(800.0)));
            let input = LoadsInput {
                now,
                daytime: false,
                sunset: at(10, 17, 15),
                soc: Some(80.0),
                rated_ah: 100.0,
                volts: 26.0,
                max_charge_a: Some(60.0),
                charge_a: Some(0.0),
                battery_w: Some(-load),
                pv_w: Some(0.0),
                load_w: Some(load),
                forecast: None,
                pv_ratio: 0.75,
                pv_curve: &[],
                sky_factor: None,
                typical_load: &typical,
                tonight_needs_soc: Some(45.0),
                config: &config,
                water_pending: false,
                geyser_done_on: Some(now.date()),
                geyser_skip_on: None,
                geyser_asks: None,
                ev_skip_on: None,
                hotplate_on: None,
                hotplate_skip_on: None,
                ev_checked_on: None,
                answer: None,
                edits: &[],
                ai_available: false,
                recent: &[],
                ev_reading: None,
                ev_reader_busy: false,
                remote_ready: true,
                end_ready: false,
                geyser_request: request,
                geyser_heard_at: None,
                geyser_heard_button: None,
                appliances: &[],
                namings: &[],
                grid_on: Some(true),
                solar_mode: true,
                no_battery: false,
                press_on_load: false,
                automatic: true,
                topups: loads::TopUpInput::default(),
                auto_off: None,
                smart_load_on: false,
                resume: false,
                boost: loads::GeyserBoost::default(),
                history: &[],
            };
            let step = loads::step(&mut memory.loads, &input);
            if let Some(command) = &step.geyser_command {
                let before_w = load;
                let sent = press_geyser(&harness.state, &config, command, None).await.expect("the press goes out");
                assert_eq!(sent, loads::Sent::Pressed);
                memory.loads.geyser_sent(command, now, sent);
                let check = loads::BatteryCheck { before_w, after_w: esp.house_w(now) };
                memory.loads.geyser_battery_checked(command, check, now, &config);
                press_times.push(now);
            }
            let armed_before = esp.arms.lock().unwrap().len();
            let board = GeyserRemote::new(&esp.host).status().await.ok();
            let belief = memory.loads.lease_belief(now, &config);
            memory
                .lease
                .sync(lease::Sync { host: &esp.host, controlled: true, now, night: true, board, pressed: step.geyser_command.is_some(), belief, evening_run: false })
                .await;
            for (_, minutes) in esp.arms.lock().unwrap().iter().skip(armed_before) {
                arm_times.push((now, *minutes));
            }
            now += chrono::Duration::minutes(2);
        }
        assert_eq!(*esp.presses.lock().unwrap(), vec!["800".to_string(), "800".to_string()], "one press to switch it on, one to switch it off");
        assert_eq!(press_times[0], request_at);
        assert!(press_times[1] >= deadline && press_times[1] <= deadline + chrono::Duration::minutes(6), "{press_times:?}");
        assert_eq!(*esp.on.lock().unwrap(), (false, false));
        assert!(!arm_times.is_empty(), "the ESP32's timer was armed for the run");
        let end = deadline + chrono::Duration::minutes(lease::RUN_MARGIN_MINUTES);
        for (armed_at, minutes) in &arm_times {
            assert!(*armed_at + chrono::Duration::minutes(i64::from(*minutes)) <= end + chrono::Duration::minutes(1), "armed at {armed_at} for {minutes} min runs past {end}");
        }
    }
}
