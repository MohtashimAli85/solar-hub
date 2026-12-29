//! Read-only client for the WatchPower app's cloud (Eybond / ShineMonitor).
//! Requests are signed the way WatchPower 1.7.2.0 signs them. Nothing here
//! ever changes a setting on the inverter, and nothing here feeds the
//! automation: WatchPower inverters get their own dashboard.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{NaiveDate, NaiveDateTime};
use serde::Serialize;
use serde_json::Value;
use sha1::{Digest, Sha1};
use tokio::sync::Mutex;

use super::types::MAINS_PRESENT_VOLTS;
use super::watchpower_history::SolarPoint;
use super::InverterError;

const API_BASE: &str = "https://android.shinemonitor.com/public/";
const COMPANY_KEY: &str = "bnrl_frRFjEz8Mkn";
const APP_ID: &str = "wifiapp.volfw.watchpower";
const APP_VERSION: &str = "1.7.2.0";

const ERR_NOT_AUTHENTICATED: i64 = 10;
const ERR_NO_RECORD: i64 = 12;
const ERR_TOO_FREQUENT: i64 = 13;
const ERR_WRONG_PASSWORD: i64 = 16;
const ERR_ACCOUNT_FROZEN: i64 = 25;
const ERR_USER_NOT_FOUND: i64 = 261;
const ERR_DEVICE_OFFLINE: i64 = 262;
const ERR_LOGGER_OFFLINE: i64 = 263;
const DEVICE_STATUS_OFFLINE: i64 = 1;

const DEFAULT_SESSION: Duration = Duration::from_secs(24 * 3600);
const SESSION_MARGIN: Duration = Duration::from_secs(300);
const READING_REUSE: Duration = Duration::from_secs(20);
const FRESH_READING_REUSE: Duration = Duration::from_secs(3);
const SERVER_UTC_OFFSET_SECONDS: i32 = 8 * 3600;
const CLOCK_SLACK_MINUTES: i64 = 5;
const DEVICES_REUSE: Duration = Duration::from_secs(300);
const CONTROL_VALUE_REUSE: Duration = Duration::from_secs(300);
const BUSY_WAIT: Duration = Duration::from_secs(60);
const STALE_AFTER_MINUTES: i64 = 15;
/// Below this the inverter is reading an empty battery terminal, not a pack.
const MIN_BATTERY_VOLTS: f64 = 5.0;
const LOGGED_RESPONSE_CHARS: usize = 3000;
const DAY_PAGE_SIZE: usize = 100;
const DAY_MAX_PAGES: usize = 20;

#[derive(Debug, Clone, Default)]
pub struct WatchPowerCredentials {
    pub user: String,
    pub password: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WatchPowerDevice {
    pub pn: String,
    pub sn: String,
    pub devcode: i64,
    pub devaddr: i64,
    pub alias: String,
    pub status: i64,
    pub status_name: String,
    pub energy_today_kwh: Option<f64>,
    pub energy_total_kwh: Option<f64>,
}

impl WatchPowerDevice {
    fn from_json(value: &Value) -> Option<Self> {
        let pn = text(value.get("pn")?);
        let sn = text(value.get("sn")?);
        if pn.is_empty() || sn.is_empty() {
            return None;
        }
        let int = |key: &str| value.get(key).and_then(number).map(|n| n as i64);
        let alias = ["devalias", "alias"]
            .iter()
            .filter_map(|key| value.get(*key).map(text))
            .find(|alias| !alias.is_empty())
            .unwrap_or_default();
        let status = int("status").unwrap_or(0);
        Some(Self {
            pn,
            sn,
            devcode: int("devcode")?,
            devaddr: int("devaddr").unwrap_or(1),
            alias,
            status,
            status_name: status_name(status).to_string(),
            energy_today_kwh: value.get("energyToday").and_then(number),
            energy_total_kwh: value.get("energyTotal").and_then(number),
        })
    }

    fn query(&self) -> String {
        format!(
            "pn={}&sn={}&devcode={}&devaddr={}",
            form_encode(&self.pn),
            form_encode(&self.sn),
            self.devcode,
            self.devaddr
        )
    }

    pub fn online(&self) -> bool {
        self.status != DEVICE_STATUS_OFFLINE
    }

    pub fn display_name(&self) -> String {
        if self.alias.is_empty() { self.sn.clone() } else { self.alias.clone() }
    }
}

pub(super) fn status_name(status: i64) -> &'static str {
    match status {
        0 => "Normal",
        1 => "Offline",
        2 => "Fault",
        3 => "Standby",
        4 => "Warning",
        _ => "Unknown",
    }
}

/// One value as WatchPower names it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Param {
    pub id: String,
    pub name: String,
    pub value: String,
    pub unit: String,
}

impl Param {
    fn number(&self) -> Option<f64> {
        self.value.trim().parse::<f64>().ok().filter(|n| n.is_finite())
    }

