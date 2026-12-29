//! Live readings straight from the inverter's Wi-Fi dongle, over the home
//! network, with no cloud delay.
//!
//! WatchPower's dongle (an EyeBond collector) normally dials out to the cloud
//! and uploads every few minutes. Told where to connect with a small UDP
//! message, it also opens a session to this app, and relays the inverter's own
//! PI18 commands. The cloud keeps receiving its uploads meanwhile.

use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::time::{sleep, timeout};

mod share;

use super::alerts;
use super::types::MAINS_PRESENT_VOLTS;
use super::watchpower::{status_name, WatchPowerReading};
use crate::storage::{load_local_settings, save_local_settings as store_local_settings};

const UDP_PORT: u16 = 58899;
const TCP_PORT: u16 = 8899;
const HEADER: usize = 8;
const FC_HEARTBEAT: u8 = 1;
const FC_FORWARD: u8 = 4;
const MAX_FRAME: usize = 4096;
const POLL_EVERY: Duration = Duration::from_secs(2);
const HEARTBEAT_EVERY: Duration = Duration::from_secs(60);
const REPLY_WAIT: Duration = Duration::from_secs(6);
const ACCEPT_WAIT: Duration = Duration::from_secs(15);
const DISCOVERY_WAIT: Duration = Duration::from_secs(2);
const FRESH_FOR: Duration = Duration::from_secs(10);
const RETRY_FIRST: Duration = Duration::from_secs(3);
const RETRY_MAX: Duration = Duration::from_secs(30);
const HISTORY_KEEP_MS: i64 = 30 * 60 * 1000;
const SLOW_POLL_EVERY: u32 = 5;
const ALERT_LOG_KEEP: usize = 30;
const ALERT_GAP_MS: i64 = 5_000;
const MIN_BATTERY_VOLTS: f64 = 5.0;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LocalSettings {
    pub enabled: bool,
    /// The dongle's address; empty means find it by broadcast.
    pub dongle_ip: String,
    /// Optional household key: devices sharing the live reading sign it, so strangers on the network can't forge it.
    #[serde(default)]
    pub share_key: String,
}

/// One `^P005GS` reading: what the inverter is doing right now.
/// One point of the live chart (the last half hour, kept in memory only).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LivePoint {
    /// Unix milliseconds.
    pub t: i64,
    pub pv_w: f64,
    pub load_w: f64,
    pub grid_v: f64,
    pub grid_on: bool,
    pub soc: f64,
    pub battery_v: f64,
    pub charge_a: f64,
    pub discharge_a: f64,
}

