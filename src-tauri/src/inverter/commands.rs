use chrono::Utc;
use serde::Deserialize;
use tauri::{AppHandle, State};

use super::client::SolarCredentials;
use super::client::SolarClient;
use super::types::{DeviceDetails, InverterSettings, InverterSnapshot, SolarDevice};
use super::InverterState;
use crate::automation::config::{AutomationConfig, BatterySource};
use crate::automation::timed::Setting;
use crate::automation::AutomationState;
use crate::battery::reading::{resolve, InverterInput};
use crate::battery::BatteryState;
use crate::events;
use crate::storage::{
    load_household, get_solar_password, load_app_settings, save_app_settings, save_solar_password, AppSettings,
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
    automation: State<'_, AutomationState>,
    mode: String,
    device_id: Option<String>,
) -> Result<InverterSettings, String> {
    let chosen = setting_value(&mode, &["solar", "sbg", "utility"]);
    let client = state.solar_client();
    family_mode_write(&automation, chosen, async {
        client.write_output_priority(device_id, mode).await.map_err(|error| error.to_string())
    })
    .await
}

/// The family's mode counts only once the inverter has taken it; an app write
/// that is in flight meanwhile is still not taken as confirmed.
async fn family_mode_write<T>(
    automation: &AutomationState,
    chosen: Option<u32>,
    write: impl std::future::Future<Output = Result<T, String>>,
) -> Result<T, String> {
    automation.family_writing_mode();
    let done = write.await?;
    automation.note_pick(chrono::Local::now().naive_local(), chosen);
    automation.family_picked_mode();
    if let Some(value) = chosen {
        automation.family_replaced_timer(Setting::OutputMode, value);
    }
    Ok(done)
}

#[tauri::command]
pub async fn set_charger_priority(
    state: State<'_, InverterState>,
    automation: State<'_, AutomationState>,
    mode: String,
    device_id: Option<String>,
) -> Result<InverterSettings, String> {
    let chosen = setting_value(&mode, &["solar", "solar or utility", "solar only"]);
    let settings = state
        .solar_client()
        .write_charger_priority(device_id, mode)
        .await
        .map_err(|error| error.to_string())?;
    if let Some(value) = chosen {
        automation.family_replaced_timer(Setting::ChargerPriority, value);
    }
    Ok(settings)
}

fn setting_value(text: &str, names: &[&str]) -> Option<u32> {
    let text = text.trim().to_ascii_lowercase();
    text.parse().ok().or_else(|| names.iter().position(|name| *name == text).map(|index| index as u32))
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
    automation: State<'_, AutomationState>,
    enabled: bool,
    device_id: Option<String>,
) -> Result<InverterSettings, String> {
    let settings = state
        .solar_client()
        .write_smart_load(device_id, enabled)
        .await
        .map_err(|error| error.to_string())?;
    automation.family_set_smart_load(enabled).await;
    Ok(settings)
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
    pub node_path: Option<String>,
}

/// `None` keeps the saved secret; an empty string removes it.
fn save_secret(value: Option<String>, save: fn(&str) -> Result<(), String>) -> Result<(), String> {
    value.map_or(Ok(()), |value| save(&value))
}

#[tauri::command]
pub async fn get_solar_settings(app: AppHandle) -> Result<AppSettings, String> {
    Ok(load_app_settings(&app))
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
    Ok(settings)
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
        return Ok(settings);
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
                return Ok(filled);
            }
        }
        Err(error) => tracing::warn!("inverter: could not read the station location: {error}"),
    }
    Ok(settings)
}

#[cfg(test)]
mod family_write_tests {
    use super::*;
    use crate::automation::history::HistoryStore;
    use crate::automation::{PendingMode, SavedDays};

    fn state() -> AutomationState {
        let dir = std::env::temp_dir().join(format!("solar-hub-family-{}", uuid::Uuid::new_v4()));
        AutomationState::new(AutomationConfig::default(), HistoryStore::new(dir), SavedDays::default())
    }

    #[tokio::test]
    async fn a_family_mode_write_that_fails_pauses_nothing_and_keeps_a_pending_safety_switch() {
        let automation = state();
        automation.set_pending_mode(Some(PendingMode { safety: true, ..PendingMode::new(0) }));
        let failed = family_mode_write::<()>(&automation, Some(1), async { Err("offline".into()) }).await;
        assert!(failed.is_err());
        assert_eq!(automation.mode_picks(), 0, "no pick happened");
        assert!(!automation.mode_picked.load(std::sync::atomic::Ordering::SeqCst));
        assert!(automation.mode_switch().is_some_and(|switch| switch.safety), "the safety switch is still wanted");
        assert_eq!(automation.mode_attempts(), 1, "an app write in flight meanwhile still sees the attempt");

        family_mode_write(&automation, Some(1), async { Ok(()) }).await.unwrap();
        assert_eq!(automation.mode_picks(), 1);
        assert!(automation.mode_switch().is_none());
    }
}
