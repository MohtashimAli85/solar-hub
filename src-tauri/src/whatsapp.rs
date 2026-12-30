//! Forwards alerts to a WhatsApp group through `whatsapp-bridge`, a small
//! program the owner runs on their own phone (in Termux) or computer. The
//! bridge holds the WhatsApp session; nothing here talks to a third party.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt as _;

const STORE: &str = "whatsapp.json";
const DEFAULT_URL: &str = "http://127.0.0.1:8787";
const REPEAT_WINDOW: Duration = Duration::from_secs(60);
/// The day's solar summary goes out once, from this local hour on.
const SUMMARY_HOUR: u32 = 19;
pub const SUMMARY_TITLE: &str = "Solar today";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BridgeConfig {
    pub url: String,
    pub token: String,
}

impl BridgeConfig {
    fn is_set(&self) -> bool {
        !self.token.trim().is_empty()
    }

    fn send_url(&self) -> String {
        let base = self.url.trim().trim_end_matches('/');
        format!("{}/send", if base.is_empty() { DEFAULT_URL } else { base })
    }
}

pub fn load(app: &AppHandle) -> BridgeConfig {
    app.store(STORE)
        .ok()
        .and_then(|store| store.get("config"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn save(app: &AppHandle, config: &BridgeConfig) -> Result<(), String> {
    let store = app.store(STORE).map_err(|error| error.to_string())?;
    store.set("config", json!(config));
    store.save().map_err(|error| error.to_string())
}

async fn post(config: &BridgeConfig, title: &str, body: &str, clip: Option<&str>) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|error| error.to_string())?;
    let response = client
        .post(config.send_url())
        .bearer_auth(config.token.trim())
        .json(&json!({ "title": title, "body": body, "clip": clip }))
        .send()
        .await
        .map_err(|error| format!("Can't reach the WhatsApp bridge: {error}"))?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let detail = response.text().await.unwrap_or_default();
    Err(format!("WhatsApp bridge refused the message ({status}): {detail}"))
}

static RECENT: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());

/// The same message twice within a minute (a computer and a phone both
/// noticing the same grid change) is sent once.
fn is_repeat(text: &str, now: Instant) -> bool {
    let mut recent = RECENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    recent.retain(|(_, at)| now.duration_since(*at) < REPEAT_WINDOW);
    if recent.iter().any(|(seen, _)| seen == text) {
        return true;
    }
    recent.push((text.to_string(), now));
    false
}

/// The group only hears about the grid, the battery level and solar output;
/// warnings, faults and everything else stay in the app. Inverter names may
/// prefix a title ("Main: Grid off").
const GROUP_TITLES: &[&str] = &[
    "Grid off",
    "Grid back",
    "Battery full",
    "Battery at 90%",
    "Half battery",
    "Battery low",
    "Low battery",
    "Solar started",
    "Solar stopped",
    "Low solar",
    SUMMARY_TITLE,
];

fn is_for_group(title: &str) -> bool {
    let name = title.rsplit(": ").next().unwrap_or(title);
    GROUP_TITLES.contains(&name)
}

/// The picture that opens each group message, so it reads at a glance, and the
/// voice clip (a file in the bridge's `data/audio`) that goes with it, if any.
fn look(title: &str) -> Option<(&'static str, Option<&'static str>)> {
    Some(match title.rsplit(": ").next().unwrap_or(title) {
        "Grid off" => ("🔌❌", Some("grid_off")),
        "Grid back" => ("🔌✅", Some("grid_on")),
        "Battery full" => ("🔋🟢", None),
        "Battery at 90%" => ("🔋", None),
        "Half battery" => ("🔋🟡", None),
        "Battery low" | "Low battery" => ("🪫🔴", None),
        "Solar started" => ("☀️⬆️", None),
        "Solar stopped" => ("🌙", None),
        "Low solar" => ("☁️", None),
        SUMMARY_TITLE => ("☀️📊", None),
        _ => return None,
    })
}

/// Fire-and-forget; does nothing until the bridge's token is saved.
pub fn forward(app: &AppHandle, title: &str, body: &str) {
    if !is_for_group(title) {
        return;
    }
    let config = load(app);
    if !config.is_set() || is_repeat(&format!("{title}|{body}"), Instant::now()) {
        return;
    }
    let (icon, clip) = look(title).unwrap_or(("", None));
    let (title, body) = (format!("{icon} {title}").trim().to_string(), body.to_string());
    tauri::async_runtime::spawn(async move {
        if let Err(error) = post(&config, &title, &body, clip).await {
            tracing::warn!("{error}");
        }
    });
}

fn summary_due_on(configured: bool, now: NaiveDateTime, last_sent: Option<NaiveDate>) -> bool {
    configured && now.hour() >= SUMMARY_HOUR && last_sent != Some(now.date())
}

fn last_summary(app: &AppHandle) -> Option<NaiveDate> {
    let value = app.store(STORE).ok()?.get("summary_on")?;
    serde_json::from_value(value).ok()
}