    fn watts(&self) -> Option<f64> {
        let value = self.number()?;
        Some(if self.unit.trim().eq_ignore_ascii_case("kW") { value * 1000.0 } else { value })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ParamGroup {
    pub title: String,
    pub params: Vec<Param>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PvString {
    pub name: String,
    pub watts: Option<f64>,
    pub volts: Option<f64>,
}

/// Everything the WatchPower dashboard shows for one inverter.
#[derive(Debug, Clone, Serialize)]
pub struct WatchPowerReading {
    pub device: WatchPowerDevice,
    pub read_at: String,
    pub data_time: Option<String>,
    pub data_age_minutes: Option<i64>,
    pub stale: bool,
    /// True when the grid, load and solar figures came straight from the inverter, not the cloud.
    pub live: bool,
    pub live_age_secs: Option<f64>,
    /// A fault or warning the inverter is reporting right now (live link only).
    pub live_alert: Option<String>,
    /// What each active fault or warning means (live link only).
    pub alerts: Vec<super::alerts::InverterAlert>,
    /// Set when the cloud's fault/warning status disagrees with the live link.
    pub cloud_status_note: Option<String>,
    pub working_mode: Option<String>,
    pub output_priority: Option<String>,
    /// The output priority in Solar Hub's terms: 0 Solar, 1 SBG, 2 Utility.
    pub output_mode: Option<u32>,
    pub charger_priority: Option<String>,
    /// The battery type set on the inverter ("Pylontech", "User-defined", ...), when WatchPower says.
    pub battery_type: Option<String>,
    pub pv_w: Option<f64>,
    pub pv_strings: Vec<PvString>,
    pub load_w: Option<f64>,
    pub load_percent: Option<f64>,
    pub output_v: Option<f64>,
    pub output_hz: Option<f64>,
    pub grid_v: Option<f64>,
    pub grid_hz: Option<f64>,
    pub grid_on: Option<bool>,
    pub battery_detected: bool,
    pub battery_soc: Option<f64>,
    pub battery_v: Option<f64>,
    pub battery_charge_a: Option<f64>,
    pub battery_discharge_a: Option<f64>,
    pub rated_power_w: Option<f64>,
    pub battery_rated_v: Option<f64>,
    pub groups: Vec<ParamGroup>,
}

#[derive(Debug, Clone, PartialEq)]
struct ControlField {
    id: String,
    name: String,
    options: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
struct ControlValues {
    output: Option<String>,
    charger: Option<String>,
    battery_type: Option<String>,
}

struct Session {
    token: String,
    secret: String,
    expires_at: Instant,
}

#[derive(Default)]
struct LoginGuard {
    rejected_password: Option<String>,
    busy_until: Option<Instant>,
}

#[derive(Default)]
struct Cache {
    devices: Option<(Instant, Vec<WatchPowerDevice>)>,
    readings: HashMap<String, (Instant, WatchPowerReading)>,
    controls: HashMap<String, Vec<ControlField>>,
    control_values: HashMap<String, (Instant, ControlValues)>,
}

#[derive(Clone)]
pub struct WatchPowerClient {
    http: reqwest::Client,
    credentials: Arc<Mutex<WatchPowerCredentials>>,
    session: Arc<Mutex<Option<Session>>>,
    login_guard: Arc<Mutex<LoginGuard>>,
    cache: Arc<Mutex<Cache>>,
    reading_lock: Arc<Mutex<()>>,
    devices_lock: Arc<Mutex<()>>,
}

impl WatchPowerClient {
    pub fn new(credentials: WatchPowerCredentials) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .expect("reqwest client build"),
            credentials: Arc::new(Mutex::new(credentials)),
            session: Arc::new(Mutex::new(None)),
            login_guard: Arc::new(Mutex::new(LoginGuard::default())),
            cache: Arc::new(Mutex::new(Cache::default())),
            reading_lock: Arc::new(Mutex::new(())),
            devices_lock: Arc::new(Mutex::new(())),
        }
    }

    pub async fn set_credentials(&self, credentials: WatchPowerCredentials) {
        *self.credentials.lock().await = credentials;
        *self.session.lock().await = None;
        *self.cache.lock().await = Cache::default();
        self.login_guard.lock().await.rejected_password = None;
    }

    pub async fn is_configured(&self) -> bool {
        let credentials = self.credentials.lock().await;
        !credentials.user.is_empty() && !credentials.password.is_empty()
    }

    /// Takes the saved login only if none is in use yet, so callers racing at
    /// startup don't throw away each other's session.
    pub async fn use_saved_login(&self, credentials: WatchPowerCredentials) {
        let mut current = self.credentials.lock().await;
        if current.user.is_empty() || current.password.is_empty() {
            *current = credentials;
        }
    }

    async fn session(&self) -> Result<(String, String), InverterError> {
        let mut guard = self.login_guard.lock().await;
        if let Some(session) = self.session.lock().await.as_ref() {
            if Instant::now() < session.expires_at {
                return Ok((session.token.clone(), session.secret.clone()));
            }
        }
        if let Some(until) = guard.busy_until {
            let now = Instant::now();
            if now < until {
                return Err(InverterError::Auth(format!(
                    "WatchPower asked to slow down; trying again in {} s",
                    (until - now).as_secs().max(1)
                )));
            }
            guard.busy_until = None;
        }
        let credentials = self.credentials.lock().await.clone();
        if credentials.user.is_empty() || credentials.password.is_empty() {
            return Err(InverterError::Config("Add the WatchPower username and password in Settings".into()));
        }
        if guard.rejected_password.as_deref() == Some(credentials.password.as_str()) {
            return Err(InverterError::Auth(
                "WatchPower refused the saved login. Enter it again in Settings.".into(),
            ));
        }
        tracing::info!("watchpower: logging in");
        let data = self.get_json(&login_url(&credentials.user, &credentials.password, &salt())).await?;
        match err_code(&data) {
            0 => {}
            ERR_WRONG_PASSWORD | ERR_USER_NOT_FOUND | ERR_ACCOUNT_FROZEN => {
                guard.rejected_password = Some(credentials.password.clone());
                return Err(InverterError::Auth(describe(&data)));
            }
            ERR_TOO_FREQUENT => {
                guard.busy_until = Some(Instant::now() + BUSY_WAIT);
                return Err(InverterError::Auth(describe(&data)));
            }
            _ => return Err(InverterError::Auth(describe(&data))),
        }
        let session = parse_session(data.get("dat").unwrap_or(&Value::Null))
            .ok_or_else(|| InverterError::Auth("WatchPower's login reply had no token".into()))?;
        let pair = (session.token.clone(), session.secret.clone());
        *self.session.lock().await = Some(session);
        Ok(pair)
    }

    async fn get_json(&self, url: &str) -> Result<Value, InverterError> {
        let body = self.http.get(url).send().await?.text().await?;
        parse_body(&body).ok_or_else(|| InverterError::Api("WatchPower returned something that isn't JSON".into()))
    }

    /// One signed read; `action` starts with `&action=`. Returns `dat`.
    async fn call(&self, action: &str) -> Result<Value, InverterError> {
        let name = action_name(action);
        let mut retried = false;
        loop {
            let (token, secret) = self.session().await?;
            let data = self.get_json(&signed_url(action, &token, &secret, &salt())).await?;
            tracing::debug!("watchpower: {name} → {}", clip(&data.to_string()));
            match err_code(&data) {
                0 => return Ok(data.get("dat").cloned().unwrap_or(Value::Null)),
                ERR_NOT_AUTHENTICATED if !retried => {
                    *self.session.lock().await = None;
                    retried = true;
                }
                ERR_NOT_AUTHENTICATED => {
                    return Err(InverterError::Auth("WatchPower keeps rejecting the login".into()))
                }
                _ => return Err(InverterError::Api(describe(&data))),
            }
        }
    }

    async fn cached_devices(&self) -> Option<Vec<WatchPowerDevice>> {
        let cache = self.cache.lock().await;
        let (at, devices) = cache.devices.as_ref()?;
        (at.elapsed() < DEVICES_REUSE).then(|| devices.clone())
    }

    /// The last inverter list fetched, however old.
    pub async fn last_known_devices(&self) -> Option<Vec<WatchPowerDevice>> {
        self.cache.lock().await.devices.as_ref().map(|(_, devices)| devices.clone())
    }

    /// The inverters on the account (kept for a few minutes).
    pub async fn devices(&self) -> Result<Vec<WatchPowerDevice>, InverterError> {
        if let Some(devices) = self.cached_devices().await {
            return Ok(devices);
        }
        let _listing = self.devices_lock.lock().await;
        if let Some(devices) = self.cached_devices().await {
            return Ok(devices);
        }
        let dat = self.call("&action=webQueryDeviceEs&page=0&pagesize=50").await?;
        let devices = parse_devices(&dat);
        self.cache.lock().await.devices = Some((Instant::now(), devices.clone()));
        Ok(devices)
    }

    async fn cached_reading(&self, sn: &str, within: Duration) -> Option<WatchPowerReading> {
        let cache = self.cache.lock().await;
        let (at, reading) = cache.readings.get(sn)?;
        (at.elapsed() < within).then(|| reading.clone())
    }

    /// The newest reading kept for an inverter, however old.
    pub async fn last_known(&self, sn: &str) -> Option<WatchPowerReading> {
        self.cache.lock().await.readings.get(sn).map(|(_, reading)| reading.clone())
    }

    /// Live values for one inverter. Screens asking at the same moment share
    /// one trip to the cloud; `fresh` (the Refresh button) skips the reuse.
    pub async fn reading(&self, sn: &str, fresh: bool) -> Result<WatchPowerReading, InverterError> {
        let reuse = if fresh { FRESH_READING_REUSE } else { READING_REUSE };
        if let Some(reading) = self.cached_reading(sn, reuse).await {
            return Ok(reading);
        }
        let _reading = self.reading_lock.lock().await;
        if let Some(reading) = self.cached_reading(sn, reuse).await {
            return Ok(reading);
        }
        let device = self
            .devices()
            .await?
            .into_iter()
            .find(|device| device.sn.eq_ignore_ascii_case(sn) || device.pn.eq_ignore_ascii_case(sn))
            .ok_or_else(|| InverterError::Config(format!("No inverter with serial {sn} on this WatchPower account")))?;
        let query = device.query();
        let last_action = format!("&action=querySPDeviceLastData&{query}");
        let flow_action = format!("&action=queryDeviceFlowPower&{query}");
        let (last, flow) = tokio::join!(self.call(&last_action), self.call(&flow_action));
        let now = chrono::Local::now();

        let mut groups = Vec::new();
        let mut data_time = None;
        let mut last_error = None;
        match last {
            Ok(dat) => {
                groups = last_data_groups(&dat);
                data_time = dat.get("gts").and_then(|gts| data_moment(gts, &chrono::Local, &now));
            }
            Err(error) => {
                tracing::warn!("watchpower: latest data failed: {error}");
                last_error = Some(error);
            }
        }
        match flow {
            Ok(dat) => {
                let summary = flow_power_params(&dat);
                if !summary.is_empty() {
                    groups.insert(0, ParamGroup { title: "Summary".into(), params: summary });
                }
            }
            Err(error) => tracing::warn!("watchpower: flow power failed: {error}"),
        }
        if groups.is_empty() {
            return Err(last_error.unwrap_or_else(|| InverterError::Api("WatchPower sent no data".into())));
        }
        let params: Vec<Param> = groups.iter().flat_map(|group| group.params.iter().cloned()).collect();
        let controls = self.priorities(&device, &params).await;
        let reading = build_reading(device, groups, &params, controls, data_time, now);
        self.cache.lock().await.readings.insert(sn.to_string(), (Instant::now(), reading.clone()));
        Ok(reading)
    }

    /// One day of the inverter's logged data from the cloud (a read, like the
    /// app's history chart). `Unavailable` means the cloud has nothing usable
    /// for that day, so the caller should use its own recordings; an error means
    /// the cloud couldn't be reached at all.
    pub async fn day_history(&self, sn: &str, day: NaiveDate) -> Result<DayHistory, InverterError> {
        let device = self
            .devices()
            .await?
            .into_iter()
            .find(|device| device.sn.eq_ignore_ascii_case(sn) || device.pn.eq_ignore_ascii_case(sn))
            .ok_or_else(|| InverterError::Config(format!("No inverter with serial {sn} on this WatchPower account")))?;
        let mut points = Vec::new();
        let mut seen_rows = 0;
        for page in 0..DAY_MAX_PAGES {
            let action = day_history_action(&device.query(), day, page);
            let dat = match self.call(&action).await {
                Ok(dat) => dat,
                Err(InverterError::Api(reason)) => {
                    tracing::warn!("watchpower: day history unavailable: {reason}");
                    return Ok(DayHistory::Unavailable);
                }
                Err(error) => return Err(error),
            };
            let Some(parsed) = parse_day_page(&dat) else {
                return Ok(DayHistory::Unavailable);
            };
            seen_rows += parsed.rows;
            let last_page = parsed.rows < DAY_PAGE_SIZE || parsed.total.is_some_and(|total| seen_rows >= total);
            points.extend(parsed.points);
            if last_page {
                break;
            }
        }
        points.sort_by_key(|point| point.at);
        points.dedup_by_key(|point| point.at);
        points.retain(|point| point.at.date() == day);
        Ok(if points.is_empty() { DayHistory::Unavailable } else { DayHistory::Samples(points) })
    }

    /// The live data rarely carries the output and charger priority, so ask
    /// the datalogger for their current values (a read, like the WatchPower
    /// app's Query button). Kept for a few minutes.
    async fn priorities(&self, device: &WatchPowerDevice, params: &[Param]) -> ControlValues {
        let live = ControlValues {
            output: find_label(params, &["output", "priority"]).filter(|label| classify_output(label).is_some()),
            charger: find_label(params, &["charg", "priority"]).filter(|label| classify_charger(label).is_some()),
            battery_type: find_label(params, &["battery", "type"]),
        };
        if live.output.is_some() && live.charger.is_some() && live.battery_type.is_some() {
            return live;
        }
        if let Some((at, values)) = self.cache.lock().await.control_values.get(&device.sn) {
            if at.elapsed() < CONTROL_VALUE_REUSE {
                return ControlValues {
                    output: live.output.or_else(|| values.output.clone()),
                    charger: live.charger.or_else(|| values.charger.clone()),
                    battery_type: live.battery_type.or_else(|| values.battery_type.clone()),
                };
            }
        }
        let mut values = ControlValues::default();
        match self.control_fields(device).await {
            Ok(fields) => {
                if let Some(field) = control_for(&fields, &["output", "priority"]) {
                    values.output = self.query_control(device, field).await;
                }
                if let Some(field) = control_for(&fields, &["charg", "priority"]) {
                    values.charger = self.query_control(device, field).await;
                }
                if let Some(field) = control_for(&fields, &["battery", "type"]) {
                    values.battery_type = self.query_control(device, field).await;
                }
            }
            Err(error) => tracing::warn!("watchpower: setting list failed: {error}"),
        }
        self.cache.lock().await.control_values.insert(device.sn.clone(), (Instant::now(), values.clone()));
        ControlValues {
            output: live.output.or(values.output),
            charger: live.charger.or(values.charger),
            battery_type: live.battery_type.or(values.battery_type),
        }
    }

    async fn control_fields(&self, device: &WatchPowerDevice) -> Result<Vec<ControlField>, InverterError> {
        if let Some(fields) = self.cache.lock().await.controls.get(&device.sn) {
            return Ok(fields.clone());
        }
        let dat = self.call(&format!("&action=webQueryDeviceCtrlField&{}", device.query())).await?;
        let fields = parse_control_fields(&dat);
        self.cache.lock().await.controls.insert(device.sn.clone(), fields.clone());
        Ok(fields)
    }

    async fn query_control(&self, device: &WatchPowerDevice, field: &ControlField) -> Option<String> {
        let action = format!("&action=queryDeviceCtrlValue&{}&id={}", device.query(), form_encode(&field.id));
        match self.call(&action).await {
            Ok(dat) => dat.get("val").map(text).filter(|value| !value.is_empty()).map(|value| {
                field
                    .options
                    .iter()
                    .find(|(key, _)| *key == value)
                    .map_or(value.clone(), |(_, label)| label.clone())
            }),
            Err(error) => {
                tracing::warn!("watchpower: reading {} failed: {error}", field.name);
                None
            }
        }
    }
}

fn build_reading(
    device: WatchPowerDevice,
    groups: Vec<ParamGroup>,
    params: &[Param],
    controls: ControlValues,
    data_time: Option<chrono::DateTime<chrono::Local>>,
    now: chrono::DateTime<chrono::Local>,
) -> WatchPowerReading {
    let values = normalized(params);
    let value = |key: &str| values.get(key).copied();
    let grid_v = value("acInputVoltage");
    let age = data_time.map(|at| (now - at).num_minutes());
    WatchPowerReading {
        device,
        read_at: now.to_rfc3339(),
        data_time: data_time.map(|at| at.to_rfc3339()),
        data_age_minutes: age,
        stale: age.is_some_and(|minutes| minutes > STALE_AFTER_MINUTES),
        live: false,
        live_age_secs: None,
        live_alert: None,
        alerts: Vec::new(),
        cloud_status_note: None,
        working_mode: params
            .iter()
            .find(|param| param.id == "model" || param.name.to_lowercase().contains("working mode"))
            .map(|param| param.value.clone())
            .filter(|mode| !mode.is_empty()),
        output_mode: controls.output.as_deref().and_then(classify_output),
        output_priority: controls.output,
        charger_priority: controls.charger,
        battery_type: controls.battery_type,
        pv_w: value("pvInputPower"),
        pv_strings: pv_strings(params),
        load_w: value("outputActivePower"),
        load_percent: value("loadPercentage"),
        output_v: value("outputVoltage"),
        output_hz: value("outputFrequency"),
        grid_v,
        grid_hz: value("acInputFrequency"),
        grid_on: grid_v.map(|volts| volts >= MAINS_PRESENT_VOLTS),
        battery_detected: value("batteryDetected") != Some(0.0),
        battery_soc: value("batterySOC"),
        battery_v: value("batteryVoltage"),
        battery_charge_a: value("batteryChargeCurrent"),
        battery_discharge_a: value("batteryDischargeCurrent"),
        rated_power_w: find(params, &[], &[&["rating", "active", "power"], &["rated", "power"]], &["apparent"], POWER)
            .and_then(Param::watts),
        battery_rated_v: find(params, &[], &[&["battery", "rating", "voltage"], &["battery", "rated", "voltage"]], &[], VOLTS)
            .and_then(Param::number),
        groups,
    }
}

fn sha1_hex(text: &str) -> String {
    hex::encode(Sha1::digest(text.as_bytes()))
}

fn salt() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0)
        .to_string()
}

