//! The clouds Solar Hub can read and the devices each one has. Solar of
//! Things is the home system the automation runs on; WatchPower inverters
//! are read-only and shown on their own dashboard.

use std::collections::HashMap;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use super::local::LocalLink;
use super::watchpower_history::{SolarPoint, WatchPowerHistory};
use super::watchpower_loads::{advise_all, apply_live_sun, due_reminders, LivePv, LoadAdvice, LoadKind, LoadsBook, MarkKind, WatchLoad};
use crate::notifications::Notifier;
use crate::automation::solar::MeasuredPv;
use crate::energy::units::split_point;
use crate::energy::watchpower::unit_points_from_samples;
use crate::automation::loads::SunHour;
use crate::household::{ApplianceSpec, Device, Household};
use crate::site::{house_profile, solar_outlook, spare_sun, SiteWeather, SolarOutlook};
use chrono::{Duration, Local, NaiveDateTime};
use super::watchpower::{WatchPowerClient, WatchPowerCredentials, WatchPowerDevice, WatchPowerReading};
use crate::energy::watchpower::WatchPowerEnergy;
use crate::storage::{
    clear_solar_account, clear_watchpower_account, get_watchpower_password, load_app_settings, load_hidden_watchpower, load_watchpower_appliances, load_watchpower_loads, load_watchpower_panels, save_watchpower_loads, load_watchpower_user, save_watchpower_appliances, save_watchpower_panel, save_watchpower_password, save_watchpower_user, set_watchpower_hidden, AppSettings,
};
use super::client::SolarCredentials;
use super::InverterState;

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
    pub hidden_devices: Vec<SourceDevice>,
    pub error: Option<String>,
}

fn source_device(device: &WatchPowerDevice) -> SourceDevice {
    SourceDevice {
        id: device.sn.clone(),
        name: device.display_name(),
        online: Some(device.online()),
        status: Some(device.status_name.clone()),
    }
}