impl LivePoint {
    fn from(values: &LiveValues, t: i64) -> Self {
        LivePoint {
            t,
            pv_w: values.pv_w.iter().sum(),
            load_w: values.output_w,
            grid_v: values.grid_v,
            grid_on: values.grid_v >= MAINS_PRESENT_VOLTS,
            soc: values.battery_soc,
            battery_v: values.battery_v,
            charge_a: values.battery_charge_a,
            discharge_a: values.battery_discharge_a,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveValues {
    pub grid_v: f64,
    pub grid_hz: f64,
    pub output_v: f64,
    pub output_hz: f64,
    pub output_va: f64,
    pub output_w: f64,
    pub load_percent: f64,
    pub battery_v: f64,
    pub battery_discharge_a: f64,
    pub battery_charge_a: f64,
    pub battery_soc: f64,
    pub pv_w: [f64; 2],
    pub pv_v: [f64; 2],
    /// From `^P006MOD`, refreshed every few polls.
    pub mode: Option<String>,
    /// Fault code and the positions of the raised warning flags from `^P005FWS`.
    pub fault_code: Option<u32>,
    pub warnings: Option<Vec<usize>>,
    /// The `^P005FWS` reply as the inverter sent it.
    #[serde(default)]
    pub fws_raw: Option<String>,
}

impl LiveValues {
    /// Replaces the cloud's (minutes-old) figures with these live ones.
    pub fn apply(&self, reading: &mut WatchPowerReading, age: Duration) {
        reading.grid_v = Some(self.grid_v);
        reading.grid_hz = Some(self.grid_hz);
        reading.grid_on = Some(self.grid_v >= MAINS_PRESENT_VOLTS);
        reading.output_v = Some(self.output_v);
        reading.output_hz = Some(self.output_hz);
        reading.load_w = Some(self.output_w);
        reading.load_percent = Some(self.load_percent);
        reading.pv_w = Some(self.pv_w.iter().sum());
        for (index, string) in reading.pv_strings.iter_mut().enumerate() {
            if let (Some(watts), Some(volts)) = (self.pv_w.get(index), self.pv_v.get(index)) {
                string.watts = Some(*watts);
                string.volts = Some(*volts);
            }
        }
        if self.battery_v >= MIN_BATTERY_VOLTS {
            reading.battery_v = Some(self.battery_v);
            reading.battery_charge_a = Some(self.battery_charge_a);
            reading.battery_discharge_a = Some(self.battery_discharge_a);
            reading.battery_soc = Some(self.battery_soc);
        }
        if let Some(mode) = &self.mode {
            reading.working_mode = Some(mode.clone());
        }
        reading.alerts = match self.fault_code {
            Some(code) => alerts::decode(code, self.warnings.as_deref().unwrap_or(&[])),
            None => Vec::new(),
        };
        if let Some(code) = self.fault_code {
            // A notice such as "battery needs charging" isn't a warning state.
            let real_warning = reading.alerts.iter().any(|alert| alert.kind == "warning" && !alert.benign);
            let status = if code > 0 { 2 } else if real_warning { 4 } else { 0 };
            if matches!(reading.device.status, 2 | 4) && reading.device.status != status {
                let why = if reading.alerts.is_empty() { "reports no matching fault or warning" } else { "only reports a harmless notice" };
                reading.cloud_status_note = Some(format!(
                    "WatchPower's cloud lists this inverter as \"{}\", but the inverter itself {why} right now.",
                    reading.device.status_name
                ));
            }
            reading.device.status = status;
            reading.device.status_name = status_name(status).to_string();
        }
        reading.live_alert = alerts::summary(&reading.alerts);
        let now = chrono::Local::now();
        reading.data_time = Some(now.to_rfc3339());
        reading.data_age_minutes = Some(0);
        reading.stale = false;
        reading.live = true;
        reading.live_age_secs = Some(age.as_secs_f64());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Off,
    Connecting,
    Live,
    Retrying,
}

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Phase::Off => "off",
            Phase::Connecting => "connecting",
            Phase::Live => "live",
            Phase::Retrying => "retrying",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Follower,
    Leader,
}

struct Shared {
    role: Role,
    my_id: u64,
    settings: LocalSettings,
    phase: Phase,
    error: Option<String>,
    found_ip: Option<IpAddr>,
    collector_pn: Option<String>,
    live: Option<(Instant, LiveValues)>,
    history: VecDeque<LivePoint>,
    alert_log: VecDeque<AlertEvent>,
}

/// A fault or warning the live link saw, kept after it has cleared.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AlertEvent {
    /// Unix milliseconds when it was first seen.
    pub at: i64,
    /// Unix milliseconds when it was last seen.
    pub last_seen: i64,
    pub alert: alerts::InverterAlert,
    /// The inverter's raw `^P005FWS` reply when it was first seen.
    pub raw: Option<String>,
}

impl Shared {
    fn log_alerts(&mut self, values: &LiveValues, t: i64) {
        let Some(code) = values.fault_code else { return };
        for alert in alerts::decode(code, values.warnings.as_deref().unwrap_or(&[])) {
            // The same alert still showing is one event, not a new one every poll.
            match self.alert_log.iter_mut().find(|event| event.alert == alert && t - event.last_seen <= 2 * ALERT_GAP_MS) {
                Some(event) => event.last_seen = t,
                None => {
                    tracing::info!("inverter alert: {} (raw FWS {:?})", alert.title, values.fws_raw);
                    self.alert_log.push_back(AlertEvent { at: t, last_seen: t, alert, raw: values.fws_raw.clone() })
                }
            }
        }
        while self.alert_log.len() > ALERT_LOG_KEEP {
            self.alert_log.pop_front();
        }
    }

    fn publish(&mut self, values: LiveValues, at: Instant) {
        let t = chrono::Utc::now().timestamp_millis();
        self.log_alerts(&values, t);
        self.history.push_back(LivePoint::from(&values, t));
        while self.history.front().is_some_and(|point| t - point.t > HISTORY_KEEP_MS) {
            self.history.pop_front();
        }
        self.phase = Phase::Live;
        self.error = None;
        self.live = Some((at, values));
    }
}

/// What the leader shares with the other devices on the home network.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveSnapshot {
    pub values: LiveValues,
    pub age_secs: f64,
    pub pn: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LocalStatus {
    /// "leader" holds the connection to the module; "follower" reads from the leader.
    pub role: &'static str,
    pub enabled: bool,
    pub dongle_ip: String,
    /// Whether a household key is set (the key itself is never sent to the screen).
    pub keyed: bool,
    pub phase: &'static str,
    pub found_ip: Option<String>,
    pub collector_pn: Option<String>,
    pub error: Option<String>,
    pub age_secs: Option<f64>,
}

#[derive(Clone)]
pub struct LocalLink {
    state: Arc<Mutex<Shared>>,
    task: Arc<Mutex<Option<tauri::async_runtime::JoinHandle<()>>>>,
}

impl Default for LocalLink {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalLink {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(Shared {
                settings: LocalSettings::default(),
                phase: Phase::Off,
                error: None,
                found_ip: None,
                collector_pn: None,
                role: Role::Follower,
                my_id: rand::random(),
                live: None,
                history: VecDeque::new(),
                alert_log: VecDeque::new(),
            })),
            task: Arc::new(Mutex::new(None)),
        }
    }