/// Same rules as Java's `URLEncoder`, which WatchPower signs with.
fn form_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'*' | b'_' => encoded.push(byte as char),
            b' ' => encoded.push('+'),
            other => encoded.push_str(&format!("%{other:02X}")),
        }
    }
    encoded
}

fn with_app_params(action: &str) -> String {
    format!("{action}&i18n=en&lang=en&source=1&_app_client_=android&_app_id_={APP_ID}&_app_version_={APP_VERSION}")
}

fn login_url(user: &str, password: &str, salt: &str) -> String {
    let action = with_app_params(&format!(
        "&action=authSource&usr={}&company-key={COMPANY_KEY}",
        form_encode(user)
    ));
    let sign = sha1_hex(&format!("{salt}{}{action}", sha1_hex(password)));
    format!("{API_BASE}?sign={sign}&salt={salt}{action}")
}

fn signed_url(action: &str, token: &str, secret: &str, salt: &str) -> String {
    let action = with_app_params(action);
    let sign = sha1_hex(&format!("{salt}{secret}{token}{action}"));
    format!("{API_BASE}?sign={sign}&salt={salt}&token={token}{action}")
}

fn action_name(action: &str) -> &str {
    action
        .strip_prefix("&action=")
        .and_then(|rest| rest.split('&').next())
        .unwrap_or(action)
}

