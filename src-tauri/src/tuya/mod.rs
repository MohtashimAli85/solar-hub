pub mod commands;
pub mod push;
pub mod runner;
pub mod schedule;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use schedule::Schedule;

const TIMEOUT: Duration = Duration::from_secs(10);
const LOG_LIMIT: usize = 100;
const HISTORY_DAYS: usize = 60;
/// A counter that jumps by more than this between samples was reset, not used.
const MAX_COUNTER_STEP_KWH: f64 = 50.0;

/// Tuya data centers. Pakistan accounts are normally on Central Europe.
pub const REGIONS: [(&str, &str, &str); 7] = [
    ("eu", "Central Europe (Pakistan, usually)", "https://openapi.tuyaeu.com"),
    ("india", "India", "https://openapi.tuyain.com"),
    ("eu_west", "Western Europe", "https://openapi-weaz.tuyaeu.com"),
    ("us", "Western America", "https://openapi.tuyaus.com"),
    ("us_east", "Eastern America", "https://openapi-ueaz.tuyaus.com"),
    ("cn", "China", "https://openapi.tuyacn.com"),
    ("sg", "Singapore", "https://openapi-sg.iotbing.com"),
];

fn host_for(region: &str) -> &'static str {
    REGIONS.iter().find(|(key, _, _)| *key == region).map_or(REGIONS[0].2, |(_, _, host)| host)
}

/// A device the family added. `scales` are Tuya's decimal places for the
/// metering codes, so a raw `cur_power` of 1234 can mean 123.4 W.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TuyaDevice {
    pub id: String,
    pub name: String,
    pub switch_code: String,
    /// What the device draws when on, for planning.
    #[serde(default)]
    pub watts: Option<f64>,
    /// Switch off when the battery falls below this %.
    #[serde(default)]
    pub cut_below_soc: Option<f64>,
    /// Switch off when the grid goes off, once per outage.
    #[serde(default)]
    pub cut_on_outage: bool,
    #[serde(default)]
    pub scales: HashMap<String, i32>,
    /// A water-level sensor that stops this device when the tank is full.
    #[serde(default)]
    pub tank_sensor: Option<String>,
}

impl TuyaDevice {
    /// A water sensor has no switch.
    pub fn is_sensor(&self) -> bool {
        self.switch_code.is_empty()
    }
}