    /// Applies new settings: stops the running link and, if enabled, starts a fresh one.
    fn settings(&self) -> LocalSettings {
        self.state.lock().unwrap().settings.clone()
    }

    pub fn configure(&self, settings: LocalSettings) {
        if let Some(task) = self.task.lock().unwrap().take() {
            task.abort();
        }
        let enabled = settings.enabled;
        {
            let mut state = self.state.lock().unwrap();
            state.settings = settings.clone();
            state.phase = if enabled { Phase::Connecting } else { Phase::Off };
            state.role = Role::Follower;
            state.error = None;
            state.found_ip = None;
            state.collector_pn = None;
            state.live = None;
            state.history.clear();
        }
        if enabled {
            let state = self.state.clone();
            *self.task.lock().unwrap() = Some(tauri::async_runtime::spawn(share::run(state, settings)));
        }
    }

    pub fn fresh(&self) -> Option<(LiveValues, Duration, Option<String>)> {
        let state = self.state.lock().unwrap();
        let (at, values) = state.live.as_ref()?;
        (at.elapsed() <= FRESH_FOR).then(|| (values.clone(), at.elapsed(), state.collector_pn.clone()))
    }

    /// Puts live values onto a cloud reading when the dongle's are fresh and belong to that inverter.
    pub fn overlay(&self, reading: &mut WatchPowerReading) -> bool {
        let Some((values, age, pn)) = self.fresh() else { return false };
        if pn.is_some_and(|pn| !pn.eq_ignore_ascii_case(&reading.device.pn)) {
            return false;
        }
        values.apply(reading, age);
        true
    }

    /// Faults and warnings seen since the app started, newest first.
    pub fn alert_log(&self) -> Vec<AlertEvent> {
        self.state.lock().unwrap().alert_log.iter().rev().cloned().collect()
    }

    pub fn history(&self) -> Vec<LivePoint> {
        self.state.lock().unwrap().history.iter().cloned().collect()
    }

    pub fn status(&self) -> LocalStatus {
        let state = self.state.lock().unwrap();
        LocalStatus {
            role: match (state.settings.enabled, state.role) {
                (false, _) => "off",
                (true, Role::Leader) => "leader",
                (true, Role::Follower) => "follower",
            },
            enabled: state.settings.enabled,
            dongle_ip: state.settings.dongle_ip.clone(),
            keyed: !state.settings.share_key.is_empty(),
            phase: state.phase.name(),
            found_ip: state.found_ip.map(|ip| ip.to_string()),
            collector_pn: state.collector_pn.clone(),
            error: state.error.clone(),
            age_secs: state.live.as_ref().map(|(at, _)| at.elapsed().as_secs_f64()),
        }
    }
}

