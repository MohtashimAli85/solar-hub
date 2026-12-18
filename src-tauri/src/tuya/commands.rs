use serde::Serialize;
use tauri::{AppHandle, State};

use super::schedule::Schedule;
use super::{Tank, CloudDevice, CloudScene, DeviceEnergy, DeviceState, LogEntry, TuyaConfig, TuyaDevice, TuyaState, REGIONS};
use crate::storage::{save_tuya_config, save_tuya_secret};

#[derive(Debug, Clone, Serialize)]
pub struct RegionInfo {
    pub key: &'static str,
    pub label: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct TuyaView {
    pub region: String,
    pub access_id: String,
    pub uid: String,
    pub has_secret: bool,
    pub devices: Vec<TuyaDevice>,
    pub schedules: Vec<Schedule>,
    pub price_per_kwh: Option<f64>,
    pub regions: Vec<RegionInfo>,
}

async fn view(state: &TuyaState) -> TuyaView {
    let config = state.config.lock().await.clone();
    TuyaView {
        region: config.region,
        access_id: config.access_id,
        uid: config.uid,
        has_secret: state.has_secret().await,
        devices: config.devices,
        schedules: config.schedules,
        price_per_kwh: config.price_per_kwh,
        regions: REGIONS.iter().map(|(key, label, _)| RegionInfo { key, label }).collect(),
    }
}

pub(super) async fn change(app: &AppHandle, state: &TuyaState, edit: impl FnOnce(&mut TuyaConfig)) -> Result<(), String> {
    let mut config = state.config.lock().await;
    edit(&mut config);
    save_tuya_config(app, &config)
}

/// Switches a device, optionally for a limited time, and keeps the log.
pub async fn switch(app: &AppHandle, state: &TuyaState, id: &str, on: bool, minutes: Option<u32>) -> Result<(), String> {
    let device = state
        .config
        .lock()
        .await
        .devices
        .iter()
        .find(|device| device.id == id)
        .cloned()
        .ok_or("That device is not in the list.")?;
    if let Some(sensor) = device.tank_sensor.as_deref().filter(|_| on) {
        match state.tank_level(sensor).await {
            Tank::Dry => {}
            Tank::Full => return Err("The tank is full (the water sensor is wet), so it was not switched on.".into()),
            Tank::Unknown(why) => return Err(format!("Not switched on: {why}. Unlink the tank sensor in Settings to run it without one.")),
        }
    }
    state.set_switch(&device, on).await?;
    let off_at = (on && minutes.is_some_and(|m| m > 0)).then(|| chrono::Utc::now().timestamp() + i64::from(minutes.unwrap_or(0)) * 60);
    change(app, state, |config| match off_at {
        Some(at) => {
            config.pending_off.insert(id.to_string(), at);
        }
        None => {
            config.pending_off.remove(id);
        }
    })
    .await?;
    let message = match (on, minutes) {
        (true, Some(m)) if m > 0 => format!("switched on for {m} min"),
        (true, _) => "switched on".to_string(),
        (false, _) => "switched off".to_string(),
    };
    state.log(&device.name, message).await;
    Ok(())
}

#[tauri::command]
pub async fn get_tuya(state: State<'_, TuyaState>) -> Result<TuyaView, String> {
    Ok(view(&state).await)
}

#[tauri::command]
pub async fn save_tuya_account(
    app: AppHandle,
    state: State<'_, TuyaState>,
    region: String,
    access_id: String,
    access_secret: Option<String>,
    uid: String,
) -> Result<TuyaView, String> {
    if let Some(secret) = access_secret.as_deref().map(str::trim).filter(|secret| !secret.is_empty()) {
        save_tuya_secret(secret)?;
        state.set_secret(secret.to_string()).await;
    }
    change(&app, &state, |config| {
        config.region = region;
        config.access_id = access_id.trim().to_string();
        config.uid = uid.trim().to_string();
    })
    .await?;
    state.forget_token().await;
    Ok(view(&state).await)
}

#[tauri::command]
pub async fn remove_tuya_account(app: AppHandle, state: State<'_, TuyaState>) -> Result<TuyaView, String> {
    save_tuya_secret("")?;
    state.set_secret(String::new()).await;
    change(&app, &state, |config| *config = TuyaConfig::default()).await?;
    Ok(view(&state).await)
}

#[tauri::command]
pub async fn find_tuya_devices(state: State<'_, TuyaState>) -> Result<Vec<CloudDevice>, String> {
    state.cloud_devices().await
}

#[tauri::command]
pub async fn add_tuya_device(
    app: AppHandle,
    state: State<'_, TuyaState>,
    id: String,
    name: String,
    watts: Option<f64>,
) -> Result<TuyaView, String> {
    let status = state.raw_status(&id).await?;
    let switch_code = match super::pick_switch_code(&status) {
        Some(code) => code,
        None if super::water_wet(&status).is_some() => String::new(),
        None => return Err("That device has no on/off switch and isn't a water sensor.".into()),
    };
    let scales = state.scales(&id).await;
    let name = if name.trim().is_empty() { id.clone() } else { name.trim().to_string() };
    change(&app, &state, |config| {
        config.devices.retain(|device| device.id != id);
        config.devices.push(TuyaDevice { id, name, switch_code, watts: watts.filter(|w| *w > 0.0), cut_below_soc: None, cut_on_outage: false, scales, tank_sensor: None });
    })
    .await?;
    Ok(view(&state).await)
}

#[tauri::command]
pub async fn update_tuya_device(
    app: AppHandle,
    state: State<'_, TuyaState>,
    id: String,
    name: String,
    watts: Option<f64>,
    cut_below_soc: Option<f64>,
    cut_on_outage: bool,
    tank_sensor: Option<String>,
) -> Result<TuyaView, String> {
    change(&app, &state, |config| {
        let sensor = tank_sensor.filter(|sensor| *sensor != id && config.devices.iter().any(|device| device.id == *sensor && device.is_sensor()));
        if let Some(device) = config.devices.iter_mut().find(|device| device.id == id) {
            if !name.trim().is_empty() {
                device.name = name.trim().to_string();
            }
            device.watts = watts.filter(|w| *w > 0.0);
            device.cut_below_soc = cut_below_soc.filter(|soc| *soc > 0.0 && *soc <= 100.0);
            device.cut_on_outage = cut_on_outage;
            device.tank_sensor = if device.is_sensor() { None } else { sensor };
        }
    })
    .await?;
    Ok(view(&state).await)
}

#[tauri::command]
pub async fn remove_tuya_device(app: AppHandle, state: State<'_, TuyaState>, id: String) -> Result<TuyaView, String> {
    change(&app, &state, |config| {
        config.devices.retain(|device| device.id != id);
        for device in config.devices.iter_mut().filter(|device| device.tank_sensor.as_deref() == Some(id.as_str())) {
            device.tank_sensor = None;
        }
        config.schedules.retain(|schedule| schedule.device_id != id);
        config.pending_off.remove(&id);
    })
    .await?;
    Ok(view(&state).await)
}

#[tauri::command]
pub async fn get_tuya_states(state: State<'_, TuyaState>) -> Result<Vec<DeviceState>, String> {
    let devices = state.config.lock().await.devices.clone();
    Ok(futures_util::future::join_all(devices.iter().map(|device| state.state_of(device))).await)
}

#[tauri::command]
pub async fn set_tuya_switch(
    app: AppHandle,
    state: State<'_, TuyaState>,
    id: String,
    on: bool,
    minutes: Option<u32>,
) -> Result<(), String> {
    switch(&app, &state, &id, on, minutes).await
}

#[tauri::command]
pub async fn cancel_tuya_countdown(app: AppHandle, state: State<'_, TuyaState>, id: String) -> Result<(), String> {
    change(&app, &state, |config| {
        config.pending_off.remove(&id);
    })
    .await
}

#[tauri::command]
pub async fn save_tuya_schedule(
    app: AppHandle,
    state: State<'_, TuyaState>,
    mut schedule: Schedule,
) -> Result<TuyaView, String> {
    if super::schedule::parse_time(&schedule.time).is_none() {
        return Err("The time must look like 18:30.".into());
    }
    if let Some(latest) = schedule.smart.as_ref().and_then(|rule| rule.latest_start.as_deref()) {
        if super::schedule::parse_time(latest).is_none() {
            return Err("The latest start must look like 15:00.".into());
        }
    }
    if schedule.days.iter().any(|day| *day > 6) {
        return Err("Days run from 0 (Monday) to 6 (Sunday).".into());
    }
    schedule.days.sort_unstable();
    schedule.days.dedup();
    if schedule.id.is_empty() {
        schedule.id = uuid::Uuid::new_v4().to_string();
    }
    // An edited schedule may run again today.
    schedule.last_run = None;
    change(&app, &state, |config| {
        if !config.devices.iter().any(|device| device.id == schedule.device_id) {
            return;
        }
        match config.schedules.iter_mut().find(|existing| existing.id == schedule.id) {
            Some(existing) => *existing = schedule,
            None => config.schedules.push(schedule),
        }
    })
    .await?;
    Ok(view(&state).await)
}

#[tauri::command]
pub async fn remove_tuya_schedule(app: AppHandle, state: State<'_, TuyaState>, id: String) -> Result<TuyaView, String> {
    change(&app, &state, |config| config.schedules.retain(|schedule| schedule.id != id)).await?;
    Ok(view(&state).await)
}

#[tauri::command]
pub async fn get_tuya_log(state: State<'_, TuyaState>) -> Result<Vec<LogEntry>, String> {
    Ok(state.log_entries().await)
}

#[tauri::command]
pub async fn get_tuya_notes(state: State<'_, TuyaState>) -> Result<std::collections::HashMap<String, String>, String> {
    Ok(state.notes.lock().await.clone())
}

#[tauri::command]
pub async fn set_tuya_price(app: AppHandle, state: State<'_, TuyaState>, price: Option<f64>) -> Result<TuyaView, String> {
    change(&app, &state, |config| config.price_per_kwh = price.filter(|p| *p > 0.0)).await?;
    Ok(view(&state).await)
}

#[tauri::command]
pub async fn get_tuya_energy(app: AppHandle, state: State<'_, TuyaState>) -> Result<Vec<DeviceEnergy>, String> {
    let config = state.config.lock().await;
    Ok(super::energy_summary(&config, super::runner::site_now(&app).date()))
}

#[tauri::command]
pub async fn import_tuya_energy(app: AppHandle, state: State<'_, TuyaState>) -> Result<usize, String> {
    let site = super::runner::site_now(&app);
    let offset = (site - chrono::Utc::now().naive_utc()).num_seconds();
    let count = state.import_energy(site.date(), (offset as f64 / 900.0).round() as i64 * 900, 30).await?;
    change(&app, &state, |_| {}).await?;
    state.log("Energy", format!("imported {count} days from Tuya")).await;
    Ok(count)
}

#[tauri::command]
pub async fn find_tuya_scenes(state: State<'_, TuyaState>) -> Result<Vec<CloudScene>, String> {
    state.cloud_scenes().await
}

#[tauri::command]
pub async fn run_tuya_scene(state: State<'_, TuyaState>, home_id: String, scene_id: String, name: String) -> Result<(), String> {
    state.run_scene(&home_id, &scene_id).await?;
    state.log("Scene", format!("ran \"{name}\"")).await;
    Ok(())
}