fn parse_body(body: &str) -> Option<Value> {
    let trimmed = body.trim();
    let json = match (trimmed.find("null("), trimmed.ends_with(')')) {
        (Some(start), true) => &trimmed[start + 5..trimmed.len() - 1],
        _ => trimmed,
    };
    serde_json::from_str(json).ok()
}

fn parse_session(dat: &Value) -> Option<Session> {
    let token = dat.get("token").map(text).filter(|token| !token.is_empty())?;
    let secret = dat.get("secret").map(text).filter(|secret| !secret.is_empty())?;
    let lifetime = dat
        .get("expire")
        .and_then(number)
        .filter(|seconds| *seconds > SESSION_MARGIN.as_secs_f64())
        .map_or(DEFAULT_SESSION, |seconds| Duration::from_secs_f64(seconds) - SESSION_MARGIN);
    Some(Session { token, secret, expires_at: Instant::now() + lifetime })
}

fn err_code(data: &Value) -> i64 {
    data.get("err")
        .and_then(|code| code.as_i64().or_else(|| code.as_str()?.parse().ok()))
        .unwrap_or(-1)
}

fn describe(data: &Value) -> String {
    let code = err_code(data);
    let meaning = match code {
        1 => "the request failed",
        2 => "the inverter didn't answer in time",
        4 | 5 => "the request signature was refused",
        8 | 11 | 256 => "this account isn't allowed to do that",
        9 => "the inverter doesn't support that",
        ERR_NOT_AUTHENTICATED => "the login expired",
        ERR_NO_RECORD => "there is no data yet",
        ERR_TOO_FREQUENT => "too many requests, wait a minute",
        ERR_WRONG_PASSWORD => "the password is wrong",
        ERR_ACCOUNT_FROZEN => "the account is frozen",
        257 => "the datalogger wasn't found",
        258 => "the inverter wasn't found",
        ERR_USER_NOT_FOUND => "no WatchPower account has that username",
        ERR_DEVICE_OFFLINE => "the inverter is offline",
        ERR_LOGGER_OFFLINE => "the Wi-Fi datalogger is offline",
        _ => "unexpected reply",
    };
    let desc = data.get("desc").and_then(Value::as_str).unwrap_or("");
    format!("WatchPower: {meaning} (error {code}{}{desc})", if desc.is_empty() { "" } else { ", " })
}

fn clip(text: &str) -> String {
    match text.char_indices().nth(LOGGED_RESPONSE_CHARS) {
        Some((end, _)) => format!("{}… ({} bytes)", &text[..end], text.len()),
        None => text.to_string(),
    }
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|number: &f64| number.is_finite())
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.trim().to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// `gts` is when the datalogger last sent data, in epoch milliseconds. The
/// server takes the logger's local clock to be China time (UTC+8), so its
/// wall-clock time is read again in the local zone; if that would put the
/// data in the future, the plain instant is kept.
fn data_moment<Tz: chrono::TimeZone>(
    value: &Value,
    zone: &Tz,
    now: &chrono::DateTime<Tz>,
) -> Option<chrono::DateTime<Tz>> {
    let raw = chrono::DateTime::from_timestamp_millis(number(value)? as i64)?;
    let server = chrono::FixedOffset::east_opt(SERVER_UTC_OFFSET_SECONDS)?;
    let latest = now.clone() + chrono::Duration::minutes(CLOCK_SLACK_MINUTES);
    let shifted = zone
        .from_local_datetime(&raw.with_timezone(&server).naive_local())
        .earliest()
        .filter(|at| *at <= latest);
    Some(shifted.unwrap_or_else(|| raw.with_timezone(zone)))
}

fn parse_devices(dat: &Value) -> Vec<WatchPowerDevice> {
    dat.get("device")
        .and_then(Value::as_array)
        .map(|devices| devices.iter().filter_map(WatchPowerDevice::from_json).collect())
        .unwrap_or_default()
}

fn param_from(entry: &Value, id_key: &str, name_key: &str) -> Option<Param> {
    let id = entry.get(id_key).map(text).filter(|id| !id.is_empty())?;
    let name = entry.get(name_key).map(text).filter(|name| !name.is_empty()).unwrap_or_else(|| id.clone());
    Some(Param {
        id,
        name,
        value: entry.get("val").map(text).unwrap_or_default(),
        unit: entry.get("unit").map(text).unwrap_or_default(),
    })
}

const GROUP_ORDER: [(&str, &str); 5] = [("bt_", "Live"), ("pv_", "Solar"), ("bc_", "Output"), ("gd_", "Ratings"), ("sy_", "System")];

/// `querySPDeviceLastData`: `dat.pars.{bt_,pv_,bc_,gd_,sy_}[] = {id, par, val, unit}`.
fn last_data_groups(dat: &Value) -> Vec<ParamGroup> {
    let Some(pars) = dat.get("pars").and_then(Value::as_object) else {
        return Vec::new();
    };
    let title = |key: &str| {
        GROUP_ORDER
            .iter()
            .find(|(prefix, _)| *prefix == key)
            .map_or_else(|| key.trim_end_matches('_').to_string(), |(_, title)| title.to_string())
    };
    let rank = |key: &str| GROUP_ORDER.iter().position(|(prefix, _)| *prefix == key).unwrap_or(GROUP_ORDER.len());
    let mut keys: Vec<&String> = pars.keys().collect();
    keys.sort_by_key(|key| rank(key));
    keys.into_iter()
        .filter_map(|key| {
            let params: Vec<Param> = pars
                .get(key)?
                .as_array()?
                .iter()
                .filter_map(|entry| param_from(entry, "id", "par"))
                .collect();
            (!params.is_empty()).then(|| ParamGroup { title: title(key), params })
        })
        .collect()
}

