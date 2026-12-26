use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::process::Stdio;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tauri::Manager;
use tokio::process::Command;

const TIMEOUT: Duration = Duration::from_secs(60);
const RETRY_DELAY: Duration = Duration::from_secs(20);

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("Node.js wasn't found: install it from nodejs.org, or set its location in Settings")]
    NodeNotFound,
    #[error("agent script failed: {0}")]
    ScriptFailed(String),
    #[error("agent script timed out")]
    Timeout,
    #[error("agent io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("agent output was not valid: {0}")]
    Json(#[from] serde_json::Error),
}

impl AgentError {
    /// A short cause the homeowner can act on, for notifications.
    pub fn user_reason(&self) -> String {
        match self {
            AgentError::NodeNotFound => "Node.js wasn't found".into(),
            AgentError::ScriptFailed(summary) => summary.clone(),
            AgentError::Timeout => "the AI took too long to answer".into(),
            AgentError::Io(_) => "couldn't start the AI script".into(),
            AgentError::Json(_) => "the AI's answer wasn't valid".into(),
        }
    }
}

/// Turns a failed script's stderr into the likely cause.
/// Names why the agent script failed. The script tries several models, so
/// stderr can hold mixed errors; an overloaded model wins over a dropped
/// connection, since the other models were reachable.
fn classify_failure(stderr: &str) -> &'static str {
    let text = stderr.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| text.contains(needle));
    if has(&["unavailable", "overloaded", "high demand", "\"code\":503", "status: 503", "timeouterror", "operation was aborted"]) {
        "the AI models are busy or down"
    } else if has(&["econnreset", "enotfound", "etimedout", "eai_again", "econnrefused", "fetch failed", "network", "socket"]) {
        "no internet connection"
    } else if has(&["api_key_invalid", "api key not valid", "permission_denied", "401", "403", "api_key is not set", "api_key are not set"]) {
        "an AI provider rejected its API key"
    } else if has(&["429", "resource_exhausted", "quota", "rate limit"]) {
        "the AI quota or rate limit was reached"
    } else if has(&["\"code\":500", "status: 500", "internal error"]) {
        "the AI models are busy or down"
    } else {
        "the AI script failed — see the log"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SunToday {
    pub sunrise: String,
    pub sunset: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SunTomorrow {
    pub sunrise: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SunInfo {
    pub today: SunToday,
    pub tomorrow: SunTomorrow,
    pub altitude_deg: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SunInput {
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PreviousPlan {
    pub reserve_soc: f64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HourLoadRow {
    pub hour: String,
    pub load_w: f64,
    /// The same load as battery current, if the house ran on battery.
    pub draw_a: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct NightOutcomeRow {
    pub night: String,
    pub battery_from: Option<String>,
    pub soc_at_battery_start: Option<f64>,
    pub battery_until: Option<String>,
    pub lowest_soc: Option<f64>,
    pub morning_soc: Option<f64>,
    pub evening_draw_a: Option<f64>,
    pub sleep_draw_a: Option<f64>,
    pub next_day_full_at: Option<String>,
    pub next_day_max_soc: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SocRow {
    pub time: String,
    pub soc: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutageRow {
    pub when: String,
    pub minutes: f64,
    /// Hours of it between midnight and the sun taking over, when the
    /// battery is usually down at its reserve.
    pub before_sun_hours: f64,
    /// The reserve that would have carried those hours at the sleeping load.
    pub reserve_to_cover: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutageReturnRow {
    pub from: String,
    pub until: String,
    pub nights: usize,
    pub known_nights: usize,
    pub drain_pct_per_hour: f64,
    pub return_soc: f64,
    pub reserve_soc: f64,
}

/// The code's own estimate of what the coming day's sun puts back, which it
/// checks the reserve against.
#[derive(Debug, Clone, Serialize)]
pub struct RefillCheck {
    pub radiation_kwh_m2: f64,
    pub rain_prob_pct: Option<f64>,
    pub expected_pv_kwh: f64,
    /// Battery points the sun is expected to put back after the typical
    /// daytime load.
    pub refill_soc_points: f64,
    pub dark_day: bool,
    /// The lowest reserve the code accepts for running on battery tonight.
    pub required_reserve_soc: f64,
    /// Too little sun to refill what the battery would give: the code only
    /// accepts "solar" tonight.
    pub stay_solar: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecentDayRow {
    pub date: String,
    pub radiation_kwh_m2: Option<f64>,
    pub cloud_pct: Option<f64>,
    pub rain_prob_pct: Option<f64>,
    pub morning_low_soc: Option<f64>,
    pub max_soc: Option<f64>,
    pub full_at: Option<String>,
}

/// What the recent days say about the sun refilling the battery.
#[derive(Debug, Clone, Serialize)]
pub struct RefillSummary {
    pub days: usize,
    pub full_days: usize,
    pub latest_full_at: Option<String>,
    /// The lowest morning SOC on a day that still got full.
    pub lowest_start_filled: Option<f64>,
    pub darkest_full: Option<RecentDayRow>,
    pub wettest_full: Option<RecentDayRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NextDayRow {
    pub date: String,
    /// "today" before sunrise, "tomorrow" after it.
    pub relative: String,
    pub radiation_kwh_m2: Option<f64>,
    pub sunshine_h: Option<f64>,
    pub cloud_pct: Option<f64>,
    pub rain_prob_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WeatherBrief {
    pub next_day: Option<NextDayRow>,
    pub recent_avg_radiation_kwh_m2: Option<f64>,
    pub recent_days: Vec<RecentDayRow>,
    pub refill: Option<RefillSummary>,
    pub tonight_min_temp_c: Option<f64>,
    pub recent_nights_min_temp_c: Option<f64>,
    pub expected_pv_kwh_next_day: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forecast_confidence: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forecast_note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SmartLoadBrief {
    pub currently_on: Option<bool>,
    pub trigger_amps: f64,
    pub trigger_minutes: u32,
}

/// Everything is pre-computed here so the model reasons instead of doing
/// arithmetic.
#[derive(Debug, Clone, Serialize)]
pub struct NightInput {
    pub now: String,
    pub part_of_day: String,
    /// The day whose sun will next charge the battery: "today" after
    /// midnight, "tomorrow" in the evening.
    pub coming_day: String,
    pub outage_return: Option<OutageReturnRow>,
    pub month: String,
    pub latitude: f64,
    pub on_battery: bool,
    pub on_battery_since: Option<String>,
    pub previous_plan: Option<PreviousPlan>,
    pub soc: f64,
    pub rated_capacity_ah: f64,
    pub battery_v: Option<f64>,
    pub floor_soc: f64,
    /// The floor plus what Solar mode's standby draw takes until sunrise;
    /// the controller never stops on battery below it.
    pub min_reserve_soc: f64,
    pub standby_drain_a: f64,
    pub load_w: Option<f64>,
    pub pv_w: Option<f64>,
    pub discharge_a: f64,
    pub discharge_measured: bool,
    pub sunrise: String,
    pub hours_until_sunrise: f64,
    pub history_nights: u32,
    pub typical_load_now_w: Option<f64>,
    pub typical_hourly_load: Vec<HourLoadRow>,
    pub quiet_by: Option<String>,
    pub trajectory: Vec<SocRow>,
    pub trajectory_basis: String,
    pub soc_per_backup_hour: Option<f64>,
    pub outages: Vec<OutageRow>,
    pub outage_window_days: i64,
    pub longest_outage: Option<OutageRow>,
    pub refill_check: Option<RefillCheck>,
    /// What was wrong with the previous answer, when the code sent it back.
    pub problems: Vec<String>,
    pub weather: Option<WeatherBrief>,
    pub smart_load: SmartLoadBrief,
    /// The usual night start (HH:MM). Before it the battery may start early,
    /// but only when it can easily carry the evening and the night.
    pub usual_night_start: String,
    pub before_usual_start: bool,
    /// Before the usual start: the SOC left at sunrise if the battery waits for
    /// the usual start and then runs the rest of the night. Well above the
    /// reserve means waiting leaves battery unused.
    pub sunrise_soc_if_waiting: Option<f64>,
    pub recent_nights: Vec<NightOutcomeRow>,
    pub grid_charge: Option<GridChargeBrief>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GridChargeBrief {
    pub enabled: bool,
    pub allowed: bool,
    pub blocked_reason: Option<String>,
    pub charging_now: bool,
    pub grid_on: Option<bool>,
    pub required_soc: f64,
    pub outage_reserve_soc: Option<f64>,
    pub refill_reserve_soc: f64,
    pub shortfall_pct: f64,
    pub rate_pct_per_hour: f64,
    pub rate_measured: bool,
    pub hours_left: f64,
    pub reachable_soc: f64,
    pub max_target_soc: f64,
    pub sun_can_fix: Option<bool>,
    pub peak_window: Option<String>,
    pub in_peak_now: bool,
    pub peak_ends_at: Option<String>,
    pub failed_tonight: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct GridChargeAnswer {
    pub on: bool,
    #[serde(default)]
    pub target_soc: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NightPlan {
    pub mode: String,
    pub reserve_soc: f64,
    pub recheck_minutes: f64,
    pub confidence: f64,
    pub reason: String,
    #[serde(default)]
    pub grid_charge: Option<GridChargeAnswer>,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HourOutlookRow {
    pub time: String,
    pub cloud_pct: Option<f64>,
    pub radiation_w_m2: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DayHistoryRow {
    pub time: String,
    pub pv_w: Option<f64>,
    pub load_w: Option<f64>,
    pub battery_a: Option<f64>,
    pub mode: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DaySwitchRow {
    pub time: String,
    pub mode: String,
    pub reason: String,
}

/// Everything is pre-computed here so the model reasons instead of doing
/// arithmetic.
#[derive(Debug, Clone, Serialize)]
pub struct DayInput {
    pub now: String,
    pub sunset: String,
    pub hours_of_sun_left: f64,
    pub current_mode: String,
    pub soc: f64,
    pub rated_capacity_ah: f64,
    pub battery_v: Option<f64>,
    pub pv_w: Option<f64>,
    pub load_w: Option<f64>,
    pub battery_a: Option<f64>,
    pub smart_load_on: Option<bool>,
    pub sky: String,
    pub dim_minutes: i64,
    pub typical_load_now_w: Option<f64>,
    pub load_is_unusual: bool,
    pub last_90_min: Vec<DayHistoryRow>,
    pub forecast_available: bool,
    pub forecast: Vec<HourOutlookRow>,
    pub recent_days: Vec<RecentDayRow>,
    pub projected_soc_at_sunset: Option<f64>,
    pub projected_full_at: Option<String>,
    pub usual_night_start: String,
    pub tonight_needs_soc: Option<f64>,
    pub projected_sunrise_soc: Option<f64>,
    pub floor_soc: f64,
    pub today_switches: Vec<DaySwitchRow>,
    pub switches_today: u32,
    pub minutes_since_last_switch: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DayDecision {
    pub mode: String,
    pub recheck_minutes: f64,
    pub confidence: f64,
    pub reason: String,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EvDayRow {
    pub date: String,
    pub relative: String,
    pub radiation_kwh_m2: Option<f64>,
    pub sunshine_h: Option<f64>,
    pub cloud_pct: Option<f64>,
    pub rain_prob_pct: Option<f64>,
    pub expected_pv_kwh: Option<f64>,
    pub cooking_day: bool,
    /// What that day's sun leaves for the scooter and the geyser after the
    /// house, the battery's refill, the water tank and, on a cooking day,
    /// the hotplate.
    pub expected_spare_kwh: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoadsReading {
    pub time: String,
    pub load_w: Option<f64>,
    pub pv_w: Option<f64>,
    pub soc: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoadsHour {
    pub time: String,
    pub sun_w: f64,
    pub house_w: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApplianceLine {
    pub name: String,
    pub watts: f64,
    pub minutes: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoadsBelief {
    pub load: String,
    pub watts: f64,
    pub since: String,
}

/// The facts behind a solar-loads decision, worked out so the model reasons
/// instead of doing arithmetic. Times are 24-hour "HH:MM" today.
#[derive(Debug, Clone, Serialize)]
pub struct LoadsAiInput {
    pub now: String,
    pub time: String,
    pub sunset: String,
    pub soc: f64,
    pub battery_kwh: f64,
    /// What the battery can lend in the day before it reaches the floor.
    pub battery_lend_kwh: f64,
    pub battery_w: Option<f64>,
    pub day_floor_soc: f64,
    pub full_by_sun_alone: Option<String>,
    pub sunset_soc_sun_alone: f64,
    pub load_w: Option<f64>,
    pub pv_w: Option<f64>,
    pub pv_held_back: bool,
    /// The last half hour's panels as a share of the forecast; the hours
    /// below already carry it.
    pub sky_vs_forecast_pct: Option<f64>,
    pub house_usual_w: f64,
    pub recent: Vec<LoadsReading>,
    pub believed: Vec<LoadsBelief>,
    /// Appliances the family named, known by the size of their jump.
    pub appliances: Vec<ApplianceLine>,
    pub others_on: Vec<LoadsBelief>,
    pub hours: Vec<LoadsHour>,
    pub water: String,
    pub geyser: String,
    pub hotplate: String,
    pub scooter: String,
    pub priority: String,
    pub next_days: Vec<EvDayRow>,
    pub answers: Vec<String>,
    pub previous: Option<String>,
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LoadsRunning {
    pub load: String,
    pub watts: f64,
    #[serde(default)]
    pub since: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LoadsOther {
    pub name: String,
    pub watts: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LoadsRun {
    pub load: String,
    pub start: String,
    pub end: String,
    pub watts: f64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct LoadsNotes {
    #[serde(default)]
    pub water: String,
    #[serde(default)]
    pub geyser: String,
    #[serde(default)]
    pub hotplate: String,
    #[serde(default)]
    pub scooter: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LoadsDecision {
    pub running: Vec<LoadsRunning>,
    #[serde(default)]
    pub others: Vec<LoadsOther>,
    pub sure: bool,
    #[serde(default)]
    pub question: String,
    pub plan: Vec<LoadsRun>,
    pub scooter_first: bool,
    #[serde(default)]
    pub notes: LoadsNotes,
    pub recheck_minutes: f64,
    pub reason: String,
    #[serde(default)]
    pub model: Option<String>,
}

pub trait AgentRunner: Send + Sync {
    fn run_sun(&self, input: SunInput) -> BoxFuture<'_, Result<SunInfo, AgentError>>;
    fn run_night(&self, input: NightInput) -> BoxFuture<'_, Result<NightPlan, AgentError>>;
    fn run_day(&self, input: DayInput) -> BoxFuture<'_, Result<DayDecision, AgentError>>;
    fn run_loads(&self, input: LoadsAiInput) -> BoxFuture<'_, Result<LoadsDecision, AgentError>>;
}

pub struct NodeAgent {
    app: tauri::AppHandle,
}

impl NodeAgent {
    pub fn new(app: tauri::AppHandle) -> Self {
        Self { app }
    }

    fn node_path(&self) -> String {
        crate::storage::load_app_settings(&self.app).node_path
    }

    fn ai_configured(&self) -> bool {
        self.app.try_state::<super::AutomationState>().is_some_and(|state| state.ai_configured())
    }

    fn provider_env(&self) -> Result<Vec<(&'static str, String)>, AgentError> {
        provider_env(&self.app)
    }
}

impl AgentRunner for NodeAgent {
    fn run_sun(&self, input: SunInput) -> BoxFuture<'_, Result<SunInfo, AgentError>> {
        Box::pin(async move {
            let node_path = self.node_path();
            if !self.ai_configured() || super::node::find_node(&node_path).is_none() {
                return super::sun::sun_info_now(input.latitude, input.longitude)
                    .ok_or_else(|| AgentError::ScriptFailed("the sun doesn't rise or set at this location today".into()));
            }
            run_script("sun.js", &input, &[], &node_path).await
        })
    }

    fn run_night(&self, input: NightInput) -> BoxFuture<'_, Result<NightPlan, AgentError>> {
        Box::pin(async move {
            run_script("night.js", &input, &self.provider_env()?, &self.node_path()).await
        })
    }

    fn run_day(&self, input: DayInput) -> BoxFuture<'_, Result<DayDecision, AgentError>> {
        Box::pin(async move { run_script("day.js", &input, &self.provider_env()?, &self.node_path()).await })
    }

    fn run_loads(&self, input: LoadsAiInput) -> BoxFuture<'_, Result<LoadsDecision, AgentError>> {
        Box::pin(async move { run_script("loads.js", &input, &self.provider_env()?, &self.node_path()).await })
    }
}

pub const NODE_MISSING: &str = "The AI needs Node.js, which wasn't found. Install it from nodejs.org.";
const NO_PROVIDER: &str = "Add an AI provider in Settings";

pub fn unavailable_reason(app: &tauri::AppHandle) -> Option<String> {
    if crate::ai::has_provider(app) {
        None
    } else {
        Some(NO_PROVIDER.to_string())
    }
}

pub(crate) fn provider_env(app: &tauri::AppHandle) -> Result<Vec<(&'static str, String)>, AgentError> {
    let json = crate::ai::provider_env(app).map_err(AgentError::ScriptFailed)?;
    json.map(|json| vec![("SOLAR_HUB_AI_PROVIDERS", json)])
        .ok_or_else(|| AgentError::ScriptFailed(NO_PROVIDER.into()))
}

static AGENT_DIR: OnceLock<PathBuf> = OnceLock::new();

fn source_agent_dir() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../agent"))
}

fn bundled_agent_dir(resource_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = resource_dir?.join("agent");
    (dir.join("lib.js").is_file() && dir.join("node_modules").is_dir()).then_some(dir)
}

pub fn locate_agent(resource_dir: Option<PathBuf>) {
    let bundled = if tauri::is_dev() { None } else { bundled_agent_dir(resource_dir.as_deref()) };
    let dir = bundled.unwrap_or_else(source_agent_dir);
    tracing::info!("agent folder: {}", dir.display());
    let _ = AGENT_DIR.set(dir);
}

fn agent_dir() -> PathBuf {
    AGENT_DIR.get().cloned().unwrap_or_else(source_agent_dir)
}

async fn run_script<I, O>(script: &str, input: &I, keys: &[(&str, String)], node_path: &str) -> Result<O, AgentError>
where
    I: Serialize,
    O: DeserializeOwned,
{
    let payload = serde_json::to_vec(input)?;
    let mut last_error = AgentError::NodeNotFound;
    for attempt in 1..=2 {
        if attempt > 1 {
            tokio::time::sleep(RETRY_DELAY).await;
        }
        match run_once(script, &payload, keys, node_path).await {
            Ok(bytes) => return Ok(serde_json::from_slice(&bytes)?),
            Err(error) => {
                tracing::warn!("{script} attempt {attempt}/2 failed: {error}");
                if matches!(error, AgentError::NodeNotFound) {
                    return Err(error);
                }
                last_error = error;
            }
        }
    }
    Err(last_error)
}

pub(crate) fn user_facing(error: AgentError) -> AgentError {
    match error {
        AgentError::ScriptFailed(raw) => AgentError::ScriptFailed(classify_failure(&raw).into()),
        other => other,
    }
}

pub(crate) async fn retry_twice<T, F, Fut>(task: &str, run: F) -> Result<T, AgentError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, AgentError>>,
{
    retry_after(task, RETRY_DELAY, run).await
}

async fn retry_after<T, F, Fut>(task: &str, delay: Duration, mut run: F) -> Result<T, AgentError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, AgentError>>,
{
    let mut attempt = 1;
    loop {
        match run().await {
            Ok(value) => return Ok(value),
            Err(error) => {
                tracing::warn!("{task} attempt {attempt}/2 failed: {error}");
                if attempt == 2 {
                    return Err(user_facing(error));
                }
            }
        }
        attempt += 1;
        tokio::time::sleep(delay).await;
    }
}

pub async fn run_tool(script: &str, payload: &[u8], node_path: &str) -> Result<Vec<u8>, AgentError> {
    run_once(script, payload, &[], node_path).await
}

async fn run_once(script: &str, payload: &[u8], keys: &[(&str, String)], node_path: &str) -> Result<Vec<u8>, AgentError> {
    let node = super::node::find_node(node_path).ok_or(AgentError::NodeNotFound)?;
    let mut command = Command::new(node);
    command
        .current_dir(agent_dir())
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .envs(keys.iter().map(|(name, value)| (*name, value.as_str())));

    let mut child = command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            AgentError::NodeNotFound
        } else {
            AgentError::Io(error)
        }
    })?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload).await;
    }

    let output = match tokio::time::timeout(TIMEOUT, child.wait_with_output()).await {
        Ok(result) => result?,
        Err(_) => return Err(AgentError::Timeout),
    };
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if !stderr.trim().is_empty() {
        tracing::debug!("{script} stderr: {stderr}");
    }
    for line in stderr.lines().filter(|line| line.contains(" failed after ") || line.starts_with("Got a response from ")) {
        tracing::info!("{script}: {}", line.chars().take(300).collect::<String>());
    }
    if !output.status.success() {
        return Err(AgentError::ScriptFailed(classify_failure(&stderr).into()));
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_agent_is_used_only_when_complete() {
        let root = std::env::temp_dir().join(format!("solar-hub-agent-test-{}", std::process::id()));
        let agent = root.join("agent");
        std::fs::create_dir_all(agent.join("node_modules")).unwrap();
        assert_eq!(bundled_agent_dir(Some(&root)), None);
        std::fs::write(agent.join("lib.js"), "").unwrap();
        assert_eq!(bundled_agent_dir(Some(&root)), Some(agent.clone()));
        assert_eq!(bundled_agent_dir(None), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn failures_are_named_by_their_cause() {
        let network = "TypeError: fetch failed\n  [cause]: Error: Client network socket disconnected before secure TLS connection was established {\n    code: 'ECONNRESET'";
        assert_eq!(classify_failure(network), "no internet connection");
        assert_eq!(classify_failure("ApiError: {\"error\":{\"code\":400,\"message\":\"API key not valid\"}}"), "an AI provider rejected its API key");
        assert_eq!(classify_failure("got status: 429 RESOURCE_EXHAUSTED"), "the AI quota or rate limit was reached");
        assert_eq!(classify_failure("got status: 503 UNAVAILABLE. The model is overloaded"), "the AI models are busy or down");
        assert_eq!(classify_failure("SyntaxError: Unexpected token"), "the AI script failed — see the log");
    }

    #[test]
    fn mixed_model_failures_report_the_overload() {
        let mixed = "gemini-3.5-flash-lite failed after 624ms: 503 {\"error\":{\"code\":503,\"status\":\"UNAVAILABLE\"}}\n\
                     gemini-3.1-flash-lite failed after 900ms: TypeError fetch failed ECONNRESET at node:internal/process/task_queues";
        assert_eq!(classify_failure(mixed), "the AI models are busy or down");
        let timed_out = "gemma-4-26b-a4b-it failed after 15001ms: TimeoutError The operation was aborted due to timeout";
        assert_eq!(classify_failure(timed_out), "the AI models are busy or down");
        let offline = "TypeError: fetch failed at node:internal/deps/undici ENOTFOUND generativelanguage.googleapis.com";
        assert_eq!(classify_failure(offline), "no internet connection", "a node stack trace isn't a server error");
        assert_eq!(classify_failure("ApiError: {\"error\":{\"code\":500,\"status\":\"INTERNAL\"}}"), "the AI models are busy or down");
    }

    #[test]
    fn provider_errors_reach_the_user_as_a_short_cause() {
        let raw = "gemini-3.5-flash failed: status: 429 {\"error\":{\"code\":429,\"status\":\"RESOURCE_EXHAUSTED\",\"message\":\"Please retry in 25.6s\"}}";
        let AgentError::ScriptFailed(short) = user_facing(AgentError::ScriptFailed(raw.into())) else { panic!("kept the kind") };
        assert_eq!(short, "the AI quota or rate limit was reached");
        assert!(matches!(user_facing(AgentError::Timeout), AgentError::Timeout));
    }

    #[tokio::test]
    async fn a_task_is_tried_twice_and_the_failure_is_named_by_its_cause() {
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let result: Result<(), AgentError> = retry_after("night", Duration::from_millis(1), || {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async { Err(AgentError::ScriptFailed("status: 503 UNAVAILABLE {\"error\":{}}".into())) }
        })
        .await;
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(result.unwrap_err().user_reason(), "the AI models are busy or down");
    }

    #[tokio::test]
    async fn a_second_attempt_that_works_is_returned() {
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let result = retry_after("day", Duration::from_millis(1), || {
            let attempt = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async move { if attempt == 0 { Err(AgentError::Timeout) } else { Ok(7) } }
        })
        .await;
        assert_eq!(result.unwrap(), 7);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    }
}