/// What a tank's water sensor says.
#[derive(Debug, Clone, PartialEq)]
pub enum Tank {
    Dry,
    Full,
    /// Offline or no reading, with the reason.
    Unknown(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TuyaConfig {
    pub region: String,
    pub access_id: String,
    /// The Tuya/Smart Life account linked to the cloud project.
    pub uid: String,
    #[serde(default)]
    pub devices: Vec<TuyaDevice>,
    #[serde(default)]
    pub schedules: Vec<Schedule>,
    /// Unix seconds at which a device that was switched on for a set time goes off.
    #[serde(default)]
    pub pending_off: HashMap<String, i64>,
    /// Cost of one kWh, for the energy summary.
    #[serde(default)]
    pub price_per_kwh: Option<f64>,
    /// kWh used per day ("YYYY-MM-DD"), per device.
    #[serde(default)]
    pub history: HashMap<String, BTreeMap<String, f64>>,
    /// The last energy counter reading per device, to turn it into daily use.
    #[serde(default)]
    pub counters: HashMap<String, f64>,
}

impl Default for TuyaConfig {
    fn default() -> Self {
        Self {
            region: REGIONS[0].0.into(),
            access_id: String::new(),
            uid: String::new(),
            devices: vec![],
            schedules: vec![],
            pending_off: HashMap::new(),
            price_per_kwh: None,
            history: HashMap::new(),
            counters: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceState {
    pub id: String,
    pub online: bool,
    pub on: Option<bool>,
    pub power_w: Option<f64>,
    pub voltage_v: Option<f64>,
    pub current_a: Option<f64>,
    pub energy_kwh: Option<f64>,
    /// Water sensors: true when the pins are wet.
    pub wet: Option<bool>,
    pub battery_pct: Option<f64>,
    /// Unix seconds when a timed run ends.
    pub off_at: Option<i64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CloudDevice {
    pub id: String,
    pub name: String,
    pub category: String,
    pub online: bool,
    pub already_added: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CloudScene {
    pub home_id: String,
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogEntry {
    pub at: String,
    pub device: String,
    pub message: String,
}

struct Token {
    value: String,
    expires: Instant,
}

#[derive(Clone)]
pub struct TuyaState {
    pub config: Arc<Mutex<TuyaConfig>>,
    secret: Arc<Mutex<String>>,
    token: Arc<Mutex<Option<Token>>>,
    log: Arc<Mutex<Vec<LogEntry>>>,
    /// Why each schedule is waiting or failing, by schedule id.
    pub notes: Arc<Mutex<HashMap<String, String>>>,
    http: reqwest::Client,
    /// Fired by the push listener when a guarded device reports something.
    pub wake: Arc<tokio::sync::Notify>,
    /// True while the push connection is up, so polling can relax.
    pub push_up: Arc<std::sync::atomic::AtomicBool>,
    /// Alerts the phone's watch service posts, because the phone build has no notification plugin.
    outbox: Arc<std::sync::Mutex<Vec<(String, String)>>>,
}

/// Tuya signs the query parameters in alphabetical order.
fn sorted_query(path_and_query: &str) -> String {
    let Some((path, query)) = path_and_query.split_once('?') else { return path_and_query.to_string() };
    let mut pairs: Vec<&str> = query.split('&').filter(|pair| !pair.is_empty()).collect();
    pairs.sort_by_key(|pair| pair.split('=').next().unwrap_or_default());
    format!("{path}?{}", pairs.join("&"))
}

pub fn string_to_sign(method: &str, body: &str, path_and_query: &str) -> String {
    let path_and_query = sorted_query(path_and_query);
    let body_hash = hex::encode(Sha256::digest(body.as_bytes()));
    format!("{method}\n{body_hash}\n\n{path_and_query}")
}

/// Tuya's HMAC-SHA256 signature: the secret signs
/// `client_id + access_token + t + nonce + stringToSign`, in upper-case hex.
pub fn sign(secret: &str, client_id: &str, token: &str, t: &str, nonce: &str, string_to_sign: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes any key length");
    mac.update(format!("{client_id}{token}{t}{nonce}{string_to_sign}").as_bytes());
    hex::encode_upper(mac.finalize().into_bytes())
}

impl TuyaState {
    pub fn new(config: TuyaConfig, secret: String) -> Self {
        Self {
            config: Arc::new(Mutex::new(config)),
            secret: Arc::new(Mutex::new(secret)),
            token: Arc::new(Mutex::new(None)),
            log: Arc::new(Mutex::new(Vec::new())),
            notes: Arc::new(Mutex::new(HashMap::new())),
            http: reqwest::Client::builder().timeout(TIMEOUT).build().unwrap_or_default(),
            wake: Arc::new(tokio::sync::Notify::new()),
            push_up: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            outbox: Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    pub async fn set_secret(&self, secret: String) {
        *self.secret.lock().await = secret;
        *self.token.lock().await = None;
    }

    pub fn queue_alert(&self, title: &str, body: &str) {
        let mut outbox = self.outbox.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        outbox.push((title.to_string(), body.to_string()));
        if outbox.len() > 20 {
            outbox.remove(0);
        }
    }

    pub fn take_alerts(&self) -> Vec<(String, String)> {
        std::mem::take(&mut *self.outbox.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
    }

    pub async fn has_secret(&self) -> bool {
        !self.secret.lock().await.is_empty()
    }

    pub async fn forget_token(&self) {
        *self.token.lock().await = None;
    }

    pub async fn log(&self, device: &str, message: impl Into<String>) {
        let message = message.into();
        tracing::info!("tuya {device}: {message}");
        let mut log = self.log.lock().await;
        log.push(LogEntry { at: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(), device: device.into(), message });
        if log.len() > LOG_LIMIT {
            let extra = log.len() - LOG_LIMIT;
            log.drain(..extra);
        }
    }

    pub async fn log_entries(&self) -> Vec<LogEntry> {
        self.log.lock().await.iter().rev().cloned().collect()
    }

    async fn credentials(&self) -> Result<(String, String, String), String> {
        let config = self.config.lock().await;
        let secret = self.secret.lock().await.clone();
        if config.access_id.is_empty() || secret.is_empty() {
            return Err("Add the Tuya Access ID and Access Secret in Settings first.".into());
        }
        Ok((host_for(&config.region).to_string(), config.access_id.clone(), secret))
    }

    async fn send(&self, method: &str, path: &str, body: Option<&Value>, token: &str) -> Result<Value, String> {
        let (host, client_id, secret) = self.credentials().await?;
        let body_text = body.map(Value::to_string).unwrap_or_default();
        let t = chrono::Utc::now().timestamp_millis().to_string();
        let nonce = uuid::Uuid::new_v4().to_string();
        let signature = sign(&secret, &client_id, token, &t, &nonce, &string_to_sign(method, &body_text, path));
        let url = format!("{host}{}", sorted_query(path));
        let mut request = match method {
            "POST" => self.http.post(url),
            _ => self.http.get(url),
        }
        .header("client_id", &client_id)
        .header("sign", signature)
        .header("t", &t)
        .header("nonce", &nonce)
        .header("sign_method", "HMAC-SHA256");
        if !token.is_empty() {
            request = request.header("access_token", token);
        }
        if body.is_some() {
            request = request.header("Content-Type", "application/json").body(body_text);
        }
        let response = request.send().await.map_err(|error| format!("Could not reach Tuya: {error}"))?;
        let value: Value = response.json().await.map_err(|error| format!("Tuya sent an unreadable reply: {error}"))?;
        if value.get("success").and_then(Value::as_bool) == Some(true) {
            return Ok(value.get("result").cloned().unwrap_or(Value::Null));
        }
        let code = value.get("code").and_then(Value::as_i64).unwrap_or(0);
        let message = value.get("msg").and_then(Value::as_str).unwrap_or("unknown error");
        Err(format!("Tuya refused ({code}): {message}"))
    }

    async fn access_token(&self) -> Result<String, String> {
        let mut slot = self.token.lock().await;
        if let Some(token) = slot.as_ref().filter(|token| token.expires > Instant::now()) {
            return Ok(token.value.clone());
        }
        let result = self.send("GET", "/v1.0/token?grant_type=1", None, "").await?;
        let value = result.get("access_token").and_then(Value::as_str).ok_or("Tuya sent no access token")?.to_string();
        let lifetime = result.get("expire_time").and_then(Value::as_u64).unwrap_or(7200);
        *slot = Some(Token { value: value.clone(), expires: Instant::now() + Duration::from_secs(lifetime.saturating_sub(120)) });
        Ok(value)
    }

    /// A signed call with a token; a stale token (1010) is renewed once.
    pub async fn call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
        for attempt in 0..2 {
            let token = self.access_token().await?;
            match self.send(method, path, body.as_ref(), &token).await {
                Err(error) if attempt == 0 && error.contains("(1010)") => self.forget_token().await,
                other => return other,
            }
        }
        Err("Tuya kept refusing the access token".into())
    }

    pub async fn cloud_devices(&self) -> Result<Vec<CloudDevice>, String> {
        let (uid, added) = {
            let config = self.config.lock().await;
            (config.uid.clone(), config.devices.iter().map(|device| device.id.clone()).collect::<Vec<_>>())
        };
        if uid.is_empty() {
            return Err("Enter the linked account's UID in Settings first.".into());
        }
        let result = self.call("GET", &format!("/v1.0/users/{uid}/devices"), None).await?;
        let list = result.as_array().cloned().unwrap_or_default();
        Ok(list
            .iter()
            .filter_map(|item| {
                let id = item.get("id")?.as_str()?.to_string();
                Some(CloudDevice {
                    name: item.get("name").and_then(Value::as_str).unwrap_or(&id).to_string(),
                    category: item.get("category").and_then(Value::as_str).unwrap_or("").to_string(),
                    online: item.get("online").and_then(Value::as_bool).unwrap_or(false),
                    already_added: added.contains(&id),
                    id,
                })
            })
            .collect())
    }

    pub async fn raw_status(&self, id: &str) -> Result<Vec<(String, Value)>, String> {
        let result = self.call("GET", &format!("/v1.0/devices/{id}/status"), None).await?;
        Ok(parse_status(&result))
    }

    /// Unlike `raw_status`, this says whether Tuya currently sees the device online.
    pub async fn device_info(&self, id: &str) -> Result<(bool, Vec<(String, Value)>), String> {
        let result = self.call("GET", &format!("/v1.0/devices/{id}"), None).await?;
        let online = result.get("online").and_then(Value::as_bool).unwrap_or(true);
        Ok((online, result.get("status").map(parse_status).unwrap_or_default()))
    }

    pub async fn tank_level(&self, sensor_id: &str) -> Tank {
        match self.device_info(sensor_id).await {
            Ok((true, status)) => match water_wet(&status) {
                Some(true) => Tank::Full,
                Some(false) => Tank::Dry,
                None => Tank::Unknown("the water sensor sent no reading".into()),
            },
            Ok((false, _)) => Tank::Unknown("the water sensor is offline".into()),
            Err(error) => Tank::Unknown(format!("the water sensor could not be read ({error})")),
        }
    }

    pub async fn scales(&self, id: &str) -> HashMap<String, i32> {
        let Ok(result) = self.call("GET", &format!("/v1.0/devices/{id}/specifications"), None).await else {
            return HashMap::new();
        };
        result
            .get("status")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        let code = item.get("code")?.as_str()?.to_string();
                        let values: Value = serde_json::from_str(item.get("values")?.as_str()?).ok()?;
                        Some((code, values.get("scale")?.as_i64()? as i32))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Smart Life's own tap-to-run scenes, across the account's homes.
    /// Rebuilds daily energy from the breaker's own report log in Tuya (what Smart Life charts)
    /// and merges it into the local history. Returns the number of device-days imported.
    pub async fn import_energy(&self, today: chrono::NaiveDate, offset_secs: i64, days: i64) -> Result<usize, String> {
        const MAX_PAGES: usize = 60;
        let devices = self.config.lock().await.devices.clone();
        let end_ms = chrono::Utc::now().timestamp_millis();
        let start_ms = end_ms - days * 86_400_000;
        let mut imported: Vec<(String, String, f64)> = Vec::new();
        let mut last_error = None;
        for device in &devices {
            // add_ele reports increments; the totals report a running counter.
            for (code, default_scale, incremental) in [("add_ele", 3, true), ("forward_energy_total", 2, false), ("total_forward_energy", 2, false)] {
                let scale = device.scales.get(code).copied().unwrap_or(default_scale);
                let mut points: Vec<(i64, f64)> = Vec::new();
                let mut row_key = String::new();
                for _ in 0..MAX_PAGES {
                    let mut path = format!("/v1.0/devices/{}/logs?codes={code}&end_time={end_ms}&query_type=1&size=100&start_time={start_ms}&type=7", device.id);
                    if !row_key.is_empty() {
                        path.push_str(&format!("&start_row_key={row_key}"));
                    }
                    let result = match self.call("GET", &path, None).await {
                        Ok(result) => result,
                        Err(error) => {
                            last_error = Some(error);
                            break;
                        }
                    };
                    for log in result.get("logs").and_then(Value::as_array).into_iter().flatten() {
                        let value = log.get("value").and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|t| t.parse().ok())));
                        if let (Some(at), Some(value)) = (log.get("event_time").and_then(Value::as_i64), value) {
                            points.push((at, value / 10f64.powi(scale)));
                        }
                    }
                    row_key = result.get("next_row_key").and_then(Value::as_str).unwrap_or_default().to_string();
                    if row_key.is_empty() || !result.get("has_next").and_then(Value::as_bool).unwrap_or(false) {
                        break;
                    }
                }
                if points.is_empty() {
                    continue;
                }
                points.sort_by_key(|(at, _)| *at);
                let mut daily: BTreeMap<String, f64> = BTreeMap::new();
                let mut before: Option<f64> = None;
                for (at, value) in points {
                    let used = if incremental { value } else { before.map_or(0.0, |b| value - b) };
                    before = Some(value);
                    if !(0.0..MAX_COUNTER_STEP_KWH).contains(&used) {
                        continue;
                    }
                    let local = chrono::DateTime::from_timestamp_millis(at).map(|time| (time + chrono::Duration::seconds(offset_secs)).date_naive());
                    if let Some(day) = local.filter(|day| *day <= today) {
                        *daily.entry(day.to_string()).or_insert(0.0) += used;
                    }
                }
                imported.extend(daily.into_iter().map(|(day, kwh)| (device.id.clone(), day, kwh)));
                break;
            }
        }
        if imported.is_empty() {
            return Err(last_error.unwrap_or_else(|| "Tuya's log has no energy reports for these devices.".into()));
        }
        let count = imported.len();
        let mut config = self.config.lock().await;
        for (id, day, kwh) in imported {
            let entry = config.history.entry(id).or_default().entry(day).or_insert(0.0);
            *entry = entry.max(kwh);
        }
        Ok(count)
    }

    pub async fn cloud_scenes(&self) -> Result<Vec<CloudScene>, String> {
        let uid = self.config.lock().await.uid.clone();
        if uid.is_empty() {
            return Err("Enter the linked account's UID in Settings first.".into());
        }
        let homes = self.call("GET", &format!("/v1.0/users/{uid}/homes"), None).await?;
        let mut scenes = Vec::new();
        for home in homes.as_array().cloned().unwrap_or_default() {
            let Some(home_id) = home.get("home_id").map(|id| id.to_string().trim_matches('"').to_string()) else { continue };
            let list = self.call("GET", &format!("/v1.1/homes/{home_id}/scenes"), None).await?;
            for scene in list.as_array().cloned().unwrap_or_default() {
                let Some(scene_id) = scene.get("scene_id").and_then(Value::as_str) else { continue };
                scenes.push(CloudScene {
                    home_id: home_id.clone(),
                    id: scene_id.to_string(),
                    name: scene.get("name").and_then(Value::as_str).unwrap_or(scene_id).to_string(),
                });
            }
        }
        Ok(scenes)
    }

    pub async fn run_scene(&self, home_id: &str, scene_id: &str) -> Result<(), String> {
        self.call("POST", &format!("/v1.0/homes/{home_id}/scenes/{scene_id}/trigger"), Some(json!({}))).await?;
        Ok(())
    }

    pub async fn device_online(&self, id: &str) -> bool {
        self.call("GET", &format!("/v1.0/devices/{id}"), None)
            .await
            .ok()
            .and_then(|device| device.get("online").and_then(Value::as_bool))
            .unwrap_or(false)
    }

    pub async fn state_of(&self, device: &TuyaDevice) -> DeviceState {
        let mut state = DeviceState {
            id: device.id.clone(),
            online: false,
            on: None,
            power_w: None,
            voltage_v: None,
            current_a: None,
            energy_kwh: None,
            wet: None,
            battery_pct: None,
            off_at: self.config.lock().await.pending_off.get(&device.id).copied(),
            error: None,
        };
        if device.is_sensor() {
            match self.device_info(&device.id).await {
                Ok((online, status)) => {
                    state.online = online;
                    state.wet = water_wet(&status);
                    state.battery_pct = scaled(&status, device, "battery_percentage", 0);
                }
                Err(error) => state.error = Some(error),
            }
            return state;
        }
        match self.raw_status(&device.id).await {
            Ok(status) => {
                state.online = true;
                apply_status(&mut state, device, &status);
            }
            Err(error) => state.error = Some(error),
        }
        state
    }

    pub async fn set_switch(&self, device: &TuyaDevice, on: bool) -> Result<(), String> {
        let body = json!({ "commands": [{ "code": device.switch_code, "value": on }] });
        self.call("POST", &format!("/v1.0/devices/{}/commands", device.id), Some(body)).await?;
        Ok(())
    }
}

/// Adds what a device used since the last sample to today's total: the
/// difference of its energy counter when it has one, otherwise its power
/// over the time elapsed.
pub fn record_energy(config: &mut TuyaConfig, id: &str, date: chrono::NaiveDate, counter: Option<f64>, power_w: Option<f64>, elapsed_s: f64) {
    let used = match counter {
        Some(now) => config
            .counters
            .insert(id.to_string(), now)
            .map(|before| now - before)
            .filter(|delta| (0.0..MAX_COUNTER_STEP_KWH).contains(delta)),
        None => power_w.map(|watts| watts * elapsed_s / 3_600_000.0),
    };
    let Some(used) = used.filter(|kwh| *kwh > 0.0) else { return };
    let days = config.history.entry(id.to_string()).or_default();
    *days.entry(date.to_string()).or_insert(0.0) += used;
    while days.len() > HISTORY_DAYS {
        days.pop_first();
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceEnergy {
    pub id: String,
    pub today_kwh: f64,
    pub month_kwh: f64,
    /// The last 14 days, oldest first.
    pub days: Vec<(String, f64)>,
}

pub fn energy_summary(config: &TuyaConfig, today: chrono::NaiveDate) -> Vec<DeviceEnergy> {
    let month = today.format("%Y-%m").to_string();
    config
        .devices
        .iter()
        .map(|device| {
            let days = config.history.get(&device.id);
            let sum = |keep: &dyn Fn(&str) -> bool| days.map_or(0.0, |days| days.iter().filter(|(day, _)| keep(day)).map(|(_, kwh)| kwh).sum());
            let recent = (0..14)
                .rev()
                .map(|ago| {
                    let day = (today - chrono::Duration::days(ago)).to_string();
                    let kwh = days.and_then(|days| days.get(&day)).copied().unwrap_or(0.0);
                    (day, kwh)
                })
                .collect();
            DeviceEnergy {
                id: device.id.clone(),
                today_kwh: sum(&|day| day == today.to_string()),
                month_kwh: sum(&|day| day.starts_with(&month)),
                days: recent,
            }
        })
        .collect()
}

fn scaled(status: &[(String, Value)], device: &TuyaDevice, code: &str, default_scale: i32) -> Option<f64> {
    let raw = status.iter().find(|(name, _)| name == code)?.1.as_f64()?;
    let scale = device.scales.get(code).copied().unwrap_or(default_scale);
    Some(raw / 10f64.powi(scale))
}

pub fn apply_status(state: &mut DeviceState, device: &TuyaDevice, status: &[(String, Value)]) {
    state.on = status.iter().find(|(code, _)| *code == device.switch_code).and_then(|(_, value)| value.as_bool());
    state.power_w = scaled(status, device, "cur_power", 1);
    state.voltage_v = scaled(status, device, "cur_voltage", 1);
    state.current_a = scaled(status, device, "cur_current", 3);
    state.energy_kwh = scaled(status, device, "add_ele", 3)
        .or_else(|| scaled(status, device, "forward_energy_total", 2))
        .or_else(|| scaled(status, device, "total_forward_energy", 2));
    // Circuit breakers (Tuya category dlq) pack the live meter into `phase_a`.
    if state.power_w.is_none() && state.voltage_v.is_none() && state.current_a.is_none() {
        if let Some((volts, amps, watts)) = status
            .iter()
            .find(|(code, _)| code == "phase_a")
            .and_then(|(_, value)| value.as_str())
            .and_then(decode_phase)
        {
            state.voltage_v = Some(volts);
            state.current_a = Some(amps);
            state.power_w = Some(watts);
        }
    }
}

/// `phase_a` is 8 bytes: voltage in 0.1 V (2 bytes), current in mA (3 bytes), power in W (3 bytes).
fn decode_phase(encoded: &str) -> Option<(f64, f64, f64)> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).ok()?;
    let [v1, v2, c1, c2, c3, p1, p2, p3, ..] = bytes[..] else { return None };
    let be = |parts: &[u8]| parts.iter().fold(0u32, |acc, byte| acc << 8 | u32::from(*byte));
    Some((f64::from(be(&[v1, v2])) / 10.0, f64::from(be(&[c1, c2, c3])) / 1000.0, f64::from(be(&[p1, p2, p3]))))
}

/// The code that switches the device: `switch_1` on breakers and plugs,
/// `switch` on some, in that order.
fn parse_status(value: &Value) -> Vec<(String, Value)> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| Some((item.get("code")?.as_str()?.to_string(), item.get("value")?.clone())))
                .collect()
        })
        .unwrap_or_default()
}

/// True when a water sensor reports water ("alarm"), false when dry ("normal").
pub fn water_wet(status: &[(String, Value)]) -> Option<bool> {
    status.iter().find(|(code, _)| matches!(code.as_str(), "watersensor_state" | "water_sensor_state" | "water_state")).and_then(|(_, value)| match value {
        Value::Bool(wet) => Some(*wet),
        Value::String(text) => match text.to_ascii_lowercase().as_str() {
            "alarm" | "wet" | "1" | "true" => Some(true),
            "normal" | "dry" | "0" | "false" => Some(false),
            _ => None,
        },
        _ => None,
    })
}

pub fn pick_switch_code(status: &[(String, Value)]) -> Option<String> {
    ["switch_1", "switch"]
        .into_iter()
        .find(|wanted| status.iter().any(|(code, value)| code == wanted && value.is_boolean()))
        .map(String::from)
        .or_else(|| {
            status
                .iter()
                .find(|(code, value)| code.starts_with("switch") && value.is_boolean())
                .map(|(code, _)| code.clone())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> TuyaDevice {
        TuyaDevice {
            id: "d".into(),
            name: "Pump".into(),
            switch_code: "switch_1".into(),
            watts: None,
            cut_below_soc: None,
            cut_on_outage: false,
            tank_sensor: None,
            scales: HashMap::new(),
        }
    }

    #[test]
    fn string_to_sign_hashes_the_body_and_keeps_the_query() {
        // SHA-256 of the empty string.
        assert_eq!(
            string_to_sign("GET", "", "/v1.0/token?grant_type=1"),
            "GET\ne3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\n\n/v1.0/token?grant_type=1"
        );
    }

    #[test]
    fn water_sensor_alarm_means_wet() {
        let status = |value: &str| vec![("watersensor_state".to_string(), json!(value))];
        assert_eq!(water_wet(&status("alarm")), Some(true));
        assert_eq!(water_wet(&status("normal")), Some(false));
        assert_eq!(water_wet(&status("???")), None);
        assert_eq!(water_wet(&[("switch_1".to_string(), json!(true))]), None);
    }

    #[test]
    fn query_parameters_are_signed_in_alphabetical_order() {
        assert!(string_to_sign("GET", "", "/p?start_day=2&code=x&end_day=3").ends_with("/p?code=x&end_day=3&start_day=2"));
    }

    #[test]
    fn signature_is_upper_hex_hmac_sha256() {
        // HMAC-SHA256 key "key", message "The quick brown fox jumps over the lazy dog" (RFC 4231 style vector).
        let signature = sign("key", "The quick ", "brown fox ", "jumps ", "over ", "the lazy dog");
        assert_eq!(signature, "F7BC83F430538424B13298E6AA6FB143EF4D59A14946175997479DBC2D1A3CD8");
    }

    #[test]
    fn metering_uses_the_device_scales_or_sensible_defaults() {
        let status = vec![
            ("switch_1".to_string(), json!(true)),
            ("cur_power".to_string(), json!(12345)),
            ("cur_voltage".to_string(), json!(2301)),
            ("cur_current".to_string(), json!(5400)),
            ("add_ele".to_string(), json!(1500)),
        ];
        let mut state = DeviceState {
            id: "d".into(),
            online: true,
            on: None,
            power_w: None,
            voltage_v: None,
            current_a: None,
            energy_kwh: None,
            wet: None,
            battery_pct: None,
            off_at: None,
            error: None,
        };
        apply_status(&mut state, &device(), &status);
        assert_eq!(state.on, Some(true));
        assert_eq!(state.power_w, Some(1234.5));
        assert_eq!(state.voltage_v, Some(230.1));
        assert_eq!(state.current_a, Some(5.4));
        assert_eq!(state.energy_kwh, Some(1.5));

        let mut custom = device();
        custom.scales.insert("cur_power".into(), 0);
        apply_status(&mut state, &custom, &status);
        assert_eq!(state.power_w, Some(12345.0));
    }

    #[test]
    fn reads_the_packed_breaker_meter() {
        // 230.1 V, 5.4 A, 1200 W.
        let mut state = DeviceState {
            id: "d".into(),
            online: true,
            on: None,
            power_w: None,
            voltage_v: None,
            current_a: None,
            energy_kwh: None,
            wet: None,
            battery_pct: None,
            off_at: None,
            error: None,
        };
        let mut breaker = device();
        breaker.switch_code = "switch".into();
        use base64::Engine as _;
        let packed = base64::engine::general_purpose::STANDARD.encode([0x08, 0xFD, 0x00, 0x15, 0x18, 0x00, 0x04, 0xB0]);
        let status = vec![("switch".to_string(), json!(true)), ("phase_a".to_string(), json!(packed))];
        apply_status(&mut state, &breaker, &status);
        assert_eq!(state.voltage_v, Some(230.1));
        assert_eq!(state.current_a, Some(5.4));
        assert_eq!(state.power_w, Some(1200.0));
    }

    #[test]
    fn energy_uses_the_counter_difference_or_integrates_power() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 6, 10).unwrap();
        let mut config = TuyaConfig::default();
        config.devices.push(device());
        record_energy(&mut config, "d", day, Some(10.0), None, 300.0);
        record_energy(&mut config, "d", day, Some(10.4), None, 300.0);
        record_energy(&mut config, "d", day, Some(0.1), None, 300.0); // counter reset: ignored
        record_energy(&mut config, "d", day, Some(0.6), None, 300.0);
        let summary = energy_summary(&config, day);
        assert!((summary[0].today_kwh - 0.9).abs() < 1e-9);
        assert!((summary[0].month_kwh - 0.9).abs() < 1e-9);

        let mut metered = TuyaConfig::default();
        metered.devices.push(device());
        record_energy(&mut metered, "d", day, None, Some(1200.0), 1800.0); // 1.2 kW for 30 min
        assert!((energy_summary(&metered, day)[0].today_kwh - 0.6).abs() < 1e-9);
    }

    #[test]
    fn picks_the_boolean_switch_code() {
        let status = vec![("countdown_1".to_string(), json!(0)), ("switch".to_string(), json!(false))];
        assert_eq!(pick_switch_code(&status).as_deref(), Some("switch"));
        assert_eq!(pick_switch_code(&[("cur_power".to_string(), json!(1))]), None);
    }
}