async fn run(state: Arc<Mutex<Shared>>, settings: LocalSettings) {
    let mut backoff = RETRY_FIRST;
    loop {
        let mut got_data = false;
        let result = session(&state, &settings, &mut got_data).await;
        if got_data {
            backoff = RETRY_FIRST;
        }
        let message = result.err().unwrap_or_else(|| "The dongle closed the connection".into());
        tracing::warn!("local inverter link: {message}");
        {
            let mut state = state.lock().unwrap();
            state.phase = Phase::Retrying;
            state.error = Some(message);
        }
        sleep(backoff).await;
        backoff = (backoff * 2).min(RETRY_MAX);
    }
}

async fn session(state: &Arc<Mutex<Shared>>, settings: &LocalSettings, got_data: &mut bool) -> Result<(), String> {
    state.lock().unwrap().phase = Phase::Connecting;
    let listener = TcpListener::bind(("0.0.0.0", TCP_PORT))
        .await
        .map_err(|error| format!("Couldn't listen on port {TCP_PORT} for the dongle: {error}"))?;
    let dongle = redirect(settings).await?;
    state.lock().unwrap().found_ip = Some(dongle);
    let mut stream = accept_from(&listener, dongle).await?;
    drop(listener);

    let mut tid: u16 = 0;
    let mut last_heartbeat = Instant::now();
    let mut cycle: u32 = 0;
    let mut slow_mode: Option<String> = None;
    let reply = exchange(&mut stream, &mut tid, FC_HEARTBEAT, &heartbeat_payload()).await?;
    remember_pn(state, &reply);
    loop {
        let started = Instant::now();
        if last_heartbeat.elapsed() >= HEARTBEAT_EVERY {
            let reply = exchange(&mut stream, &mut tid, FC_HEARTBEAT, &heartbeat_payload()).await?;
            remember_pn(state, &reply);
            last_heartbeat = Instant::now();
        }
        let reply = exchange(&mut stream, &mut tid, FC_FORWARD, &pi18_request("^P005GS")).await?;
        let mut values = parse_gs(&pi18_body(&reply)?)?;
        // A warning can last only seconds, so faults are read every cycle; the mode can wait.
        let fws_body = exchange(&mut stream, &mut tid, FC_FORWARD, &pi18_request("^P005FWS"))
            .await
            .ok()
            .and_then(|reply| pi18_body(&reply).ok());
        let fws = fws_body.as_deref().and_then(parse_fws);
        if cycle % SLOW_POLL_EVERY == 0 {
            // The mode is nice to have; a failed read mustn't drop the link.
            let mode = exchange(&mut stream, &mut tid, FC_FORWARD, &pi18_request("^P006MOD")).await.ok();
            slow_mode = mode.and_then(|reply| pi18_body(&reply).ok()).map(|body| mode_name(&body));
        }
        cycle = cycle.wrapping_add(1);
        values.mode = slow_mode.clone();
        values.fault_code = fws.as_ref().map(|(code, _)| *code);
        values.fws_raw = fws.as_ref().and(fws_body);
        values.warnings = fws.map(|(_, raised)| raised);
        {
            let mut state = state.lock().unwrap();
            state.publish(values, Instant::now());
        }
        *got_data = true;
        sleep(POLL_EVERY.saturating_sub(started.elapsed())).await;
    }
}

fn remember_pn(state: &Arc<Mutex<Shared>>, heartbeat_reply: &[u8]) {
    if let Some(pn) = collector_pn(heartbeat_reply) {
        state.lock().unwrap().collector_pn = Some(pn);
    }
}

