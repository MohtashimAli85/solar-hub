use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt as _;

use crate::automation::config::AutomationConfig;
use crate::energy::EnergyConfig;
use crate::remote::RemoteConfig;

const SETTINGS_STORE: &str = "settings.json";
const AUTOMATION_STORE: &str = "automation.json";
const WATCHPOWER_STORE: &str = "watchpower.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AppSettings {
    pub user_id: String,
    pub station_id: String,
    pub device_id: String,
    pub time_zone: String,
    pub saved_ble_device_id: String,
    pub saved_ble_device_name: String,
    #[serde(default)]
    pub latitude: Option<f64>,
    #[serde(default)]
    pub longitude: Option<f64>,
    #[serde(skip)]
    pub has_gemini_api_key: bool,
    #[serde(skip)]
    pub has_groq_api_key: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedBleDevice {
    pub id: String,
    pub name: String,
}

impl SavedBleDevice {
    pub fn is_set(&self) -> bool {
        !self.id.is_empty() || !self.name.is_empty()
    }
}

pub fn load_app_settings(app: &AppHandle) -> AppSettings {
    app.store(SETTINGS_STORE)
        .ok()
        .and_then(|store| store.get("settings"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn save_app_settings(app: &AppHandle, settings: &AppSettings) -> Result<(), String> {
    let store = app
        .store(SETTINGS_STORE)
        .map_err(|error| error.to_string())?;
    store.set("settings", json!(settings));
    store.save().map_err(|error| error.to_string())
}

pub fn load_watchpower_user(app: &AppHandle) -> String {
    app.store(WATCHPOWER_STORE)
        .ok()
        .and_then(|store| store.get("user"))
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

pub fn save_watchpower_user(app: &AppHandle, user: &str) -> Result<(), String> {
    let store = app
        .store(WATCHPOWER_STORE)
        .map_err(|error| error.to_string())?;
    store.set("user", json!(user));
    store.save().map_err(|error| error.to_string())
}

pub fn load_saved_ble_device(app: &AppHandle) -> Option<SavedBleDevice> {
    app.store(SETTINGS_STORE)
        .ok()
        .and_then(|store| store.get("saved_ble_device"))
        .and_then(|value| serde_json::from_value(value).ok())
}

pub fn save_saved_ble_device(app: &AppHandle, device: &SavedBleDevice) -> Result<(), String> {
    let store = app
        .store(SETTINGS_STORE)
        .map_err(|error| error.to_string())?;
    store.set("saved_ble_device", json!(device));
    store.save().map_err(|error| error.to_string())
}

pub fn load_automation_config(app: &AppHandle) -> AutomationConfig {
    app.store(AUTOMATION_STORE)
        .ok()
        .and_then(|store| store.get("config"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn save_automation_config(app: &AppHandle, config: &AutomationConfig) -> Result<(), String> {
    let store = app
        .store(AUTOMATION_STORE)
        .map_err(|error| error.to_string())?;
    store.set("config", json!(config));
    store.save().map_err(|error| error.to_string())
}

pub fn load_water_done_on(app: &AppHandle) -> Option<chrono::NaiveDate> {
    load_done_on(app, "water_done_on")
}

pub fn save_water_done_on(app: &AppHandle, date: chrono::NaiveDate) -> Result<(), String> {
    save_done_on(app, "water_done_on", date)
}

pub fn load_geyser_done_on(app: &AppHandle) -> Option<chrono::NaiveDate> {
    load_done_on(app, "geyser_done_on")
}

pub fn save_geyser_done_on(app: &AppHandle, date: chrono::NaiveDate) -> Result<(), String> {
    save_done_on(app, "geyser_done_on", date)
}

pub fn load_ev_skip_on(app: &AppHandle) -> Option<chrono::NaiveDate> {
    load_done_on(app, "ev_skip_on")
}

pub fn save_ev_skip_on(app: &AppHandle, date: chrono::NaiveDate) -> Result<(), String> {
    save_done_on(app, "ev_skip_on", date)
}

pub fn load_hotplate_on(app: &AppHandle) -> Option<chrono::NaiveDate> {
    load_done_on(app, "hotplate_on")
}

pub fn save_hotplate_on(app: &AppHandle, date: chrono::NaiveDate) -> Result<(), String> {
    save_done_on(app, "hotplate_on", date)
}

pub fn load_hotplate_skip_on(app: &AppHandle) -> Option<chrono::NaiveDate> {
    load_done_on(app, "hotplate_skip_on")
}

pub fn save_hotplate_skip_on(app: &AppHandle, date: chrono::NaiveDate) -> Result<(), String> {
    save_done_on(app, "hotplate_skip_on", date)
}

pub fn load_saved_days(app: &AppHandle) -> crate::automation::SavedDays {
    crate::automation::SavedDays {
        water_done_on: load_water_done_on(app),
        geyser_done_on: load_geyser_done_on(app),
        ev_skip_on: load_ev_skip_on(app),
        hotplate_on: load_hotplate_on(app),
        hotplate_skip_on: load_hotplate_skip_on(app),
        ev_checked_on: load_done_on(app, "ev_checked_on"),
    }
}

/// Sets or clears one of the saved days ("water_done_on", "hotplate_on", …).
pub fn save_day(app: &AppHandle, key: &str, date: Option<chrono::NaiveDate>) -> Result<(), String> {
    let store = app
        .store(AUTOMATION_STORE)
        .map_err(|error| error.to_string())?;
    match date {
        Some(date) => store.set(key, json!(date)),
        None => {
            store.delete(key);
        }
    }
    store.save().map_err(|error| error.to_string())
}

const SAVED_LOADS_KEY: &str = "loads_saved";
const APPLIANCES_KEY: &str = "appliances";

pub fn load_appliances(app: &AppHandle) -> Vec<crate::automation::loads::Appliance> {
    app.store(AUTOMATION_STORE)
        .ok()
        .and_then(|store| store.get(APPLIANCES_KEY))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn save_appliances(app: &AppHandle, appliances: &[crate::automation::loads::Appliance]) -> Result<(), String> {
    let store = app
        .store(AUTOMATION_STORE)
        .map_err(|error| error.to_string())?;
    store.set(APPLIANCES_KEY, json!(appliances));
    store.save().map_err(|error| error.to_string())
}

pub fn load_saved_loads(app: &AppHandle) -> Option<crate::automation::loads::SavedLoads> {
    app.store(AUTOMATION_STORE)
        .ok()
        .and_then(|store| store.get(SAVED_LOADS_KEY))
        .and_then(|value| serde_json::from_value(value).ok())
}

pub fn save_saved_loads(app: &AppHandle, saved: &crate::automation::loads::SavedLoads) -> Result<(), String> {
    let store = app
        .store(AUTOMATION_STORE)
        .map_err(|error| error.to_string())?;
    store.set(SAVED_LOADS_KEY, json!(saved));
    store.save().map_err(|error| error.to_string())
}

fn load_done_on(app: &AppHandle, key: &str) -> Option<chrono::NaiveDate> {
    app.store(AUTOMATION_STORE)
        .ok()
        .and_then(|store| store.get(key))
        .and_then(|value| serde_json::from_value(value).ok())
}

fn save_done_on(app: &AppHandle, key: &str, date: chrono::NaiveDate) -> Result<(), String> {
    let store = app
        .store(AUTOMATION_STORE)
        .map_err(|error| error.to_string())?;
    store.set(key, json!(date));
    store.save().map_err(|error| error.to_string())
}

pub fn load_energy_config(app: &AppHandle) -> EnergyConfig {
    app.store(SETTINGS_STORE)
        .ok()
        .and_then(|store| store.get("energy"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn save_energy_config(app: &AppHandle, config: &EnergyConfig) -> Result<(), String> {
    let store = app
        .store(SETTINGS_STORE)
        .map_err(|error| error.to_string())?;
    store.set("energy", json!(config));
    store.save().map_err(|error| error.to_string())
}

pub fn load_remote_config(app: &AppHandle) -> Option<RemoteConfig> {
    app.store(SETTINGS_STORE)
        .ok()
        .and_then(|store| store.get("remote"))
        .and_then(|value| serde_json::from_value(value).ok())
}

pub fn save_remote_config(app: &AppHandle, config: &RemoteConfig) -> Result<(), String> {
    let store = app
        .store(SETTINGS_STORE)
        .map_err(|error| error.to_string())?;
    store.set("remote", json!(config));
    store.save().map_err(|error| error.to_string())
}

const KEYCHAIN_SERVICE: &str = "com.mohtashimali.solarhub";

#[cfg(not(target_os = "android"))]
static APP_KEYCHAIN_SERVICE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Secrets are kept under the app's identifier, so the dev build never reads
/// or overwrites the production app's logins.
#[cfg(not(target_os = "android"))]
pub fn init_keychain_service(identifier: &str) {
    let _ = APP_KEYCHAIN_SERVICE.set(identifier.to_string());
}

#[cfg(not(target_os = "android"))]
fn keychain_service() -> &'static str {
    APP_KEYCHAIN_SERVICE.get().map_or(KEYCHAIN_SERVICE, String::as_str)
}
const SOLAR_PASSWORD_ACCOUNT: &str = "solar-password";
const WATCHPOWER_PASSWORD_ACCOUNT: &str = "watchpower-password";
const GEMINI_API_KEY_ACCOUNT: &str = "gemini-api-key";
const GROQ_API_KEY_ACCOUNT: &str = "groq-api-key";
const EXTRA_GROQ_KEYS_ACCOUNT: &str = "groq-api-keys-extra";

#[cfg(not(target_os = "android"))]
fn keychain_get(account: &str) -> Result<Option<String>, String> {
    let entry = keyring::Entry::new(keychain_service(), account).map_err(|error| error.to_string())?;
    match entry.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(other) => Err(other.to_string()),
    }
}

#[cfg(not(target_os = "android"))]
fn keychain_set(account: &str, value: &str) -> Result<(), String> {
    let entry = keyring::Entry::new(keychain_service(), account).map_err(|error| error.to_string())?;
    entry.set_password(value).map_err(|error| error.to_string())
}

#[cfg(not(target_os = "android"))]
fn keychain_clear(account: &str) -> Result<(), String> {
    let entry = keyring::Entry::new(keychain_service(), account).map_err(|error| error.to_string())?;
    match entry.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(other) => Err(other.to_string()),
    }
}

#[cfg(target_os = "android")]
static SECRETS_FILE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

#[cfg(target_os = "android")]
pub fn init_secrets_file(path: std::path::PathBuf) {
    let _ = SECRETS_FILE.set(path);
}

#[cfg(target_os = "android")]
fn read_secrets() -> serde_json::Map<String, serde_json::Value> {
    SECRETS_FILE
        .get()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

#[cfg(target_os = "android")]
fn write_secrets(secrets: &serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    let path = SECRETS_FILE.get().ok_or("Secret storage is not ready yet")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let bytes = serde_json::to_vec(secrets).map_err(|error| error.to_string())?;
    std::fs::write(path, bytes).map_err(|error| error.to_string())
}

#[cfg(target_os = "android")]
fn keychain_get(account: &str) -> Result<Option<String>, String> {
    Ok(read_secrets().get(account).and_then(|value| value.as_str()).map(str::to_string))
}

#[cfg(target_os = "android")]
fn keychain_set(account: &str, value: &str) -> Result<(), String> {
    let mut secrets = read_secrets();
    secrets.insert(account.to_string(), json!(value));
    write_secrets(&secrets)
}

#[cfg(target_os = "android")]
fn keychain_clear(account: &str) -> Result<(), String> {
    let mut secrets = read_secrets();
    if secrets.remove(account).is_some() {
        write_secrets(&secrets)?;
    }
    Ok(())
}

/// Stores a secret, or removes it when `value` is empty.
fn keychain_save(account: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        keychain_clear(account)
    } else {
        keychain_set(account, value)
    }
}

pub fn get_solar_password() -> Result<Option<String>, String> {
    keychain_get(SOLAR_PASSWORD_ACCOUNT)
}

pub fn save_solar_password(password: &str) -> Result<(), String> {
    keychain_save(SOLAR_PASSWORD_ACCOUNT, password)
}

pub fn get_watchpower_password() -> Result<Option<String>, String> {
    keychain_get(WATCHPOWER_PASSWORD_ACCOUNT)
}

pub fn save_watchpower_password(password: &str) -> Result<(), String> {
    keychain_save(WATCHPOWER_PASSWORD_ACCOUNT, password)
}

pub fn get_gemini_api_key() -> Result<Option<String>, String> {
    keychain_get(GEMINI_API_KEY_ACCOUNT)
}

pub fn save_gemini_api_key(key: &str) -> Result<(), String> {
    keychain_save(GEMINI_API_KEY_ACCOUNT, key)
}

pub fn get_groq_api_key() -> Result<Option<String>, String> {
    keychain_get(GROQ_API_KEY_ACCOUNT)
}

pub fn save_groq_api_key(key: &str) -> Result<(), String> {
    keychain_save(GROQ_API_KEY_ACCOUNT, key)
}

/// More Groq keys, tried in turn when the first one is busy or out of quota.
pub fn get_extra_groq_keys() -> Result<Vec<String>, String> {
    Ok(keychain_get(EXTRA_GROQ_KEYS_ACCOUNT)?
        .map(|joined| joined.lines().map(str::trim).filter(|key| !key.is_empty()).map(str::to_string).collect())
        .unwrap_or_default())
}

pub fn save_extra_groq_keys(keys: &[String]) -> Result<(), String> {
    keychain_save(EXTRA_GROQ_KEYS_ACCOUNT, &keys.join("\n"))
}