/// `queryDeviceFlowPower`: `dat[] = {par, name, val, unit}`.
fn flow_power_params(dat: &Value) -> Vec<Param> {
    dat.as_array()
        .map(|entries| entries.iter().filter_map(|entry| param_from(entry, "par", "name")).collect())
        .unwrap_or_default()
}

fn find<'a>(params: &'a [Param], ids: &[&str], names: &[&[&str]], exclude: &[&str], units: &[&str]) -> Option<&'a Param> {
    let unit_ok = |param: &Param| {
        let unit = param.unit.trim();
        units.is_empty() || unit.is_empty() || units.iter().any(|wanted| unit.eq_ignore_ascii_case(wanted))
    };
    let usable = |param: &Param| param.number().is_some() && unit_ok(param);
    ids.iter()
        .find_map(|id| params.iter().find(|param| param.id.eq_ignore_ascii_case(id) && usable(param)))
        .or_else(|| {
            names.iter().find_map(|words| {
                params.iter().find(|param| {
                    let name = param.name.to_lowercase();
                    words.iter().all(|word| name.contains(word))
                        && !exclude.iter().any(|word| name.contains(word))
                        && usable(param)
                })
            })
        })
}

const POWER: &[&str] = &["w", "kw"];
const VOLTS: &[&str] = &["v"];
const HERTZ: &[&str] = &["hz"];
const PERCENT: &[&str] = &["%"];
const AMPS: &[&str] = &["a"];
const NOT_RATINGS: &[&str] = &["rated", "rating", "second"];

fn pv_watts(params: &[Param]) -> Option<f64> {
    let parts: Vec<f64> = ["bt_output_power1", "bt_output_power2", "bt_inputpower_1", "bt_inputpower_2", "bt_inp_power_2"]
        .iter()
        .filter_map(|id| params.iter().find(|param| param.id == *id))
        .filter_map(Param::watts)
        .collect();
    if parts.iter().any(|watts| *watts > 0.0) {
        return Some(parts.iter().sum());
    }
    find(
        params,
        &["bt_output_power", "pv_pow", "pv_input_power", "pv_power"],
        &[&["pv", "power"], &["solar", "power"]],
        &["pv1", "pv2", "rated", "rating"],
        POWER,
    )
    .and_then(Param::watts)
    .or_else(|| (!parts.is_empty()).then_some(0.0))
}

fn pv_strings(params: &[Param]) -> Vec<PvString> {
    (1..=4)
        .filter_map(|index| {
            let label = format!("pv{index}");
            let pick = |word: &str, units: &[&str]| {
                params.iter().find(|param| {
                    let name = param.name.to_lowercase().replace(' ', "");
                    name.contains(&label)
                        && name.contains(word)
                        && units.iter().any(|unit| param.unit.trim().eq_ignore_ascii_case(unit))
                })
            };
            let watts = pick("power", POWER).and_then(Param::watts);
            let volts = pick("voltage", VOLTS).and_then(Param::number);
            (watts.is_some() || volts.is_some()).then(|| PvString { name: format!("PV{index}"), watts, volts })
        })
        .collect()
}

/// Values under the names Solar Hub uses, filled from whatever WatchPower
/// calls them on this inverter model.
fn normalized(params: &[Param]) -> HashMap<&'static str, f64> {
    let mut values = HashMap::new();
    let mut put = |key: &'static str, value: Option<f64>| {
        if let Some(value) = value {
            values.insert(key, value);
        }
    };
    let battery_volts = find(
        params,
        &["bt_battery_voltage", "bt_vol"],
        &[&["battery", "voltage"]],
        &["cut", "bulk", "float", "rating", "rated"],
        VOLTS,
    )
    .and_then(Param::number);
    let battery_present = battery_volts.is_none_or(|volts| volts >= MIN_BATTERY_VOLTS);
    put("batteryDetected", Some(if battery_present { 1.0 } else { 0.0 }));
    if battery_present {
        put(
            "batterySOC",
            find(params, &["bt_battery_capacity", "bt_cap"], &[&["battery", "capacity"], &["soc"]], &[], PERCENT)
                .and_then(Param::number),
        );
        put("batteryVoltage", battery_volts);
        put(
            "batteryChargeCurrent",
            find(params, &["bt_battery_charging_current"], &[&["battery", "charg", "current"]], &["discharg", "max"], AMPS)
                .and_then(Param::number),
        );
        put(
            "batteryDischargeCurrent",
            find(params, &["bt_battery_discharge_current"], &[&["battery", "discharg", "current"]], &["max"], AMPS)
                .and_then(Param::number),
        );
    }
    put("pvInputPower", pv_watts(params));
    put(
        "outputActivePower",
        find(
            params,
            &["bt_load_active_power_sole", "bt_load_active_power", "bc_pow"],
            &[&["output", "active", "power"], &["load", "active", "power"], &["load", "power"]],
            &["rated", "rating", "apparent"],
            POWER,
        )
        .and_then(Param::watts),
    );
    put(
        "loadPercentage",
        find(params, &["bt_output_load_percent", "bc_per"], &[&["load", "percent"]], &[], PERCENT).and_then(Param::number),
    );
    put(
        "acInputVoltage",
        find(params, &["bt_grid_voltage", "gd_vol"], &[&["grid", "voltage"], &["ac", "input", "voltage"]], NOT_RATINGS, VOLTS)
            .and_then(Param::number),
    );
    put(
        "acInputFrequency",
        find(params, &["bt_grid_frequency", "gd_fre"], &[&["grid", "frequency"], &["ac", "input", "frequency"]], NOT_RATINGS, HERTZ)
            .and_then(Param::number),
    );
    put(
        "outputVoltage",
        find(params, &["bt_ac_output_voltage", "bc_vol"], &[&["output", "voltage"]], NOT_RATINGS, VOLTS).and_then(Param::number),
    );
    put(
        "outputFrequency",
        find(params, &["bt_ac_output_frequency", "bt_grid_ac_frequency"], &[&["output", "frequency"]], NOT_RATINGS, HERTZ)
            .and_then(Param::number),
    );
    values
}

fn find_label(params: &[Param], words: &[&str]) -> Option<String> {
    params
        .iter()
        .find(|param| {
            let name = param.name.to_lowercase();
            words.iter().all(|word| name.contains(word)) && !param.value.trim().is_empty()
        })
        .map(|param| param.value.trim().to_string())
}