/// Tells the dongle to connect to this computer; returns the dongle's address.
async fn redirect(settings: &LocalSettings) -> Result<IpAddr, String> {
    let explicit = settings.dongle_ip.trim().parse::<Ipv4Addr>().ok();
    if !settings.dongle_ip.trim().is_empty() && explicit.is_none() {
        return Err(format!("\"{}\" isn't a valid IP address", settings.dongle_ip.trim()));
    }
    let me = lan_ip_towards(explicit.unwrap_or(Ipv4Addr::new(8, 8, 8, 8))).await?;
    let targets: Vec<SocketAddr> = match explicit {
        Some(ip) => vec![SocketAddr::new(ip.into(), UDP_PORT)],
        None => {
            let [a, b, c, _] = me.octets();
            vec![
                SocketAddr::new(Ipv4Addr::BROADCAST.into(), UDP_PORT),
                SocketAddr::new(Ipv4Addr::new(a, b, c, 255).into(), UDP_PORT),
            ]
        }
    };
    let socket = UdpSocket::bind("0.0.0.0:0").await.map_err(|error| error.to_string())?;
    socket.set_broadcast(true).map_err(|error| error.to_string())?;
    let message = redirect_message(me);
    let mut buffer = [0u8; 256];
    for _ in 0..3 {
        for target in &targets {
            let _ = socket.send_to(message.as_bytes(), target).await;
        }
        let deadline = Instant::now() + DISCOVERY_WAIT;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            let Ok(Ok((len, from))) = timeout(left, socket.recv_from(&mut buffer)).await else { break };
            let wanted = explicit.is_none_or(|ip| from.ip() == IpAddr::V4(ip));
            if wanted && is_redirect_ack(&buffer[..len]) {
                return Ok(from.ip());
            }
        }
    }
    Err(match explicit {
        Some(ip) => format!("The Wi-Fi dongle at {ip} didn't answer. Check its address and that it is on this network."),
        None => "No Wi-Fi dongle answered on this network. Enter its IP address in Settings.".into(),
    })
}

fn redirect_message(me: Ipv4Addr) -> String {
    format!("set>server={me}:{TCP_PORT};")
}

fn is_redirect_ack(data: &[u8]) -> bool {
    data.starts_with(b"rsp>server=1")
}

/// The address this computer has on the network that reaches `target`.
async fn lan_ip_towards(target: Ipv4Addr) -> Result<Ipv4Addr, String> {
    let socket = UdpSocket::bind("0.0.0.0:0").await.map_err(|error| error.to_string())?;
    socket
        .connect((target, UDP_PORT))
        .await
        .map_err(|_| "This computer isn't on a network".to_string())?;
    match socket.local_addr().map_err(|error| error.to_string())?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() => Ok(ip),
        _ => Err("This computer isn't on a network".into()),
    }
}

async fn accept_from(listener: &TcpListener, dongle: IpAddr) -> Result<TcpStream, String> {
    let deadline = Instant::now() + ACCEPT_WAIT;
    loop {
        let left = deadline
            .checked_duration_since(Instant::now())
            .ok_or("The dongle agreed to connect but never did")?;
        match timeout(left, listener.accept()).await {
            Ok(Ok((stream, from))) if from.ip() == dongle => return Ok(stream),
            Ok(Ok(_)) => continue,
            Ok(Err(error)) => return Err(error.to_string()),
            Err(_) => return Err("The dongle agreed to connect but never did".into()),
        }
    }
}

#[derive(Debug, PartialEq)]
struct Frame {
    tid: u16,
    fcode: u8,
    payload: Vec<u8>,
}

fn frame(tid: u16, fcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + payload.len());
    out.extend_from_slice(&tid.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    out.push(1);
    out.push(fcode);
    out.extend_from_slice(payload);
    out
}

/// The 6-byte UTC time and the upload interval the dongle should use.
fn heartbeat_payload() -> Vec<u8> {
    use chrono::{Datelike, Timelike};
    let now = chrono::Utc::now();
    let mut payload = vec![
        (now.year() - 2000) as u8,
        now.month() as u8,
        now.day() as u8,
        now.hour() as u8,
        now.minute() as u8,
        now.second() as u8,
    ];
    payload.extend_from_slice(&60u16.to_be_bytes());
    payload
}

fn collector_pn(heartbeat_reply: &[u8]) -> Option<String> {
    let pn = heartbeat_reply.get(..14)?;
    let text = std::str::from_utf8(pn).ok()?.trim_end_matches('\0');
    (!text.is_empty() && text.is_ascii()).then(|| text.to_string())
}

