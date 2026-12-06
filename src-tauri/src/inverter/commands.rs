use chrono::Utc;
use serde::Deserialize;
use tauri::{AppHandle, State};

use super::client::SolarCredentials;
use super::client::SolarClient;
use super::types::{DeviceDetails, InverterSettings, InverterSnapshot, SolarDevice};
use super::InverterState;
use crate::automation::config::{AutomationConfig, BatterySource};
use crate::battery::reading::{resolve, InverterInput};
use crate::battery::BatteryState;
use crate::events;
use crate::storage::{
    load_household, get_gemini_api_key, get_groq_api_key, get_solar_password, load_app_settings, save_app_settings,
    save_gemini_api_key, save_groq_api_key, save_solar_password, AppSettings,
};

#[tauri::command]
pub async fn get_inverter_snapshot(
    state: State<'_, InverterState>,
    battery: State<'_, BatteryState>,
    app: AppHandle,
) -> Result<InverterSnapshot, String> {
    let mut snapshot = state
        .solar_client()
        .read_inverter_snapshot(None)
        .await
        .map_err(|error| error.to_string())?;
    let config = load_household(&app).apply(AutomationConfig::default());
    let (battery_a, battery_v, no_battery) = match config.battery_source {
        BatterySource::Ble => {
            let bms = if battery.connection_status().await.connected {
                battery.latest_snapshot().await
            } else {
                None
            };
            (bms.as_ref().map(|b| b.current), bms.as_ref().map(|b| b.voltage), false)
        }
        BatterySource::Inverter => {
            let now = Utc::now();
            let input = InverterInput { snapshot: &snapshot, captured_at: now, online: None };
            let reading = resolve(BatterySource::Inverter, None, Some(&input), &config, now);
            let volts = reading.volts.filter(|volts| reading.is_live() && *volts > 0.0);
            let current = reading.current_a.filter(|_| reading.is_live() && reading.has_current);
            (current, volts, false)
        }
        BatterySource::None | BatterySource::Unset => (None, None, true),
    };
    snapshot.grid = Some(snapshot.grid_status_for(battery_a, battery_v, no_battery));
    events::emit(&app, events::INVERTER_SNAPSHOT, &snapshot);
    battery.record_inverter_snapshot(&snapshot, None).await;
    battery.publish_reading(&app).await;
    Ok(snapshot)
}