pub fn without_hidden(devices: Vec<WatchPowerDevice>, hidden: &[String]) -> Vec<WatchPowerDevice> {
    devices.into_iter().filter(|device| !hidden.contains(&device.sn)).collect()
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
        hidden_devices: Vec::new(),
        error: None,
    };
    let mut watchpower_source = Source {
        kind: "watchpower",
        name: "WatchPower",
        configured: true,
        read_only: true,
        devices: Vec::new(),
        hidden_devices: Vec::new(),
        error: None,
    };
    let hidden = load_hidden_watchpower(&app);
    match load_saved_login(&app, &watchpower).await {
        Ok(false) => watchpower_source.configured = false,
        Ok(true) => match watchpower.devices().await {
            Ok(devices) => {
                let (hidden_devices, shown): (Vec<_>, Vec<_>) =
                    devices.into_iter().partition(|device| hidden.contains(&device.sn));
                watchpower_source.devices = shown.iter().map(source_device).collect();
                watchpower_source.hidden_devices = hidden_devices.iter().map(source_device).collect();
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
    let local = app.try_state::<LocalLink>();
    let mut reading = match watchpower.reading(&sn, fresh.unwrap_or(false)).await {
        Ok(reading) => {
            if let Some(history) = app.try_state::<WatchPowerHistory>() {
                history.record(&app, &sn, &reading);
            }
            reading
        }
        // With no internet the dongle can still be reached on the home network.
        Err(error) => match (local.as_ref().is_some_and(|local| local.fresh().is_some()), watchpower.last_known(&sn).await) {
            (true, Some(known)) => known,
            _ => return Err(error.to_string()),
        },
    };
    if let Some(local) = local {
        local.overlay(&mut reading);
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

fn measured_from(points: &[SolarPoint]) -> Vec<MeasuredPv> {
    let splits: HashMap<NaiveDateTime, (f64, f64, f64)> = unit_points_from_samples(points)
        .iter()
        .map(|unit| {
            let (_, battery, grid) = split_point(unit);
            (unit.at, (unit.house_w, battery, grid))
        })
        .collect();
    points
        .iter()
        .filter_map(|point| {
            let split = splits.get(&point.at);
            Some(MeasuredPv {
                at: point.at,
                watts: point.pv_w?,
                held_back: false,
                house_w: split.map(|split| split.0.round()),
                battery_w: split.map(|split| split.1.round()),
                grid_w: split.map(|split| split.2.round()),
            })
        })
        .collect()
}

async fn watchpower_outlook(
    app: &AppHandle,
    weather: &SiteWeather,
    history: &WatchPowerHistory,
    sn: &str,
    refresh: bool,
    now: NaiveDateTime,
) -> SolarOutlook {
    let settings = load_app_settings(app);
    let location = settings.latitude.zip(settings.longitude);
    let forecast = match location {
        Some((latitude, longitude)) => weather.forecast(latitude, longitude, refresh).await,
        None => None,
    };
    let panel_watts = load_watchpower_panels(app).get(sn).copied();
    let measured = measured_from(&history.today(app, sn));
    let mut outlook = solar_outlook(forecast.as_ref(), panel_watts, measured, now);
    outlook.location_set = location.is_some();
    outlook.fetched_at = weather.fetched_at().await.map(|at| at.with_timezone(&Local).naive_local());
    outlook
}

#[tauri::command]
pub async fn get_watchpower_outlook(
    app: AppHandle,
    weather: State<'_, SiteWeather>,
    history: State<'_, WatchPowerHistory>,
    sn: String,
    refresh: Option<bool>,
) -> Result<SolarOutlook, String> {
    Ok(watchpower_outlook(&app, &weather, &history, sn.trim(), refresh.unwrap_or(false), Local::now().naive_local()).await)
}

#[derive(Debug, Clone, Serialize)]
pub struct WatchPowerSunLoads {
    pub sun_hours: Vec<SunHour>,
    pub appliances: Vec<Device>,
    pub loads: Vec<LoadAdvice>,
}

async fn watchpower_sun_hours(
    app: &AppHandle,
    weather: &SiteWeather,
    history: &WatchPowerHistory,
    sn: &str,
    live: Option<&LivePv>,
    now: NaiveDateTime,
) -> Vec<SunHour> {
    let outlook = watchpower_outlook(app, weather, history, sn, false, now).await;
    let from = (now.date() - Duration::days(HOUSE_PROFILE_DAYS)).and_hms_opt(0, 0, 0).expect("midnight");
    let loads: Vec<(NaiveDateTime, f64)> =
        history.between(app, sn, from, now).into_iter().filter_map(|point| Some((point.at, point.load_w?))).collect();
    let live_house = loads.iter().filter(|(at, _)| at.date() == now.date()).max_by_key(|(at, _)| *at).map(|(_, watts)| *watts);
    let profile = house_profile(&loads, now, HOUSE_PROFILE_DAYS);
    let mut hours = spare_sun(&outlook.expected, &profile, live_house, now);
    if let Some(live) = live {
        apply_live_sun(&mut hours, live, now);
    }
    hours
}

fn live_pv(reading: &WatchPowerReading) -> LivePv {
    LivePv { pv_w: reading.pv_w, soc: reading.battery_soc, battery_detected: reading.battery_detected, stale: reading.stale }
}

#[tauri::command]
pub async fn get_watchpower_sun_loads(
    app: AppHandle,
    weather: State<'_, SiteWeather>,
    history: State<'_, WatchPowerHistory>,
    sn: String,
) -> Result<WatchPowerSunLoads, String> {
    let sn = sn.trim();
    let now = Local::now().naive_local();
    let reading = match app.try_state::<WatchPowerClient>() {
        Some(client) => client.reading(sn, false).await.ok(),
        None => None,
    };
    let sun_hours = watchpower_sun_hours(&app, &weather, &history, sn, reading.as_ref().map(live_pv).as_ref(), now).await;
    let loads = advise_all(&load_watchpower_loads(&app), sn, &sun_hours, now);
    Ok(WatchPowerSunLoads { sun_hours, appliances: load_watchpower_appliances(&app).devices, loads })
}

static LOADS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn edit_loads<T>(app: &AppHandle, edit: impl FnOnce(&mut LoadsBook) -> Result<T, String>) -> Result<T, String> {
    let _guard = LOADS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut book = load_watchpower_loads(app);
    let result = edit(&mut book)?;
    save_watchpower_loads(app, &book)?;
    Ok(result)
}

fn inverter_sn(sn: &str) -> Result<&str, String> {
    let sn = sn.trim();
    if sn.is_empty() {
        return Err("Pick an inverter first.".into());
    }
    Ok(sn)
}

#[tauri::command]
pub async fn get_watchpower_loads(app: AppHandle, sn: String) -> Result<Vec<WatchLoad>, String> {
    Ok(load_watchpower_loads(&app).loads_of(sn.trim()))
}

#[tauri::command]
pub async fn save_watchpower_load(app: AppHandle, sn: String, load: WatchLoad) -> Result<Vec<WatchLoad>, String> {
    let sn = inverter_sn(&sn)?;
    edit_loads(&app, |book| {
        book.save_load(sn, load)?;
        Ok(book.loads_of(sn))
    })
}

#[tauri::command]
pub async fn remove_watchpower_load(app: AppHandle, sn: String, kind: LoadKind) -> Result<Vec<WatchLoad>, String> {
    let sn = inverter_sn(&sn)?;
    edit_loads(&app, |book| {
        book.remove_load(sn, kind);
        Ok(book.loads_of(sn))
    })
}

#[tauri::command]
pub async fn mark_watchpower_load(app: AppHandle, sn: String, kind: LoadKind, mark: Option<MarkKind>) -> Result<(), String> {
    let sn = inverter_sn(&sn)?;
    edit_loads(&app, |book| book.set_mark(sn, kind, mark, Local::now().date_naive()))
}

async fn remind_watchpower_loads(app: &AppHandle, sn: &str, reading: &WatchPowerReading) {
    let (Some(weather), Some(history), Some(notifier)) =
        (app.try_state::<SiteWeather>(), app.try_state::<WatchPowerHistory>(), app.try_state::<Notifier>())
    else {
        return;
    };
    let now = Local::now().naive_local();
    let hours = watchpower_sun_hours(app, &weather, &history, sn, Some(&live_pv(reading)), now).await;
    let due = match edit_loads(app, |book| {
        let advice = advise_all(book, sn, &hours, now);
        let due = due_reminders(book, sn, &reading.device.display_name(), &advice, now.date());
        for reminder in &due {
            book.note_reminded(sn, reminder.kind, now.date());
        }
        Ok(due)
    }) {
        Ok(due) => due,
        Err(error) => {
            tracing::warn!("WatchPower load reminders skipped for {sn}: {error}");
            return;
        }
    };
    for reminder in due {
        notifier.send(reminder.kind.importance(), &reminder.title, &reminder.body);
    }
}

const HOUSE_PROFILE_DAYS: i64 = 7;

static APPLIANCES_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn edit_appliances<T>(app: &AppHandle, edit: impl FnOnce(&mut Household) -> Result<T, String>) -> Result<Household, String> {
    let _guard = APPLIANCES_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut household = load_watchpower_appliances(app);
    edit(&mut household)?;
    save_watchpower_appliances(app, &household)?;
    Ok(household)
}

fn add_appliance(household: &mut Household, name: &str, spec: ApplianceSpec) -> Result<Device, String> {
    household.add_plain_appliance(name, spec)
}

#[tauri::command]
pub async fn get_watchpower_appliances(app: AppHandle) -> Result<Household, String> {
    Ok(load_watchpower_appliances(&app))
}

#[tauri::command]
pub async fn add_watchpower_appliance(app: AppHandle, name: String, appliance: ApplianceSpec) -> Result<Household, String> {
    edit_appliances(&app, |household| add_appliance(household, &name, appliance))
}

#[tauri::command]
pub async fn update_watchpower_appliance(app: AppHandle, device: Device) -> Result<Household, String> {
    edit_appliances(&app, |household| household.update_plain_appliance(&device))
}

#[tauri::command]
pub async fn remove_watchpower_appliance(app: AppHandle, id: String) -> Result<Household, String> {
    edit_appliances(&app, |household| household.remove(&id))
}

const WATCHPOWER_RECORD_EVERY: std::time::Duration = std::time::Duration::from_secs(5 * 60);

pub fn spawn_watchpower_recorder(app: AppHandle) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        loop {
            record_all_watchpower(&app).await;
            tokio::time::sleep(WATCHPOWER_RECORD_EVERY).await;
        }
    })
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
        Ok(devices) => without_hidden(devices, &load_hidden_watchpower(app)),
        Err(error) => {
            tracing::warn!("WatchPower solar record couldn't list inverters: {error}");
            return;
        }
    };
    for device in devices {
        match watchpower.reading(&device.sn, false).await {
            Ok(reading) => {
                history.record(app, &device.sn, &reading);
                remind_watchpower_loads(app, &device.sn, &reading).await;
            }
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

#[tauri::command]
pub async fn hide_watchpower_device(app: AppHandle, sn: String) -> Result<(), String> {
    let sn = sn.trim();
    if sn.is_empty() {
        return Err("Pick an inverter first.".into());
    }
    set_watchpower_hidden(&app, sn, true)
}

#[tauri::command]
pub async fn show_watchpower_device(app: AppHandle, sn: String) -> Result<(), String> {
    set_watchpower_hidden(&app, sn.trim(), false)
}

#[tauri::command]
pub async fn remove_watchpower_account(
    app: AppHandle,
    watchpower: State<'_, WatchPowerClient>,
    energy: State<'_, WatchPowerEnergy>,
) -> Result<WatchPowerAccount, String> {
    clear_watchpower_account(&app)?;
    watchpower.set_credentials(WatchPowerCredentials::default()).await;
    energy.forget_all().await;
    Ok(WatchPowerAccount { user: String::new(), has_password: false })
}

#[tauri::command]
pub async fn remove_solar_account(app: AppHandle, state: State<'_, InverterState>) -> Result<AppSettings, String> {
    let settings = clear_solar_account(&app)?;
    state
        .solar_client()
        .set_credentials(SolarCredentials {
            time_zone: settings.time_zone.clone(),
            ..SolarCredentials::default()
        })
        .await;
    Ok(settings)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn recorded(minute: u32, pv_w: Option<f64>, load_w: Option<f64>, discharge_w: f64, grid_on: bool) -> SolarPoint {
        SolarPoint {
            at: Local::now().date_naive().and_hms_opt(12, minute, 0).unwrap(),
            pv_w,
            load_w,
            grid_on: Some(grid_on),
            discharge_w: Some(discharge_w),
        }
    }

    #[test]
    fn a_charging_battery_does_not_make_the_house_bigger() {
        let measured = measured_from(&[recorded(0, Some(2000.0), Some(800.0), 0.0, true)]);
        assert_eq!(measured.len(), 1);
        assert_eq!(measured[0].watts, 2000.0);
        assert_eq!((measured[0].house_w, measured[0].battery_w, measured[0].grid_w), (Some(800.0), Some(0.0), Some(0.0)));
    }

    #[test]
    fn a_house_beyond_the_sun_is_split_into_battery_and_grid() {
        let measured = measured_from(&[recorded(0, Some(300.0), Some(1000.0), 500.0, true)]);
        assert_eq!(measured[0].watts, 300.0);
        assert_eq!((measured[0].house_w, measured[0].battery_w, measured[0].grid_w), (Some(1000.0), Some(500.0), Some(200.0)));
    }

    #[test]
    fn points_without_a_load_keep_the_panels_and_leave_the_split_empty() {
        let measured = measured_from(&[recorded(0, Some(900.0), None, 0.0, true), recorded(5, Some(1000.0), Some(400.0), 0.0, true)]);
        assert_eq!(measured.len(), 2);
        assert_eq!((measured[0].watts, measured[0].house_w, measured[0].grid_w), (900.0, None, None));
        assert_eq!((measured[1].watts, measured[1].house_w, measured[1].grid_w), (1000.0, Some(400.0), Some(0.0)));
    }

    #[test]
    fn points_without_panel_output_are_left_out() {
        assert!(measured_from(&[recorded(0, None, Some(400.0), 0.0, true)]).is_empty());
    }

    fn spec(watts: f64) -> ApplianceSpec {
        ApplianceSpec { watts, minutes: None }
    }

    fn inverter(sn: &str) -> WatchPowerDevice {
        WatchPowerDevice {
            pn: "pn".into(),
            sn: sn.into(),
            devcode: 0,
            devaddr: 0,
            alias: String::new(),
            status: 0,
            status_name: String::new(),
            energy_today_kwh: None,
            energy_total_kwh: None,
        }
    }

    #[test]
    fn hidden_inverters_are_left_out() {
        let devices = vec![inverter("A"), inverter("B")];
        let shown = without_hidden(devices.clone(), &["B".to_string()]);
        assert_eq!(shown, vec![inverter("A")]);
        assert_eq!(without_hidden(devices.clone(), &[]), devices);
    }

    #[test]
    fn appliances_follow_the_household_rules() {
        let mut list = Household::default();
        assert!(add_appliance(&mut list, "  ", spec(700.0)).is_err());
        assert!(add_appliance(&mut list, "Kettle", spec(2.0)).is_err());
        assert!(add_appliance(&mut list, "Kettle", spec(20_000.0)).is_err());
        let kettle = add_appliance(&mut list, " Kettle ", spec(1500.0)).unwrap();
        assert_eq!(kettle.name, "Kettle");
        assert!(add_appliance(&mut list, "kettle", spec(1500.0)).is_err());
        let iron = add_appliance(&mut list, "Iron", ApplianceSpec { watts: 1000.0, minutes: Some(20.0) }).unwrap();
        assert_ne!(iron.id, kettle.id);
        assert_eq!(list.devices.len(), 2);
        add_appliance(&mut list, "Water motor", spec(750.0)).unwrap();
        add_appliance(&mut list, "Geyser", spec(2000.0)).unwrap();
    }

    #[test]
    fn appliances_update_and_remove() {
        let mut list = Household::default();
        let kettle = add_appliance(&mut list, "Kettle", spec(1500.0)).unwrap();
        let iron = add_appliance(&mut list, "Iron", spec(1000.0)).unwrap();
        let mut changed = kettle.clone();
        changed.name = "Iron".into();
        assert!(list.update_plain_appliance(&changed).is_err());
        changed.name = "Big kettle".into();
        changed.spec = crate::household::DeviceSpec::Appliance(spec(5.0));
        assert!(list.update_plain_appliance(&changed).is_err());
        changed.spec = crate::household::DeviceSpec::Appliance(spec(2000.0));
        list.update_plain_appliance(&changed).unwrap();
        assert_eq!(list.devices[0].name, "Big kettle");
        list.remove(&iron.id).unwrap();
        assert!(list.remove(&iron.id).is_err());
        assert_eq!(list.devices.len(), 1);
    }

    #[test]
    fn stored_appliances_round_trip() {
        let mut list = Household::default();
        add_appliance(&mut list, "Kettle", ApplianceSpec { watts: 1500.0, minutes: Some(6.0) }).unwrap();
        let back: Household = serde_json::from_value(serde_json::json!(list)).unwrap();
        assert_eq!(back, list);
    }
}