async fn read_frame(stream: &mut TcpStream) -> Result<Frame, String> {
    let mut header = [0u8; HEADER];
    stream.read_exact(&mut header).await.map_err(|error| format!("Lost the dongle: {error}"))?;
    let tid = u16::from_be_bytes([header[0], header[1]]);
    let total = u16::from_be_bytes([header[4], header[5]]) as usize + 6;
    if !(HEADER..=MAX_FRAME).contains(&total) {
        return Err("The dongle sent something Solar Hub couldn't read".into());
    }
    let mut payload = vec![0u8; total - HEADER];
    stream.read_exact(&mut payload).await.map_err(|error| format!("Lost the dongle: {error}"))?;
    Ok(Frame { tid, fcode: header[7], payload })
}

/// Sends one request and returns the payload of the matching reply.
async fn exchange(stream: &mut TcpStream, tid: &mut u16, fcode: u8, payload: &[u8]) -> Result<Vec<u8>, String> {
    *tid = tid.wrapping_add(1);
    let wanted = *tid;
    stream
        .write_all(&frame(wanted, fcode, payload))
        .await
        .map_err(|error| format!("Lost the dongle: {error}"))?;
    let wait = async {
        loop {
            let reply = read_frame(stream).await?;
            if reply.tid == wanted && reply.fcode == fcode {
                return Ok(reply.payload);
            }
        }
    };
    timeout(REPLY_WAIT, wait).await.map_err(|_| "The inverter didn't answer in time".to_string())?
}

