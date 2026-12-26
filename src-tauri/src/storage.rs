use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use serde_json::json;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt as _;

use crate::automation::config::AutomationConfig;
use crate::household::Household;
use crate::inverter::local::LocalSettings;
use crate::inverter::watchpower_history::SolarRecord;
use crate::inverter::watchpower_loads::LoadsBook;
use crate::energy::EnergyConfig;
use crate::remote::RemoteConfig;

const SETTINGS_STORE: &str = "settings.json";
const AUTOMATION_STORE: &str = "automation.json";
const WATCHPOWER_STORE: &str = "watchpower.json";
const WATCHPOWER_SOLAR_STORE: &str = "watchpower-solar.json";
const WATCHPOWER_LOADS_STORE: &str = "watchpower-loads.json";
const HOUSEHOLD_STORE: &str = "household.json";
const TOPUPS_STORE: &str = "geyser-topups.json";
const BOOST_STORE: &str = "geyser-boost.json";
pub const PRODUCTION_IDENTIFIER: &str = "com.mohtashimali.solarhub";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AppSettings {
    pub user_id: String,
    pub station_id: String,
    pub device_id: String,
    #[serde(default)]
    pub device_name: String,
    pub time_zone: String,
    pub saved_ble_device_id: String,
    pub saved_ble_device_name: String,
    #[serde(default)]
    pub latitude: Option<f64>,
    #[serde(default)]
    pub longitude: Option<f64>,
    #[serde(default)]
    pub node_path: String,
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

pub fn load_local_settings(app: &AppHandle) -> LocalSettings {
    app.store(WATCHPOWER_STORE)
        .ok()
        .and_then(|store| store.get("local"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn save_local_settings(app: &AppHandle, settings: &LocalSettings) -> Result<(), String> {
    let store = app
        .store(WATCHPOWER_STORE)
        .map_err(|error| error.to_string())?;
    store.set("local", json!(settings));
    store.save().map_err(|error| error.to_string())
}

pub fn load_watchpower_panels(app: &AppHandle) -> HashMap<String, f64> {
    app.store(WATCHPOWER_STORE)
        .ok()
        .and_then(|store| store.get("panels"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn save_watchpower_panel(app: &AppHandle, sn: &str, watts: Option<f64>) -> Result<(), String> {
    let store = app
        .store(WATCHPOWER_STORE)
        .map_err(|error| error.to_string())?;
    let mut panels = load_watchpower_panels(app);
    match watts.filter(|watts| *watts > 0.0) {
        Some(watts) => panels.insert(sn.to_string(), watts),
        None => panels.remove(sn),
    };
    store.set("panels", json!(panels));
    store.save().map_err(|error| error.to_string())
}

pub fn load_watchpower_energy_configs(app: &AppHandle) -> HashMap<String, EnergyConfig> {
    app.store(WATCHPOWER_STORE)
        .ok()
        .and_then(|store| store.get("energy"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn save_watchpower_energy_config(app: &AppHandle, sn: &str, config: &EnergyConfig) -> Result<(), String> {
    let store = app
        .store(WATCHPOWER_STORE)
        .map_err(|error| error.to_string())?;
    let mut configs = load_watchpower_energy_configs(app);
    configs.insert(sn.to_string(), config.clone());
    store.set("energy", json!(configs));
    store.save().map_err(|error| error.to_string())
}

const WATCHPOWER_ACCOUNT_KEYS: [&str; 4] = ["user", "panels", "hidden", "energy"];

pub fn load_hidden_watchpower(app: &AppHandle) -> Vec<String> {
    app.store(WATCHPOWER_STORE)
        .ok()
        .and_then(|store| store.get("hidden"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn set_watchpower_hidden(app: &AppHandle, sn: &str, hidden: bool) -> Result<(), String> {
    let store = app
        .store(WATCHPOWER_STORE)
        .map_err(|error| error.to_string())?;
    let list = with_hidden(load_hidden_watchpower(app), sn, hidden);
    store.set("hidden", json!(list));
    store.save().map_err(|error| error.to_string())
}

pub fn with_hidden(mut list: Vec<String>, sn: &str, hidden: bool) -> Vec<String> {
    list.retain(|existing| existing != sn);
    if hidden {
        list.push(sn.to_string());
    }
    list
}

pub fn clear_watchpower_account(app: &AppHandle) -> Result<(), String> {
    let store = app
        .store(WATCHPOWER_STORE)
        .map_err(|error| error.to_string())?;
    for key in WATCHPOWER_ACCOUNT_KEYS {
        store.delete(key);
    }
    store.save().map_err(|error| error.to_string())?;
    save_watchpower_password("")
}

pub fn without_solar_account(settings: AppSettings) -> AppSettings {
    AppSettings {
        user_id: String::new(),
        station_id: String::new(),
        device_id: String::new(),
        device_name: String::new(),
        ..settings
    }
}

pub fn clear_solar_account(app: &AppHandle) -> Result<AppSettings, String> {
    let settings = without_solar_account(load_app_settings(app));
    save_app_settings(app, &settings)?;
    save_solar_password("")?;
    Ok(settings)
}

pub fn forget_saved_ble_device(app: &AppHandle) -> Result<(), String> {
    let store = app
        .store(SETTINGS_STORE)
        .map_err(|error| error.to_string())?;
    store.delete("saved_ble_device");
    store.save().map_err(|error| error.to_string())
}

pub fn load_watchpower_appliances(app: &AppHandle) -> Household {
    app.store(WATCHPOWER_STORE)
        .ok()
        .and_then(|store| store.get("appliances"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn save_watchpower_appliances(app: &AppHandle, household: &Household) -> Result<(), String> {
    let store = app
        .store(WATCHPOWER_STORE)
        .map_err(|error| error.to_string())?;
    store.set("appliances", json!(household));
    store.save().map_err(|error| error.to_string())
}

pub fn load_watchpower_loads(app: &AppHandle) -> LoadsBook {
    app.store(WATCHPOWER_LOADS_STORE)
        .ok()
        .and_then(|store| store.get("book"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn save_watchpower_loads(app: &AppHandle, book: &LoadsBook) -> Result<(), String> {
    let store = app
        .store(WATCHPOWER_LOADS_STORE)
        .map_err(|error| error.to_string())?;
    store.set("book", json!(book));
    store.save().map_err(|error| error.to_string())
}

pub fn load_watchpower_solar(app: &AppHandle) -> SolarRecord {
    app.store(WATCHPOWER_SOLAR_STORE)
        .ok()
        .and_then(|store| store.get("points"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn save_watchpower_solar(app: &AppHandle, record: &SolarRecord) -> Result<(), String> {
    let store = app
        .store(WATCHPOWER_SOLAR_STORE)
        .map_err(|error| error.to_string())?;
    store.set("points", json!(record));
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
    AutomationConfig::from_saved(app.store(AUTOMATION_STORE).ok().and_then(|store| store.get("config")))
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

pub fn load_geyser_skip_on(app: &AppHandle) -> Option<chrono::NaiveDate> {
    load_done_on(app, "geyser_skip_on")
}

pub fn save_geyser_skip_on(app: &AppHandle, date: chrono::NaiveDate) -> Result<(), String> {
    save_done_on(app, "geyser_skip_on", date)
}

pub fn load_geyser_asks(app: &AppHandle) -> Option<crate::automation::loads::GeyserAsks> {
    app.store(AUTOMATION_STORE)
        .ok()
        .and_then(|store| store.get("geyser_asks"))
        .and_then(|value| serde_json::from_value(value).ok())
}

pub fn save_geyser_asks(app: &AppHandle, asks: &crate::automation::loads::GeyserAsks) -> Result<(), String> {
    let store = app
        .store(AUTOMATION_STORE)
        .map_err(|error| error.to_string())?;
    store.set("geyser_asks", json!(asks));
    store.save().map_err(|error| error.to_string())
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

pub fn load_geyser_topups(app: &AppHandle) -> crate::automation::loads::GeyserTopups {
    let saved = app
        .store(TOPUPS_STORE)
        .ok()
        .and_then(|store| store.get("topups"))
        .and_then(|value| serde_json::from_value(value).ok());
    if let Some(saved) = saved {
        return saved;
    }
    let existing = app.store(AUTOMATION_STORE).ok().is_some_and(|store| store.get("config").is_some());
    let first = crate::automation::loads::GeyserTopups::first_run(existing);
    if let Err(error) = save_geyser_topups(app, &first) {
        tracing::warn!("could not save the first top-up settings: {error}");
    }
    first
}

pub fn save_geyser_topups(app: &AppHandle, topups: &crate::automation::loads::GeyserTopups) -> Result<(), String> {
    let store = app.store(TOPUPS_STORE).map_err(|error| error.to_string())?;
    store.set("topups", json!(topups));
    store.save().map_err(|error| error.to_string())
}

pub fn load_geyser_boost(app: &AppHandle) -> crate::automation::loads::GeyserBoost {
    let saved = app
        .store(BOOST_STORE)
        .ok()
        .and_then(|store| store.get("boost"))
        .and_then(|value| serde_json::from_value(value).ok());
    if let Some(saved) = saved {
        return saved;
    }
    let existing = app.store(AUTOMATION_STORE).ok().is_some_and(|store| store.get("config").is_some());
    let first = crate::automation::loads::GeyserBoost::first_run(existing);
    if let Err(error) = save_geyser_boost(app, &first) {
        tracing::warn!("could not save the first cold boost settings: {error}");
    }
    first
}

pub fn save_geyser_boost(app: &AppHandle, boost: &crate::automation::loads::GeyserBoost) -> Result<(), String> {
    let store = app.store(BOOST_STORE).map_err(|error| error.to_string())?;
    store.set("boost", json!(boost));
    store.save().map_err(|error| error.to_string())
}

pub fn load_saved_days(app: &AppHandle) -> crate::automation::SavedDays {
    crate::automation::SavedDays {
        boost: load_geyser_boost(app),
        topups: load_geyser_topups(app),
        water_done_on: load_water_done_on(app),
        geyser_done_on: load_geyser_done_on(app),
        geyser_skip_on: load_geyser_skip_on(app),
        geyser_asks: load_geyser_asks(app),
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
    load_household(app).appliances()
}

pub fn save_appliances(app: &AppHandle, appliances: &[crate::automation::loads::Appliance]) -> Result<(), String> {
    update_household(app, |household| {
        household.set_appliances(appliances);
        Ok(())
    })
    .map(|_| ())
}

static HOUSEHOLD_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The device list, made from the saved automation settings the first time.
pub fn load_household(app: &AppHandle) -> Household {
    let _guard = HOUSEHOLD_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    load_household_unlocked(app)
}

pub fn update_household<T>(
    app: &AppHandle,
    change: impl FnOnce(&mut Household) -> Result<T, String>,
) -> Result<(Household, T), String> {
    let _guard = HOUSEHOLD_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut household = load_household_unlocked(app);
    let result = change(&mut household)?;
    write_household(app, &household)?;
    Ok((household, result))
}

fn load_household_unlocked(app: &AppHandle) -> Household {
    let saved = app.store(HOUSEHOLD_STORE).ok().and_then(|store| store.get("household"));
    let automation = app.store(AUTOMATION_STORE).ok();
    let saved_config = automation.as_ref().and_then(|store| store.get("config"));
    let saved_appliances = automation.and_then(|store| store.get(APPLIANCES_KEY));
    let saved_ble = app.store(SETTINGS_STORE).ok().and_then(|store| store.get("saved_ble_device"));
    let (household, first_time) = Household::from_saved(saved, saved_config, saved_appliances, saved_ble);
    if first_time {
        if let Err(error) = write_household(app, &household) {
            tracing::warn!("could not save the first device list: {error}");
        }
    }
    household
}

fn write_household(app: &AppHandle, household: &Household) -> Result<(), String> {
    let store = app
        .store(HOUSEHOLD_STORE)
        .map_err(|error| error.to_string())?;
    store.set("household", json!(household));
    store.save().map_err(|error| error.to_string())
}

pub fn replace_household(app: &AppHandle, household: &Household) -> Result<(), String> {
    let _guard = HOUSEHOLD_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    write_household(app, household)
}

/// The automation settings with every household fact taken from the devices.
pub fn load_effective_automation_config(app: &AppHandle) -> AutomationConfig {
    load_household(app).apply(load_automation_config(app))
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

const AUTO_OFF_HANDLED_KEY: &str = "auto_off_handled";

pub fn load_auto_off_handled(app: &AppHandle) -> Option<crate::geyser::lease::Fired> {
    app.store(AUTOMATION_STORE)
        .ok()
        .and_then(|store| store.get(AUTO_OFF_HANDLED_KEY))
        .and_then(|value| serde_json::from_value(value).ok())
}

pub fn save_auto_off_handled(app: &AppHandle, fired: &crate::geyser::lease::Fired) -> Result<(), String> {
    let store = app.store(AUTOMATION_STORE).map_err(|error| error.to_string())?;
    store.set(AUTO_OFF_HANDLED_KEY, json!(fired));
    store.save().map_err(|error| error.to_string())
}

const SAVED_DAY_KEY: &str = "day_state";
const SAVED_MODES_KEY: &str = "modes_saved";
const GRID_CHARGE_KEY: &str = "grid_charge";

pub fn load_saved_day(app: &AppHandle) -> Option<crate::automation::loads::SavedDay> {
    app.store(AUTOMATION_STORE)
        .ok()
        .and_then(|store| store.get(SAVED_DAY_KEY))
        .and_then(|value| serde_json::from_value(value).ok())
}

pub fn save_saved_day(app: &AppHandle, saved: &crate::automation::loads::SavedDay) -> Result<(), String> {
    let store = app
        .store(AUTOMATION_STORE)
        .map_err(|error| error.to_string())?;
    store.set(SAVED_DAY_KEY, json!(saved));
    store.save().map_err(|error| error.to_string())
}

pub fn load_saved_modes(app: &AppHandle) -> Option<crate::automation::runner::SavedModes> {
    app.store(AUTOMATION_STORE)
        .ok()
        .and_then(|store| store.get(SAVED_MODES_KEY))
        .and_then(|value| serde_json::from_value(value).ok())
}

pub fn save_saved_modes(app: &AppHandle, saved: &crate::automation::runner::SavedModes) -> Result<(), String> {
    let store = app
        .store(AUTOMATION_STORE)
        .map_err(|error| error.to_string())?;
    store.set(SAVED_MODES_KEY, json!(saved));
    store.save().map_err(|error| error.to_string())
}

pub fn load_grid_charge(app: &AppHandle) -> Option<crate::automation::runner::SavedGridCharge> {
    app.store(AUTOMATION_STORE)
        .ok()
        .and_then(|store| store.get(GRID_CHARGE_KEY))
        .and_then(|value| serde_json::from_value(value).ok())
}

pub fn save_grid_charge(app: &AppHandle, saved: &crate::automation::runner::SavedGridCharge) -> Result<(), String> {
    let store = app
        .store(AUTOMATION_STORE)
        .map_err(|error| error.to_string())?;
    store.set(GRID_CHARGE_KEY, json!(saved));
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

pub fn load_tuya_config(app: &AppHandle) -> crate::tuya::TuyaConfig {
    app.store(SETTINGS_STORE)
        .ok()
        .and_then(|store| store.get("tuya"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn save_tuya_config(app: &AppHandle, config: &crate::tuya::TuyaConfig) -> Result<(), String> {
    let store = app
        .store(SETTINGS_STORE)
        .map_err(|error| error.to_string())?;
    store.set("tuya", json!(config));
    store.save().map_err(|error| error.to_string())
}

const PHONE_STORE: &str = "phone.json";

pub fn load_phone_mirroring(app: &AppHandle) -> Option<bool> {
    app.store(PHONE_STORE)
        .ok()
        .and_then(|store| store.get("mirroring"))
        .and_then(|value| value.as_bool())
}

const KEYCHAIN_SERVICE: &str = PRODUCTION_IDENTIFIER;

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
const TUYA_SECRET_ACCOUNT: &str = "tuya-access-secret";

#[cfg(feature = "e2e")]
use crate::e2e::{keychain_clear, keychain_get, keychain_set};

#[cfg(all(not(target_os = "android"), not(feature = "e2e")))]
fn keychain_get(account: &str) -> Result<Option<String>, String> {
    let entry = keyring::Entry::new(keychain_service(), account).map_err(|error| error.to_string())?;
    match entry.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(other) => Err(other.to_string()),
    }
}

#[cfg(all(not(target_os = "android"), not(feature = "e2e")))]
fn keychain_set(account: &str, value: &str) -> Result<(), String> {
    let entry = keyring::Entry::new(keychain_service(), account).map_err(|error| error.to_string())?;
    entry.set_password(value).map_err(|error| error.to_string())
}

#[cfg(all(not(target_os = "android"), not(feature = "e2e")))]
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

#[cfg(any(target_os = "android", test))]
fn load_secrets_file(path: &std::path::Path) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(error) => return Err(error.to_string()),
    };
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Default::default());
    }
    serde_json::from_slice(&bytes).map_err(|error| {
        tracing::error!("the secrets file {} can't be read, so it is left as it is: {error}", path.display());
        format!("the secrets file can't be read: {error}")
    })
}

#[cfg(any(target_os = "android", test))]
fn save_secrets_file(path: &std::path::Path, secrets: &serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    use std::io::Write as _;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let bytes = serde_json::to_vec(secrets).map_err(|error| error.to_string())?;
    let temp = path.with_extension("json.tmp");
    let mut file = std::fs::File::create(&temp).map_err(|error| error.to_string())?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| error.to_string())?;
    drop(file);
    std::fs::rename(&temp, path).map_err(|error| {
        tracing::error!("could not replace the secrets file {}: {error}", path.display());
        error.to_string()
    })
}

#[cfg(target_os = "android")]
fn read_secrets() -> Result<serde_json::Map<String, serde_json::Value>, String> {
    match SECRETS_FILE.get() {
        Some(path) => load_secrets_file(path),
        None => Ok(Default::default()),
    }
}

#[cfg(target_os = "android")]
fn write_secrets(secrets: &serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    let path = SECRETS_FILE.get().ok_or("Secret storage is not ready yet")?;
    save_secrets_file(path, secrets)
}

#[cfg(target_os = "android")]
fn keychain_get(account: &str) -> Result<Option<String>, String> {
    Ok(read_secrets()?.get(account).and_then(|value| value.as_str()).map(str::to_string))
}

#[cfg(target_os = "android")]
fn keychain_set(account: &str, value: &str) -> Result<(), String> {
    let mut secrets = read_secrets()?;
    secrets.insert(account.to_string(), json!(value));
    write_secrets(&secrets)
}

#[cfg(target_os = "android")]
fn keychain_clear(account: &str) -> Result<(), String> {
    let mut secrets = read_secrets()?;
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

pub fn get_tuya_secret() -> Result<Option<String>, String> {
    keychain_get(TUYA_SECRET_ACCOUNT)
}

pub fn save_tuya_secret(secret: &str) -> Result<(), String> {
    keychain_save(TUYA_SECRET_ACCOUNT, secret)
}

pub fn get_gemini_api_key() -> Result<Option<String>, String> {
    keychain_get(GEMINI_API_KEY_ACCOUNT)
}

pub fn get_groq_api_key() -> Result<Option<String>, String> {
    keychain_get(GROQ_API_KEY_ACCOUNT)
}

/// More Groq keys, tried in turn when the first one is busy or out of quota.
pub fn get_extra_groq_keys() -> Result<Vec<String>, String> {
    Ok(keychain_get(EXTRA_GROQ_KEYS_ACCOUNT)?
        .map(|joined| joined.lines().map(str::trim).filter(|key| !key.is_empty()).map(str::to_string).collect())
        .unwrap_or_default())
}

fn ai_key_account(id: &str) -> String {
    format!("ai-key-{id}")
}

pub fn get_ai_key(id: &str) -> Result<Option<String>, String> {
    keychain_get(&ai_key_account(id))
}

pub fn save_ai_key(id: &str, key: &str) -> Result<(), String> {
    keychain_save(&ai_key_account(id), key)
}

pub fn clear_ai_key(id: &str) -> Result<(), String> {
    keychain_clear(&ai_key_account(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_list_round_trips_without_duplicates() {
        let list = with_hidden(Vec::new(), "A1", true);
        let list = with_hidden(list, "B2", true);
        let list = with_hidden(list, "A1", true);
        assert_eq!(list, vec!["B2".to_string(), "A1".to_string()]);
        let back: Vec<String> = serde_json::from_value(json!(list)).unwrap();
        assert_eq!(back, list);
        assert_eq!(with_hidden(list, "B2", false), vec!["A1".to_string()]);
        assert_eq!(with_hidden(vec!["A1".into()], "missing", false), vec!["A1".to_string()]);
    }

    #[test]
    fn watchpower_account_removal_keeps_appliances() {
        for key in ["user", "panels", "hidden", "energy"] {
            assert!(WATCHPOWER_ACCOUNT_KEYS.contains(&key));
        }
        assert!(!WATCHPOWER_ACCOUNT_KEYS.contains(&"appliances"));
    }

    #[test]
    fn solar_account_removal_keeps_site_settings() {
        let settings = AppSettings {
            user_id: "me@example.com".into(),
            station_id: "7".into(),
            device_id: "9".into(),
            time_zone: "Asia/Karachi".into(),
            saved_ble_device_id: "ble".into(),
            saved_ble_device_name: "BMS".into(),
            latitude: Some(31.5),
            longitude: Some(74.3),
            ..AppSettings::default()
        };
        let cleared = without_solar_account(settings.clone());
        assert!(cleared.user_id.is_empty() && cleared.station_id.is_empty() && cleared.device_id.is_empty());
        assert_eq!(cleared.time_zone, settings.time_zone);
        assert_eq!(cleared.latitude, settings.latitude);
        assert_eq!(cleared.longitude, settings.longitude);
        assert_eq!(cleared.saved_ble_device_id, settings.saved_ble_device_id);
    }

    fn secrets_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("solar-hub-secrets-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn secrets_round_trip_and_keep_the_other_accounts() {
        let path = secrets_dir("round-trip").join("secrets.json");
        let mut first = serde_json::Map::new();
        first.insert("solar-password".into(), json!("one"));
        save_secrets_file(&path, &first).unwrap();
        first.insert("tuya-access-secret".into(), json!("two"));
        save_secrets_file(&path, &first).unwrap();
        let loaded = load_secrets_file(&path).unwrap();
        assert_eq!(loaded.get("solar-password"), Some(&json!("one")));
        assert_eq!(loaded.get("tuya-access-secret"), Some(&json!("two")));
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn a_missing_or_empty_secrets_file_reads_as_no_secrets() {
        let dir = secrets_dir("empty");
        assert!(load_secrets_file(&dir.join("secrets.json")).unwrap().is_empty());
        let path = dir.join("cut-short.json");
        std::fs::write(&path, b"  \n").unwrap();
        assert!(load_secrets_file(&path).unwrap().is_empty());
    }

    #[test]
    fn an_unreadable_secrets_file_is_never_overwritten() {
        let path = secrets_dir("unreadable").join("secrets.json");
        std::fs::write(&path, b"{\"solar-password\": \"kept\"").unwrap();
        assert!(load_secrets_file(&path).is_err());
        let saved = load_secrets_file(&path).and_then(|mut secrets| {
            secrets.insert("tuya-access-secret".into(), json!("new"));
            save_secrets_file(&path, &secrets)
        });
        assert!(saved.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"solar-password\": \"kept\"");
    }
}
