//! Forwards alerts to a WhatsApp group through `whatsapp-bridge`, a small
//! program the owner runs on their own phone (in Termux) or computer. The
//! bridge holds the WhatsApp session; nothing here talks to a third party.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt as _;

const STORE: &str = "whatsapp.json";
const DEFAULT_URL: &str = "http://127.0.0.1:8787";
const REPEAT_WINDOW: Duration = Duration::from_secs(60);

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

async fn post(config: &BridgeConfig, title: &str, body: &str) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|error| error.to_string())?;
    let response = client
        .post(config.send_url())
        .bearer_auth(config.token.trim())
        .json(&json!({ "title": title, "body": body }))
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
];

fn is_for_group(title: &str) -> bool {
    let name = title.rsplit(": ").next().unwrap_or(title);
    GROUP_TITLES.contains(&name)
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
    let (title, body) = (title.to_string(), body.to_string());
    tauri::async_runtime::spawn(async move {
        if let Err(error) = post(&config, &title, &body).await {
            tracing::warn!("{error}");
        }
    });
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
    post(&config, "Solar Hub", "Test message: WhatsApp alerts are working.").await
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