fn crc16_xmodem(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for byte in data {
        crc ^= (*byte as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

fn pi18_request(command: &str) -> Vec<u8> {
    let mut out = command.as_bytes().to_vec();
    out.extend_from_slice(&crc16_xmodem(command.as_bytes()).to_be_bytes());
    out.push(b'\r');
    out
}

/// Checks a PI18 reply and returns what follows its `^Dnnn` prefix.
fn pi18_body(reply: &[u8]) -> Result<String, String> {
    if reply.len() < 6 || reply.last() != Some(&b'\r') {
        return Err("The inverter's reply was cut short".into());
    }
    let body = &reply[..reply.len() - 3];
    if crc16_xmodem(body).to_be_bytes() != reply[reply.len() - 3..reply.len() - 1] {
        return Err("The inverter's reply was corrupted".into());
    }
    let text = std::str::from_utf8(body).map_err(|_| "The inverter's reply wasn't text".to_string())?;
    match text.strip_prefix("^D") {
        Some(rest) if rest.get(..3).is_some_and(|count| count.bytes().all(|byte| byte.is_ascii_digit())) => {
            Ok(rest[3..].to_string())
        }
        _ => Err("The inverter said it didn't understand".into()),
    }
}

fn parse_gs(body: &str) -> Result<LiveValues, String> {
    let fields: Vec<&str> = body.split(',').map(str::trim).collect();
    if fields.len() < 20 {
        return Err("The inverter's status had fewer values than expected".into());
    }
    let number = |index: usize, divisor: f64| -> Result<f64, String> {
        fields[index]
            .parse::<f64>()
            .map(|value| value / divisor)
            .map_err(|_| "The inverter's status had a value that isn't a number".to_string())
    };
    Ok(LiveValues {
        grid_v: number(0, 10.0)?,
        grid_hz: number(1, 10.0)?,
        output_v: number(2, 10.0)?,
        output_hz: number(3, 10.0)?,
        output_va: number(4, 1.0)?,
        output_w: number(5, 1.0)?,
        load_percent: number(6, 1.0)?,
        battery_v: number(7, 10.0)?,
        battery_discharge_a: number(10, 1.0)?,
        battery_charge_a: number(11, 1.0)?,
        battery_soc: number(12, 1.0)?,
        pv_w: [number(16, 1.0)?, number(17, 1.0)?],
        pv_v: [number(18, 10.0)?, number(19, 10.0)?],
        mode: None,
        fault_code: None,
        warnings: None,
        fws_raw: None,
    })
}

/// Names the `^P006MOD` code the way WatchPower does.
fn mode_name(body: &str) -> String {
    match body.trim() {
        "00" => "Power on mode".into(),
        "01" => "Standby mode".into(),
        "02" => "Bypass mode".into(),
        "03" => "Battery mode".into(),
        "04" => "Fault mode".into(),
        "05" => "Hybrid mode".into(),
        other => format!("Mode {other}"),
    }
}

/// `^P005FWS`: a fault code, then one 0/1 flag per warning. Returns (fault code, positions of the warnings raised).
fn parse_fws(body: &str) -> Option<(u32, Vec<usize>)> {
    let mut fields = body.split(',').map(str::trim);
    let code = fields.next()?.parse::<u32>().ok()?;
    let warnings = fields.enumerate().filter(|(_, flag)| *flag == "1").map(|(index, _)| index).collect();
    Some((code, warnings))
}

/// Tells the notifier the moment the grid drops or returns, not minutes later.
fn watch_grid(app: AppHandle, link: LocalLink) {
    tauri::async_runtime::spawn(async move {
        let mut last: Option<bool> = None;
        loop {
            sleep(Duration::from_secs(1)).await;
            let Some((values, _, _)) = link.fresh() else { continue };
            let on = values.grid_v >= MAINS_PRESENT_VOLTS;
            if last != Some(on) {
                last = Some(on);
                if let Some(notifier) = app.try_state::<crate::notifications::Notifier>() {
                    notifier.observe(crate::notifications::Reading { grid_on: Some(on), ..Default::default() }).await;
                }
            }
        }
    });
}

#[tauri::command]
pub fn get_local_history(local: State<'_, LocalLink>) -> Vec<LivePoint> {
    local.history()
}

#[tauri::command]
pub fn get_bms_check(local: State<'_, LocalLink>, battery_type: Option<String>) -> super::bms_check::BmsCheck {
    super::bms_check::run(battery_type.as_deref(), &local.history(), &local.alert_log())
}

#[tauri::command]
pub fn get_local_alert_log(local: State<'_, LocalLink>) -> Vec<AlertEvent> {
    local.alert_log()
}

#[tauri::command]
pub fn get_local_status(local: State<'_, LocalLink>) -> LocalStatus {
    local.status()
}

#[tauri::command]
pub fn save_local_settings(
    app: AppHandle,
    local: State<'_, LocalLink>,
    enabled: bool,
    dongle_ip: String,
    share_key: Option<String>,
) -> Result<LocalStatus, String> {
    let dongle_ip = dongle_ip.trim().to_string();
    if !dongle_ip.is_empty() && dongle_ip.parse::<Ipv4Addr>().is_err() {
        return Err(format!("\"{dongle_ip}\" isn't a valid IP address"));
    }
    // Leaving the key out keeps the saved one; an empty key clears it.
    let share_key = share_key.map(|key| key.trim().to_string()).unwrap_or_else(|| local.settings().share_key);
    let settings = LocalSettings { enabled, dongle_ip, share_key };
    store_local_settings(&app, &settings)?;
    local.configure(settings);
    Ok(local.status())
}

/// Starts the link with the saved settings.
pub fn start(app: &AppHandle) {
    let link = LocalLink::new();
    link.configure(load_local_settings(app));
    watch_grid(app.clone(), link.clone());
    app.manage(link);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply_for(body: &str) -> Vec<u8> {
        let mut text = format!("^D{:03}{body}", body.len()).into_bytes();
        let crc = crc16_xmodem(&text).to_be_bytes();
        text.extend_from_slice(&crc);
        text.push(b'\r');
        text
    }

    const GS: &str = "2433,501,2433,501,0437,0372,007,015,000,000,000,000,000,034,000,000,0355,0000,3767,0000,0,2,0,1,1,2,1,0";

    #[test]
    fn request_matches_what_the_dongle_accepted() {
        assert_eq!(pi18_request("^P005GS"), b"^P005GSX\x14\r");
    }

    #[test]
    fn frames_use_the_length_field_the_dongle_expects() {
        let sent = frame(7, FC_FORWARD, b"abc");
        assert_eq!(sent, [0, 7, 0, 0, 0, 5, 1, 4, b'a', b'b', b'c']);
    }

    #[test]
    fn reads_the_live_status() {
        let values = parse_gs(&pi18_body(&reply_for(GS)).unwrap()).unwrap();
        assert_eq!(values.grid_v, 243.3);
        assert_eq!(values.grid_hz, 50.1);
        assert_eq!(values.output_w, 372.0);
        assert_eq!(values.load_percent, 7.0);
        assert_eq!(values.pv_w, [355.0, 0.0]);
        assert_eq!(values.pv_v, [376.7, 0.0]);
    }

    #[test]
    fn live_points_sum_the_strings_and_flag_the_grid() {
        let mut values = parse_gs(&pi18_body(&reply_for(GS)).unwrap()).unwrap();
        values.pv_w = [300.0, 100.0];
        let point = LivePoint::from(&values, 5);
        assert_eq!((point.pv_w, point.load_w, point.grid_on), (400.0, 372.0, true));
    }

    #[test]
    fn a_phone_understands_the_computers_snapshot() {
        let values = parse_gs(&pi18_body(&reply_for(GS)).unwrap()).unwrap();
        let sent = serde_json::to_string(&Some(LiveSnapshot { values: values.clone(), age_secs: 1.5, pn: Some("W1".into()) })).unwrap();
        let got: Option<LiveSnapshot> = serde_json::from_str(&sent).unwrap();
        assert_eq!(got.unwrap().values, values);
        assert!(serde_json::from_str::<Option<LiveSnapshot>>("null").unwrap().is_none());
    }

    #[test]
    fn reads_mode_and_faults() {
        assert_eq!(mode_name("05"), "Hybrid mode");
        assert_eq!(mode_name("09"), "Mode 09");
        assert_eq!(parse_fws("00,0,1,0,1"), Some((0, vec![1, 3])));
        assert_eq!(parse_fws("x"), None);
    }

    #[test]
    fn rejects_corrupt_or_unknown_replies() {
        let mut bad = reply_for(GS);
        bad[10] ^= 1;
        assert!(pi18_body(&bad).is_err());
        assert!(pi18_body(b"^0\x1b\xe3\r").is_err());
        assert!(parse_gs("2433,501").is_err());
    }

    #[test]
    fn finds_the_collector_pn_in_a_heartbeat_reply() {
        assert_eq!(collector_pn(b"W0035215319821").as_deref(), Some("W0035215319821"));
        assert_eq!(collector_pn(b"W003"), None);
    }

    #[test]
    fn redirect_message_and_ack() {
        assert_eq!(redirect_message(Ipv4Addr::new(192, 168, 100, 252)), "set>server=192.168.100.252:8899;");
        assert!(is_redirect_ack(b"rsp>server=1;"));
        assert!(!is_redirect_ack(b"rsp>server=0;"));
    }
}

#[cfg(test)]
mod alert_log_tests {
    use super::*;

    fn shared() -> Shared {
        Shared {
            role: Role::Leader,
            my_id: 0,
            settings: LocalSettings::default(),
            phase: Phase::Off,
            error: None,
            found_ip: None,
            collector_pn: None,
            live: None,
            history: VecDeque::new(),
            alert_log: VecDeque::new(),
        }
    }

    fn with_warnings(raised: &[usize]) -> LiveValues {
        LiveValues { fault_code: Some(0), warnings: Some(raised.to_vec()), ..parse_gs(TEST_GS).unwrap() }
    }

    const TEST_GS: &str = "2433,501,2433,501,0437,0372,007,015,000,000,000,000,000,034,000,000,0355,0000,3767,0000,0,2,0,1,1,2,1,0";

    #[test]
    fn a_warning_seen_in_a_row_is_one_event_and_a_return_is_another() {
        let mut state = shared();
        state.log_alerts(&with_warnings(&[5]), 1_000);
        state.log_alerts(&with_warnings(&[5]), 3_000);
        state.log_alerts(&with_warnings(&[]), 5_000);
        assert_eq!(state.alert_log.len(), 1);
        assert_eq!(state.alert_log[0].last_seen, 3_000);
        state.log_alerts(&with_warnings(&[5]), 60_000);
        assert_eq!(state.alert_log.len(), 2);
    }
}