fn parse_control_fields(dat: &Value) -> Vec<ControlField> {
    dat.get("field")
        .and_then(Value::as_array)
        .map(|fields| {
            fields
                .iter()
                .filter_map(|field| {
                    let id = field.get("id").map(text).filter(|id| !id.is_empty())?;
                    let options = field
                        .get("item")
                        .and_then(Value::as_array)
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(|item| Some((text(item.get("key")?), text(item.get("val")?))))
                                .collect()
                        })
                        .unwrap_or_default();
                    Some(ControlField { name: field.get("name").map(text).unwrap_or_else(|| id.clone()), id, options })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn control_for<'a>(fields: &'a [ControlField], words: &[&str]) -> Option<&'a ControlField> {
    fields.iter().find(|field| {
        let name = field.name.to_lowercase();
        words.iter().all(|word| name.contains(word))
    })
}

fn squash(label: &str) -> String {
    label.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase()
}

/// WatchPower's output priority in Solar Hub's terms: 0 Solar (solar, grid,
/// battery), 1 SBG (solar, battery, grid), 2 Utility. Confirmed with the user.
pub fn classify_output(label: &str) -> Option<u32> {
    let label = squash(label);
    if label.contains("sbu") || label.contains("solarbatteryutility") {
        Some(1)
    } else if label.contains("sub") || label.contains("solarutilitybattery") || label.starts_with("sol") {
        Some(0)
    } else if label.starts_with("uti") || label.starts_with("grid") {
        Some(2)
    } else {
        None
    }
}

/// Charger priority: 0 Solar first, 1 Solar and utility, 2 Solar only.
/// Utility first has no match and keeps WatchPower's own name.
pub fn classify_charger(label: &str) -> Option<u32> {
    let label = squash(label);
    if label.contains("only") || label == "oso" {
        Some(2)
    } else if label.contains("and") || label == "snu" || (label.contains("solar") && label.contains("utility")) {
        Some(1)
    } else if label.starts_with("solar") || label == "cso" {
        Some(0)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DayHistory {
    Samples(Vec<SolarPoint>),
    Unavailable,
}

fn day_history_action(query: &str, day: NaiveDate, page: usize) -> String {
    format!(
        "&action=queryDeviceDataOneDayPaging&{query}&date={}&page={page}&pagesize={DAY_PAGE_SIZE}",
        day.format("%Y-%m-%d")
    )
}

#[derive(Debug, PartialEq)]
struct DayPage {
    points: Vec<SolarPoint>,
    rows: usize,
    total: Option<usize>,
}

struct DayColumns {
    time: usize,
    load: (usize, f64),
    grid: usize,
    pv: Vec<(usize, f64)>,
    discharge_a: Option<usize>,
    battery_v: Option<usize>,
}

fn title_text(entry: &Value) -> String {
    match entry {
        Value::Object(map) => map.get("title").map(text).unwrap_or_default(),
        other => text(other),
    }
    .to_lowercase()
}

fn power_scale(title: &str) -> f64 {
    if title.contains("(kw)") || title.contains("[kw]") { 1000.0 } else { 1.0 }
}

fn any_word(title: &str, words: &[&str]) -> bool {
    words.iter().any(|word| title.contains(word))
}

fn day_columns(titles: &[String]) -> Option<DayColumns> {
    let positions = |keep: &dyn Fn(&str) -> bool| -> Vec<usize> {
        titles.iter().enumerate().filter(|(_, title)| keep(title)).map(|(index, _)| index).collect()
    };
    let time = positions(&|title| title.contains("timestamp"))
        .first()
        .copied()
        .or_else(|| positions(&|title| title == "time" || title == "date" || title.contains("date/time")).first().copied())
        .or_else(|| positions(&|title| title.contains("time")).first().copied())?;
    let not_power = ["voltage", "current", "frequency", "rated", "rating", "percent", "%", "apparent", "energy"];
    let load = positions(&|title| title.contains("output active power"))
        .first()
        .copied()
        .or_else(|| {
            positions(&|title| title.contains("load") && any_word(title, &["power", "(w)", "(kw)"]) && !any_word(title, &not_power))
                .first()
                .copied()
        })
        .map(|index| (index, power_scale(&titles[index])))?;
    let grid = positions(&|title| {
        (title.contains("ac input voltage") || title.contains("grid voltage") || title.contains("mains voltage"))
            && !any_word(title, &["range", "rated", "rating", "frequency", "high", "low"])
    })
    .first()
    .copied()?;
    let pv_all = positions(&|title| title.contains("pv") && title.contains("power") && !any_word(title, &not_power));
    let pv_total: Vec<usize> = pv_all.iter().copied().filter(|index| titles[*index].contains("total")).collect();
    let pv = if pv_total.is_empty() { pv_all } else { pv_total };
    let pv = pv.into_iter().map(|index| (index, power_scale(&titles[index]))).collect();
    let discharge_a = positions(&|title| title.contains("battery") && title.contains("discharge") && title.contains("current"))
        .first()
        .copied();
    let battery_v = positions(&|title| {
        title.contains("battery") && title.contains("voltage") && !any_word(title, &["rated", "rating", "cut", "back", "float", "bulk", "charge", "under", "low", "high", "stop"])
    })
    .first()
    .copied();
    Some(DayColumns { time, load, grid, pv, discharge_a, battery_v })
}

fn parse_row_time(value: &str) -> Option<NaiveDateTime> {
    let value = value.trim();
    ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M", "%Y/%m/%d %H:%M:%S", "%Y/%m/%d %H:%M"]
        .iter()
        .find_map(|format| NaiveDateTime::parse_from_str(value, format).ok())
}

/// `queryDeviceDataOneDayPaging`: `dat.title[].title` names the columns and
/// `dat.row[].field[]` holds each row's values in the same order. Columns are
/// found by name; `None` when the time, output power or grid voltage column is
/// missing.
fn parse_day_page(dat: &Value) -> Option<DayPage> {
    let titles: Vec<String> = dat.get("title")?.as_array()?.iter().map(title_text).collect();
    let columns = day_columns(&titles)?;
    let rows = dat.get("row").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let total = dat.get("total").and_then(number).map(|total| total as usize);
    let points = rows
        .iter()
        .filter_map(|row| {
            let fields = row.get("field")?.as_array()?;
            let value = |index: usize| fields.get(index).and_then(number);
            let at = parse_row_time(&text(fields.get(columns.time)?))?;
            let load_w = value(columns.load.0).map(|watts| (watts * columns.load.1).max(0.0));
            let grid_on = value(columns.grid).map(|volts| volts >= MAINS_PRESENT_VOLTS);
            let pv_values: Vec<f64> = columns.pv.iter().filter_map(|(index, scale)| value(*index).map(|watts| watts * scale)).collect();
            let pv_w = (!pv_values.is_empty()).then(|| pv_values.iter().sum::<f64>().max(0.0));
            let discharge_w = columns
                .discharge_a
                .and_then(value)
                .zip(columns.battery_v.and_then(value))
                .map(|(amps, volts)| (amps * volts).max(0.0));
            Some(SolarPoint { at, pv_w, load_w, grid_on, discharge_w })
        })
        .collect();
    Some(DayPage { points, rows: rows.len(), total })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn param(id: &str, name: &str, value: &str, unit: &str) -> Param {
        Param { id: id.into(), name: name.into(), value: value.into(), unit: unit.into() }
    }

    fn query_value<'a>(url: &'a str, key: &str) -> Option<&'a str> {
        url.split(['?', '&']).find_map(|pair| pair.strip_prefix(&format!("{key}=")))
    }

    fn device() -> WatchPowerDevice {
        WatchPowerDevice::from_json(&json!({"pn": "W0001", "sn": "AAA", "devcode": 2452, "devaddr": 1, "devalias": "NRE PV Max", "status": 0, "energyToday": "1.3130", "energyTotal": "4982.4210"})).unwrap()
    }

    #[test]
    fn login_url_is_signed_like_the_watchpower_app() {
        let url = login_url("test user@x.com", "secret", "1700000000000");
        assert!(url.starts_with("https://android.shinemonitor.com/public/?sign="), "{url}");
        assert_eq!(query_value(&url, "sign"), Some("52daa709fc3f20d9d41a2b2a5712793b47a91c22"));
        assert_eq!(query_value(&url, "usr"), Some("test+user%40x.com"));
        assert_eq!(query_value(&url, "company-key"), Some(COMPANY_KEY));
        assert!(!url.contains("secret"), "{url}");
    }

    #[test]
    fn calls_are_signed_with_salt_secret_token_and_action() {
        let url = signed_url("&action=webQueryDeviceEs&page=0&pagesize=50", "token123", "SECRET", "1700000000000");
        assert_eq!(query_value(&url, "sign"), Some("54cbfd492997c7f910bc5140464036dbd0f8a6b5"));
        assert_eq!(query_value(&url, "token"), Some("token123"));
        assert_eq!(query_value(&url, "action"), Some("webQueryDeviceEs"));
        assert!(!url.contains("SECRET"), "{url}");
    }

    #[test]
    fn form_encoding_matches_java() {
        assert_eq!(form_encode("a b+c@d.e-f_g*h~"), "a+b%2Bc%40d.e-f_g*h%7E");
    }

    #[test]
    fn jsonp_wrapped_replies_parse() {
        assert_eq!(parse_body("null({\"err\":0})"), Some(json!({"err": 0})));
        assert_eq!(parse_body(" {\"err\":261} "), Some(json!({"err": 261})));
        assert_eq!(parse_body("<html>"), None);
    }

    #[test]
    fn session_needs_token_and_secret() {
        let session = parse_session(&json!({"token": "t", "secret": "s", "expire": 604800})).unwrap();
        assert_eq!((session.token.as_str(), session.secret.as_str()), ("t", "s"));
        assert!(parse_session(&json!({"token": "t"})).is_none());
    }

    #[test]
    fn errors_are_explained() {
        let message = describe(&json!({"err": 263, "desc": "ERR_COLLECTOR_OFFLINE"}));
        assert!(message.contains("datalogger is offline"), "{message}");
        assert!(message.contains("263"), "{message}");
    }

    #[test]
    fn devices_parse_with_energy_and_status() {
        let dat = json!({"device": [
            {"pn": "W0001", "sn": "AAA", "devcode": 2452, "devaddr": 1, "devalias": "Roof", "status": 0, "energyToday": "1.3130"},
            {"pn": "W0002", "sn": "BBB", "devcode": "2451", "devaddr": "1", "status": 1},
            {"pn": "", "sn": "CCC", "devcode": 1}
        ]});
        let devices = parse_devices(&dat);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].display_name(), "Roof");
        assert_eq!(devices[0].energy_today_kwh, Some(1.313));
        assert_eq!(devices[1].display_name(), "BBB");
        assert_eq!(devices[1].devcode, 2451);
        assert!(!devices[1].online());
        assert_eq!(devices[1].status_name, "Offline");
        assert_eq!(devices[0].query(), "pn=W0001&sn=AAA&devcode=2452&devaddr=1");
    }

    fn nre_pv_max() -> (Value, Value) {
        let last = json!({"gts": "1796273178139", "pars": {
            "sy_": [{"id": "sy_std_machine_type", "par": "Machine type", "val": "Off Grid Tie"}],
            "gd_": [{"id": "gd_ac_input_rating_voltage", "par": "AC Output Rating Voltage", "unit": "V", "val": "230.0"},
                    {"id": "gd_ac_output_rating_active_power", "par": "AC output rating active power", "unit": "W", "val": "6000"},
                    {"id": "gd_grid_connected_reactive_power", "par": "AC output rating apparent power", "unit": "VA", "val": "6000"},
                    {"id": "gd_battery_rating_voltage_read", "par": "Battery Rating Voltage", "unit": "V", "val": "48.0"}],
            "bt_": [{"id": "bt_grid_voltage", "par": "Grid voltage", "unit": "V", "val": "249.8"},
                    {"id": "bt_grid_frequency", "par": "Grid frequency", "unit": "Hz", "val": "50.1"},
                    {"id": "bt_voltage_1", "par": "PV1 Input voltage", "unit": "V", "val": "372.2"},
                    {"id": "bt_inputpower_1", "par": "PV1 Input Power", "unit": "W", "val": "190"},
                    {"id": "bt_inp_power_2", "par": "PV2 Input Power", "unit": "W", "val": "0"},
                    {"id": "bt_ac_output_voltage", "par": "AC output voltage", "unit": "V", "val": "249.8"},
                    {"id": "bt_grid_ac_frequency", "par": "AC Output Frequency", "unit": "Hz", "val": "50.1"},
                    {"id": "bt_input2_current", "par": "Second AC output frequency", "unit": "Hz", "val": "49.0"},
                    {"id": "bt_output_load_percent", "par": "Output load percent", "unit": "%", "val": "4"},
                    {"id": "bt_load_active_power_sole", "par": "AC output active power", "unit": "W", "val": "237"}]
        }});
        let flow = json!([
            {"name": "Working Mode", "par": "model", "val": "Hybrid mode"},
            {"name": "Battery Capacity", "par": "bt_cap", "unit": "%", "val": "0"},
            {"name": "Battery Voltage", "par": "bt_vol", "unit": "V", "val": "1.7"},
            {"name": "PV Input total Power", "par": "pv_pow", "unit": "kW", "val": "0.1900"}
        ]);
        (last, flow)
    }

    #[test]
    fn data_times_are_read_as_the_loggers_local_clock() {
        use chrono::TimeZone as _;
        let gts = json!("1796284231819");
        let pakistan = chrono::FixedOffset::east_opt(5 * 3600).unwrap();
        let china = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
        let at = |zone: &chrono::FixedOffset, hour, minute| zone.with_ymd_and_hms(2026, 12, 3, hour, minute, 0).unwrap();
        let clock = |time: chrono::DateTime<chrono::FixedOffset>| time.format("%H:%M").to_string();

        assert_eq!(clock(data_moment(&gts, &pakistan, &at(&pakistan, 15, 54)).unwrap()), "15:50");
        assert_eq!(clock(data_moment(&gts, &pakistan, &at(&pakistan, 13, 0)).unwrap()), "12:50");
        assert_eq!(clock(data_moment(&gts, &china, &at(&china, 15, 54)).unwrap()), "15:50");
        assert_eq!(data_moment(&json!("not a time"), &pakistan, &at(&pakistan, 15, 54)), None);
    }

    #[test]
    fn an_nre_pv_max_reading_is_built_from_its_replies() {
        let (last, flow) = nre_pv_max();
        let mut groups = last_data_groups(&last);
        groups.insert(0, ParamGroup { title: "Summary".into(), params: flow_power_params(&flow) });
        assert_eq!(groups.iter().map(|group| group.title.as_str()).collect::<Vec<_>>(), ["Summary", "Live", "Ratings", "System"]);
        let params: Vec<Param> = groups.iter().flat_map(|group| group.params.iter().cloned()).collect();
        let at = data_moment(&last["gts"], &chrono::Local, &chrono::Local::now()).unwrap();
        let controls = ControlValues { output: Some("Solar-Utility-Battery".into()), charger: Some("Solar first".into()), battery_type: None };
        let reading = build_reading(device(), groups, &params, controls, Some(at), at + chrono::Duration::minutes(180));

        assert_eq!(reading.pv_w, Some(190.0));
        assert_eq!(reading.pv_strings, vec![
            PvString { name: "PV1".into(), watts: Some(190.0), volts: Some(372.2) },
            PvString { name: "PV2".into(), watts: Some(0.0), volts: None },
        ]);
        assert_eq!(reading.load_w, Some(237.0));
        assert_eq!(reading.load_percent, Some(4.0));
        assert_eq!(reading.output_hz, Some(50.1));
        assert_eq!(reading.output_v, Some(249.8));
        assert_eq!((reading.grid_v, reading.grid_on), (Some(249.8), Some(true)));
        assert_eq!(reading.working_mode.as_deref(), Some("Hybrid mode"));
        assert_eq!(reading.output_mode, Some(0));
        assert_eq!(reading.charger_priority.as_deref(), Some("Solar first"));
        assert!(!reading.battery_detected);
        assert_eq!((reading.battery_soc, reading.battery_v), (None, None));
        assert_eq!(reading.rated_power_w, Some(6000.0));
        assert_eq!(reading.battery_rated_v, Some(48.0));
        assert_eq!(reading.data_age_minutes, Some(180));
        assert!(reading.stale);
        assert_eq!(reading.device.energy_total_kwh, Some(4982.421));
    }

    #[test]
    fn a_connected_battery_is_read() {
        let params = vec![
            param("bt_battery_capacity", "Battery Capacity", "87", "%"),
            param("bt_battery_voltage", "Battery Voltage", "51.2", "V"),
            param("x1", "Battery Discharge Current", "12", "A"),
            param("x2", "Battery Charging Current", "3", "A"),
        ];
        let values = normalized(&params);
        assert_eq!(values["batteryDetected"], 1.0);
        assert_eq!(values["batterySOC"], 87.0);
        assert_eq!(values["batteryVoltage"], 51.2);
        assert_eq!(values["batteryChargeCurrent"], 3.0);
        assert_eq!(values["batteryDischargeCurrent"], 12.0);
    }

    #[test]
    fn pv_strings_are_added_when_reported_separately() {
        let params = vec![
            param("bt_output_power", "PV power", "0", "W"),
            param("bt_output_power1", "PV1 power", "700", "W"),
            param("bt_output_power2", "PV2 power", "500", "W"),
        ];
        assert_eq!(pv_watts(&params), Some(1200.0));
    }

    #[test]
    fn output_priority_names_map_to_app_modes() {
        assert_eq!(classify_output("Solar first"), Some(0));
        assert_eq!(classify_output("SUB priority"), Some(0));
        assert_eq!(classify_output("Solar-Utility-Battery"), Some(0));
        assert_eq!(classify_output("SBU priority"), Some(1));
        assert_eq!(classify_output("Solar-Battery-Utility"), Some(1));
        assert_eq!(classify_output("Utility first"), Some(2));
        assert_eq!(classify_output("2"), None);
    }

    #[test]
    fn charger_priority_names_map_to_app_modes() {
        assert_eq!(classify_charger("Solar first"), Some(0));
        assert_eq!(classify_charger("Solar and utility"), Some(1));
        assert_eq!(classify_charger("Only solar"), Some(2));
        assert_eq!(classify_charger("Utility first"), None);
    }

    #[test]
    fn control_fields_parse_with_options() {
        let dat = json!({"field": [
            {"id": "bse_output_source_priority", "name": "Output source priority", "item": [
                {"key": "0", "val": "Utility first"}, {"key": "1", "val": "Solar first"}, {"key": "2", "val": "SBU priority"}
            ]},
            {"id": "bat_max_charge", "name": "Max Charging Current", "unit": "A"}
        ]});
        let fields = parse_control_fields(&dat);
        let output = control_for(&fields, &["output", "priority"]).unwrap();
        assert_eq!(output.id, "bse_output_source_priority");
        assert_eq!(output.options[2], ("2".to_string(), "SBU priority".to_string()));
        assert!(control_for(&fields, &["charg", "priority"]).is_none());
    }

    fn day_page() -> Value {
        json!({
            "total": 3,
            "page": 0,
            "pagesize": 100,
            "title": [
                {"title": "Timestamp"},
                {"title": "AC Input Voltage(V)"},
                {"title": "AC Input Frequency(Hz)"},
                {"title": "PV1 Input Power(W)"},
                {"title": "PV2 Input Power(W)"},
                {"title": "Output Active Power(W)"},
                {"title": "Output Apparent Power(VA)"},
                {"title": "Battery Voltage(V)"},
                {"title": "Battery Discharge Current(A)"},
                {"title": "Battery Charging Current(A)"}
            ],
            "row": [
                {"field": ["2026-12-03 10:00:00", "231.2", "50.0", "800", "400", "950", "1000", "52.1", "0", "5"]},
                {"field": ["2026-12-03 10:05:00", "0.0", "0.0", "0", "0", "600", "650", "50.0", "12", "0"]},
                {"field": ["2026-12-03 10:10:00", "230.0", "50.0", "", "", "", "", "", "", ""]}
            ]
        })
    }

    #[test]
    fn day_history_rows_are_read_by_column_title() {
        let page = parse_day_page(&day_page()).unwrap();
        assert_eq!((page.rows, page.total), (3, Some(3)));
        let at = |minute: u32| chrono::NaiveDate::from_ymd_opt(2026, 12, 3).unwrap().and_hms_opt(10, minute, 0).unwrap();
        assert_eq!(
            page.points[0],
            SolarPoint { at: at(0), pv_w: Some(1200.0), load_w: Some(950.0), grid_on: Some(true), discharge_w: Some(0.0) }
        );
        assert_eq!(
            page.points[1],
            SolarPoint { at: at(5), pv_w: Some(0.0), load_w: Some(600.0), grid_on: Some(false), discharge_w: Some(600.0) }
        );
        assert_eq!(page.points[2].load_w, None);
        assert_eq!(page.points[2].pv_w, None);
        assert_eq!(page.points[2].discharge_w, None);
    }

    #[test]
    fn day_history_titles_match_loosely() {
        let dat = json!({
            "title": [{"title": "time"}, {"title": "Grid Voltage"}, {"title": "PV Input Total Power(kW)"}, {"title": "PV1 Input Power(W)"}, {"title": "Load Power(W)"}],
            "row": [{"field": ["2026-12-03 10:00", "225", "1.5", "900", "700"]}]
        });
        let page = parse_day_page(&dat).unwrap();
        assert_eq!(page.points[0].pv_w, Some(1500.0));
        assert_eq!(page.points[0].load_w, Some(700.0));
        assert_eq!(page.points[0].grid_on, Some(true));
        assert_eq!(page.points[0].discharge_w, None);
    }

    #[test]
    fn day_history_without_the_needed_columns_is_unusable() {
        let no_load = json!({"title": [{"title": "Timestamp"}, {"title": "AC Input Voltage"}], "row": [{"field": ["2026-12-03 10:00:00", "230"]}]});
        assert!(parse_day_page(&no_load).is_none());
        let no_grid = json!({"title": [{"title": "Timestamp"}, {"title": "Output Active Power"}], "row": []});
        assert!(parse_day_page(&no_grid).is_none());
        assert!(parse_day_page(&Value::Null).is_none());
        let empty = json!({"title": [{"title": "Timestamp"}, {"title": "AC Input Voltage"}, {"title": "Output Active Power"}], "row": []});
        assert_eq!(parse_day_page(&empty).map(|page| page.points.len()), Some(0));
    }

    #[test]
    fn day_history_is_a_paged_read_only_query() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        let action = day_history_action("pn=P&sn=S&devcode=2400&devaddr=1", day, 2);
        assert_eq!(
            action,
            "&action=queryDeviceDataOneDayPaging&pn=P&sn=S&devcode=2400&devaddr=1&date=2026-12-03&page=2&pagesize=100"
        );
        assert_eq!(action_name(&action), "queryDeviceDataOneDayPaging");
    }

    #[test]
    fn action_names_are_logged_without_parameters() {
        assert_eq!(action_name("&action=querySPDeviceLastData&pn=1"), "querySPDeviceLastData");
    }
}