pub fn summary_due(app: &AppHandle, now: NaiveDateTime) -> bool {
    summary_due_on(load(app).is_set(), now, last_summary(app))
}

/// Sends the day's summary and remembers the day only if the bridge took it,
/// so a bridge that was down is tried again at the next check.
pub async fn send_summary(app: &AppHandle, day: NaiveDate, body: &str) {
    let config = load(app);
    let title = format!("{} {SUMMARY_TITLE}", look(SUMMARY_TITLE).map_or("", |(icon, _)| icon));
    if let Err(error) = post(&config, title.trim(), body, None).await {
        tracing::warn!("{error}");
        return;
    }
    let remembered = app.store(STORE).map_err(|error| error.to_string()).and_then(|store| {
        store.set("summary_on", json!(day));
        store.save().map_err(|error| error.to_string())
    });
    if let Err(error) = remembered {
        tracing::warn!("couldn't remember the solar summary was sent: {error}");
    }
}

/// `peak` is the strongest reading of the day and when it happened.
pub fn summary_body(energy_kwh: Option<f64>, peak: Option<(f64, NaiveTime)>, soc: Option<f64>) -> Option<String> {
    if energy_kwh.is_none() && peak.is_none() {
        return None;
    }
    let mut lines = Vec::new();
    if let Some(kwh) = energy_kwh {
        lines.push(format!("Produced {kwh:.1} kWh."));
    }
    if let Some((watts, at)) = peak.filter(|(watts, _)| *watts > 0.0) {
        lines.push(format!("Peak {:.1} kW at {}.", watts / 1000.0, at.format("%-I:%M %p")));
    }
    if let Some(soc) = soc {
        lines.push(format!("Battery at {soc:.0}%."));
    }
    Some(lines.join(" "))
}

#[tauri::command]
pub fn get_whatsapp_config(app: AppHandle) -> BridgeConfig {
    load(&app)
}

#[tauri::command]
pub fn save_whatsapp_config(app: AppHandle, config: BridgeConfig) -> Result<(), String> {
    save(&app, &config)
}

#[tauri::command]
pub async fn send_test_whatsapp(app: AppHandle) -> Result<(), String> {
    let config = load(&app);
    if !config.is_set() {
        return Err("Paste the bridge's access token first".into());
    }
    post(&config, "Solar Hub", "Test message: WhatsApp alerts are working.", None).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bridge_defaults_to_this_device() {
        assert_eq!(BridgeConfig::default().send_url(), "http://127.0.0.1:8787/send");
        let config = BridgeConfig { url: " http://192.168.1.5:9000/ ".into(), token: "t".into() };
        assert_eq!(config.send_url(), "http://192.168.1.5:9000/send");
    }

    #[test]
    fn only_grid_battery_level_and_solar_reach_the_group() {
        for title in ["Grid off", "Main: Grid back", "Battery full", "Half battery", "Solar started", "Low solar"] {
            assert!(is_for_group(title), "{title}");
        }
        for title in ["Inverter warning", "Inverter fault", "Inverter offline", "Battery temperature", "BMS protection", "Automation", "High discharge"] {
            assert!(!is_for_group(title), "{title}");
        }
    }

    #[test]
    fn the_summary_goes_out_once_in_the_evening() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        let at = |hour| day.and_hms_opt(hour, 5, 0).unwrap();
        assert!(!summary_due_on(true, at(18), None));
        assert!(summary_due_on(true, at(19), None));
        assert!(summary_due_on(true, at(22), day.pred_opt()));
        assert!(!summary_due_on(true, at(22), Some(day)));
        assert!(!summary_due_on(false, at(22), None));
    }

    #[test]
    fn summary_text_uses_what_is_known() {
        let peak = NaiveTime::from_hms_opt(12, 40, 0).unwrap();
        assert_eq!(
            summary_body(Some(14.26), Some((3480.0, peak)), Some(82.0)).as_deref(),
            Some("Produced 14.3 kWh. Peak 3.5 kW at 12:40 PM. Battery at 82%.")
        );
        assert_eq!(summary_body(Some(0.0), None, None).as_deref(), Some("Produced 0.0 kWh."));
        assert_eq!(summary_body(None, None, Some(50.0)), None);
    }

    #[test]
    fn every_group_title_has_a_look_and_only_the_grid_has_a_clip() {
        for title in GROUP_TITLES {
            assert!(look(title).is_some(), "{title}");
        }
        assert_eq!(look("Main: Grid off"), Some(("🔌❌", Some("grid_off"))));
        assert_eq!(look("Grid back").and_then(|(_, clip)| clip), Some("grid_on"));
        assert_eq!(look("Battery full").and_then(|(_, clip)| clip), None);
    }

    #[test]
    fn off_until_there_is_a_token() {
        assert!(!BridgeConfig { url: "http://x".into(), token: " ".into() }.is_set());
    }

    #[test]
    fn same_text_within_the_window_is_a_repeat() {
        let now = Instant::now();
        assert!(!is_repeat("unit-test-a", now));
        assert!(is_repeat("unit-test-a", now));
    }
}
