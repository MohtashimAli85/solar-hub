//! The clouds Solar Hub can read and the devices each one has. Solar of
//! Things is the home system the automation runs on; WatchPower inverters
//! are read-only and shown on their own dashboard.

use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use super::watchpower_history::WatchPowerHistory;
use crate::automation::solar::MeasuredPv;
use crate::site::{solar_outlook, SiteWeather, SolarOutlook};
use chrono::Local;
use super::watchpower::{WatchPowerClient, WatchPowerCredentials, WatchPowerDevice, WatchPowerReading};
use crate::storage::{
    get_watchpower_password, load_app_settings, load_watchpower_panels, load_watchpower_user, save_watchpower_panel, save_watchpower_password, save_watchpower_user,
};

#[derive(Debug, Clone, Serialize)]
pub struct SourceDevice {
    pub id: String,
    pub name: String,
    pub online: Option<bool>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Source {
    pub kind: &'static str,
    pub name: &'static str,
    pub configured: bool,
    pub read_only: bool,
    pub devices: Vec<SourceDevice>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WatchPowerAccount {
    pub user: String,
    pub has_password: bool,
}

#[tauri::command]
pub async fn get_sources(app: AppHandle, watchpower: State<'_, WatchPowerClient>) -> Result<Vec<Source>, String> {
    let settings = load_app_settings(&app);
    let solar = Source {
        kind: "solar_of_things",
        name: "Solar of Things",
        configured: !settings.user_id.is_empty(),
        read_only: false,
        devices: vec![SourceDevice {
            id: settings.device_id.clone(),
            name: "Home inverter".into(),
            online: None,
            status: None,
        }],
        error: None,
    };
    let mut watchpower_source = Source {
        kind: "watchpower",
        name: "WatchPower",
        configured: true,
        read_only: true,
        devices: Vec::new(),
        error: None,
    };
    match load_saved_login(&app, &watchpower).await {
        Ok(false) => watchpower_source.configured = false,
        Ok(true) => match watchpower.devices().await {
            Ok(devices) => {
                watchpower_source.devices = devices
                    .iter()
                    .map(|device| SourceDevice {
                        id: device.sn.clone(),
                        name: device.display_name(),
                        online: Some(device.online()),
                        status: Some(device.status_name.clone()),
                    })
                    .collect();
            }
            Err(error) => watchpower_source.error = Some(error.to_string()),
        },
        Err(error) => watchpower_source.error = Some(error),
    }
    Ok(vec![solar, watchpower_source])
}

/// Loads the saved login when it's first needed, and again after a failed
/// keychain read (macOS refuses it while the Mac is asleep or locked).
pub async fn load_saved_login(app: &AppHandle, watchpower: &WatchPowerClient) -> Result<bool, String> {
    if watchpower.is_configured().await {
        return Ok(true);
    }
    let user = load_watchpower_user(app);
    if user.is_empty() {
        return Ok(false);
    }
    let password = get_watchpower_password()
        .map_err(|error| format!("Couldn't read the WatchPower password from the keychain: {error}"))?
        .unwrap_or_default();
    if password.is_empty() {
        return Ok(false);
    }
    watchpower.use_saved_login(WatchPowerCredentials { user, password }).await;
    Ok(true)
}

#[tauri::command]
pub async fn get_watchpower_reading(
    app: AppHandle,
    watchpower: State<'_, WatchPowerClient>,
    sn: String,
    fresh: Option<bool>,
) -> Result<WatchPowerReading, String> {
    load_saved_login(&app, &watchpower).await?;
    let reading = watchpower.reading(&sn, fresh.unwrap_or(false)).await.map_err(|error| error.to_string())?;
    if let Some(history) = app.try_state::<WatchPowerHistory>() {
        history.record(&app, &sn, &reading);
    }
    Ok(reading)
}

#[tauri::command]
pub async fn set_watchpower_panel_watts(app: AppHandle, sn: String, watts: Option<f64>) -> Result<(), String> {
    let sn = sn.trim();
    if sn.is_empty() {
        return Err("Pick an inverter first.".into());
    }
    if let Some(watts) = watts {
        if !watts.is_finite() || !(0.0..=100_000.0).contains(&watts) {
            return Err("Panel size must be between 0 and 100,000 W.".into());
        }
    }
    save_watchpower_panel(&app, sn, watts)
}

#[tauri::command]
pub async fn get_watchpower_outlook(
    app: AppHandle,
    weather: State<'_, SiteWeather>,
    history: State<'_, WatchPowerHistory>,
    sn: String,
    refresh: Option<bool>,
) -> Result<SolarOutlook, String> {
    let settings = load_app_settings(&app);
    let location = settings.latitude.zip(settings.longitude);
    let forecast = match location {
        Some((latitude, longitude)) => weather.forecast(latitude, longitude, refresh.unwrap_or(false)).await,
        None => None,
    };
    let panel_watts = load_watchpower_panels(&app).get(sn.trim()).copied();
    let measured = history
        .today(&app, sn.trim())
        .into_iter()
        .filter_map(|point| Some(MeasuredPv { at: point.at, watts: point.pv_w?, held_back: false }))
        .collect();
    let mut outlook = solar_outlook(forecast.as_ref(), panel_watts, measured, Local::now().naive_local());
    outlook.location_set = location.is_some();
    outlook.fetched_at = weather.fetched_at().await.map(|at| at.with_timezone(&Local).naive_local());
    Ok(outlook)
}

const WATCHPOWER_RECORD_EVERY: std::time::Duration = std::time::Duration::from_secs(5 * 60);

pub fn spawn_watchpower_recorder(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            record_all_watchpower(&app).await;
            tokio::time::sleep(WATCHPOWER_RECORD_EVERY).await;
        }
    });
}