#[tauri::command]
pub async fn get_inverter_settings(
    state: State<'_, InverterState>,
    device_id: Option<String>,
) -> Result<InverterSettings, String> {
    let device_id = match device_id {
        Some(id) if !id.trim().is_empty() => id,
        _ => state.solar_client().credentials().await.device_id,
    };
    state
        .solar_client()
        .read_inverter_settings(&device_id)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_output_priority(
    state: State<'_, InverterState>,
    mode: String,
    device_id: Option<String>,
) -> Result<InverterSettings, String> {
    state
        .solar_client()
        .write_output_priority(device_id, mode)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_charger_priority(
    state: State<'_, InverterState>,
    mode: String,
    device_id: Option<String>,
) -> Result<InverterSettings, String> {
    state
        .solar_client()
        .write_charger_priority(device_id, mode)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_ac_input_range(
    state: State<'_, InverterState>,
    enabled: bool,
    device_id: Option<String>,
) -> Result<InverterSettings, String> {
    state
        .solar_client()
        .write_ac_input_range(device_id, enabled)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_grid_feed_in(
    state: State<'_, InverterState>,
    enabled: bool,
    device_id: Option<String>,
) -> Result<InverterSettings, String> {
    state
        .solar_client()
        .write_grid_feed_in(device_id, enabled)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_smart_load(
    state: State<'_, InverterState>,
    enabled: bool,
    device_id: Option<String>,
) -> Result<InverterSettings, String> {
    state
        .solar_client()
        .write_smart_load(device_id, enabled)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_low_battery_cutoff_voltage(
    state: State<'_, InverterState>,
    value: f64,
    device_id: Option<String>,
) -> Result<InverterSettings, String> {
    state
        .solar_client()
        .write_low_battery_cutoff_voltage(device_id, value)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_high_cutoff_voltage(
    state: State<'_, InverterState>,
    value: f64,
    device_id: Option<String>,
) -> Result<InverterSettings, String> {
    state
        .solar_client()
        .write_high_cutoff_voltage(device_id, value)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_low_dc_cutoff_soc(
    state: State<'_, InverterState>,
    value: f64,
    device_id: Option<String>,
) -> Result<InverterSettings, String> {
    state
        .solar_client()
        .write_low_dc_cutoff_soc(device_id, value)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_max_total_charge_current(
    state: State<'_, InverterState>,
    value: f64,
    device_id: Option<String>,
) -> Result<InverterSettings, String> {
    state
        .solar_client()
        .write_max_total_charge_current(device_id, value)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_max_utility_charge_current(
    state: State<'_, InverterState>,
    value: f64,
    device_id: Option<String>,
) -> Result<InverterSettings, String> {
    state
        .solar_client()
        .write_max_utility_charge_current(device_id, value)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn get_device_details(
    state: State<'_, InverterState>,
    device_id: Option<String>,
) -> Result<DeviceDetails, String> {
    state
        .solar_client()
        .read_device_details(device_id)
        .await
        .map_err(|error| error.to_string())
}

#[derive(Debug, Clone, Deserialize)]
pub struct SolarSettingsInput {
    pub user_id: String,
    pub station_id: String,
    pub device_id: String,
    #[serde(default)]
    pub device_name: String,
    pub time_zone: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub latitude: Option<f64>,
    #[serde(default)]
    pub longitude: Option<f64>,
    #[serde(default)]
    pub gemini_api_key: Option<String>,
    #[serde(default)]
    pub groq_api_key: Option<String>,
    #[serde(default)]
    pub node_path: Option<String>,
}

/// Secrets live in the OS keychain and are never returned; the UI only learns
/// whether each one is saved.
fn with_secret_flags(mut settings: AppSettings) -> Result<AppSettings, String> {
    settings.has_gemini_api_key = get_gemini_api_key()?.is_some();
    settings.has_groq_api_key = get_groq_api_key()?.is_some();
    Ok(settings)
}

#[tauri::command]
pub async fn extra_groq_key_count() -> Result<usize, String> {
    Ok(crate::storage::get_extra_groq_keys()?.len())
}

#[tauri::command]
pub async fn add_extra_groq_key(key: String) -> Result<usize, String> {
    let key = key.trim().to_string();
    if key.is_empty() || key.contains(char::is_whitespace) {
        return Err("Paste one Groq API key.".into());
    }
    let mut keys = crate::storage::get_extra_groq_keys()?;
    if keys.contains(&key) || get_groq_api_key()?.as_deref() == Some(key.as_str()) {
        return Err("That key is already saved.".into());
    }
    keys.push(key);
    crate::storage::save_extra_groq_keys(&keys)?;
    Ok(keys.len())
}

#[tauri::command]
pub async fn remove_extra_groq_key(index: usize) -> Result<usize, String> {
    let mut keys = crate::storage::get_extra_groq_keys()?;
    if index < keys.len() {
        keys.remove(index);
        crate::storage::save_extra_groq_keys(&keys)?;
    }
    Ok(keys.len())
}

/// `None` keeps the saved secret; an empty string removes it.
fn save_secret(value: Option<String>, save: fn(&str) -> Result<(), String>) -> Result<(), String> {
    value.map_or(Ok(()), |value| save(&value))
}

#[tauri::command]
pub async fn get_solar_settings(app: AppHandle) -> Result<AppSettings, String> {
    with_secret_flags(load_app_settings(&app))
}

#[tauri::command]
pub async fn update_solar_settings(
    app: AppHandle,
    state: State<'_, InverterState>,
    input: SolarSettingsInput,
) -> Result<AppSettings, String> {
    let saved = load_app_settings(&app);
    let settings = AppSettings {
        user_id: input.user_id.trim().to_string(),
        station_id: input.station_id.trim().to_string(),
        device_id: input.device_id.trim().to_string(),
        device_name: input.device_name.trim().to_string(),
        time_zone: input.time_zone.trim().to_string(),
        latitude: input.latitude,
        longitude: input.longitude,
        node_path: input.node_path.map_or_else(|| saved.node_path.clone(), |path| path.trim().to_string()),
        ..saved
    };
    save_app_settings(&app, &settings)?;
    save_secret(input.password, save_solar_password)?;
    save_secret(input.gemini_api_key, save_gemini_api_key)?;
    save_secret(input.groq_api_key, save_groq_api_key)?;
    let stored_password = get_solar_password()
        .map_err(|error| error.to_string())?
        .unwrap_or_default();
    let credentials = SolarCredentials {
        user_id: settings.user_id.clone(),
        password: stored_password,
        station_id: settings.station_id.clone(),
        device_id: settings.device_id.clone(),
        time_zone: settings.time_zone.clone(),
    };
    state.solar_client().set_credentials(credentials).await;
    with_secret_flags(settings)
}

#[tauri::command]
pub async fn find_solar_devices(
    user_id: String,
    password: Option<String>,
    time_zone: Option<String>,
) -> Result<Vec<SolarDevice>, String> {
    let password = match password.filter(|value| !value.is_empty()) {
        Some(password) => password,
        None => get_solar_password()?.unwrap_or_default(),
    };
    let client = SolarClient::new(SolarCredentials {
        user_id: user_id.trim().to_string(),
        password,
        time_zone: time_zone.unwrap_or_default().trim().to_string(),
        ..SolarCredentials::default()
    });
    let devices = client.list_devices().await.map_err(|error| error.to_string())?;
    if devices.is_empty() {
        return Err("No inverter found on this Solar of Things account".into());
    }
    Ok(devices)
}

#[tauri::command]
pub async fn fill_site_from_station(
    app: AppHandle,
    state: State<'_, InverterState>,
    station_id: String,
) -> Result<AppSettings, String> {
    let settings = load_app_settings(&app);
    let station_id = station_id.trim();
    if station_id.is_empty() || (settings.latitude.is_some() && settings.longitude.is_some()) {
        return with_secret_flags(settings);
    }
    match state.solar_client().station_location(station_id).await {
        Ok(location) => {
            if let (Some(latitude), Some(longitude)) = (location.latitude, location.longitude) {
                let filled = AppSettings {
                    latitude: Some(latitude),
                    longitude: Some(longitude),
                    ..settings
                };
                save_app_settings(&app, &filled)?;
                return with_secret_flags(filled);
            }
        }
        Err(error) => tracing::warn!("inverter: could not read the station location: {error}"),
    }
    with_secret_flags(settings)
}