async fn record_all_watchpower(app: &AppHandle) {
    let (Some(watchpower), Some(history)) = (app.try_state::<WatchPowerClient>(), app.try_state::<WatchPowerHistory>())
    else {
        return;
    };
    match load_saved_login(app, &watchpower).await {
        Ok(true) => {}
        Ok(false) => return,
        Err(error) => {
            tracing::warn!("WatchPower solar record skipped: {error}");
            return;
        }
    }
    let devices = match watchpower.devices().await {
        Ok(devices) => devices,
        Err(error) => {
            tracing::warn!("WatchPower solar record couldn't list inverters: {error}");
            return;
        }
    };
    for device in devices {
        match watchpower.reading(&device.sn, false).await {
            Ok(reading) => history.record(app, &device.sn, &reading),
            Err(error) => tracing::warn!("WatchPower solar record couldn't read {}: {error}", device.sn),
        }
    }
}

#[tauri::command]
pub async fn get_watchpower_account(app: AppHandle) -> Result<WatchPowerAccount, String> {
    Ok(WatchPowerAccount {
        user: load_watchpower_user(&app),
        has_password: get_watchpower_password()?.is_some(),
    })
}

/// `None` keeps the saved password; an empty one removes it.
#[tauri::command]
pub async fn save_watchpower_account(
    app: AppHandle,
    watchpower: State<'_, WatchPowerClient>,
    user: String,
    password: Option<String>,
) -> Result<WatchPowerAccount, String> {
    let user = user.trim().to_string();
    save_watchpower_user(&app, &user)?;
    if let Some(password) = password {
        save_watchpower_password(&password)?;
    }
    let password = get_watchpower_password()?.unwrap_or_default();
    let has_password = !password.is_empty();
    watchpower.set_credentials(WatchPowerCredentials { user: user.clone(), password }).await;
    Ok(WatchPowerAccount { user, has_password })
}

/// Lists the inverters on a WatchPower account with the typed password (or
/// the saved one) without saving anything.
#[tauri::command]
pub async fn find_watchpower_devices(user: String, password: Option<String>) -> Result<Vec<WatchPowerDevice>, String> {
    let password = match password.filter(|password| !password.is_empty()) {
        Some(password) => password,
        None => get_watchpower_password()?.unwrap_or_default(),
    };
    WatchPowerClient::new(WatchPowerCredentials { user: user.trim().to_string(), password })
        .devices()
        .await
        .map_err(|error| error.to_string())
}
