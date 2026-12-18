use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use futures_util::StreamExt as _;
use serde::Deserialize;
use tauri::{AppHandle, State};

use crate::automation::config::BatterySource;
use crate::automation::AutomationState;
use crate::battery::commands::apply_battery_change;
use crate::battery::manager::{disconnect_device, spawn_reconnect_loop};
use crate::battery::BatteryState;
use crate::energy::watchpower::WatchPowerEnergy;
use crate::energy::{self, EnergyState};
use crate::inverter::client::SolarCredentials;
use crate::inverter::sources::spawn_watchpower_recorder;
use crate::household::BatterySpec;
use crate::inverter::watchpower::{WatchPowerClient, WatchPowerCredentials};
use crate::inverter::InverterState;
use crate::storage::{
    load_saved_ble_device, save_app_settings, save_saved_ble_device, save_solar_password, save_watchpower_password,
    save_watchpower_user, update_household, AppSettings, SavedBleDevice,
};

const MAC_PORT: u16 = 8787;

static LOCAL_SERVICES_STARTED: AtomicBool = AtomicBool::new(false);

/// The running app, for the alert service, which calls in from its own thread.
static APP: Mutex<Option<AppHandle>> = Mutex::new(None);

pub fn remember_app(app: &AppHandle) {
    *APP.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(app.clone());
}

fn wifi_ip() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.168.0.1:9").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if ip.is_private() => Some(ip),
        _ => None,
    }
}

async fn is_solar_hub(client: &reqwest::Client, base: &str) -> bool {
    let Ok(response) = client.get(format!("{base}/api/session")).send().await else {
        return false;
    };
    match response.status().as_u16() {
        200 => true,
        401 => response.text().await.is_ok_and(|body| body.contains("not paired")),
        _ => false,
    }
}

#[tauri::command]
pub async fn find_mac(preferred: Option<String>) -> Result<Option<String>, String> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_millis(700))
        .timeout(Duration::from_millis(2000))
        .build()
        .map_err(|error| error.to_string())?;

    if let Some(base) = preferred.filter(|base| !base.is_empty()) {
        if is_solar_hub(&client, &base).await {
            return Ok(Some(base));
        }
    }

    let Some(ip) = wifi_ip() else {
        return Ok(None);
    };
    let [a, b, c, own] = ip.octets();
    let candidates: Vec<String> = (1..=254u8)
        .filter(|host| *host != own)
        .map(|host| format!("http://{a}.{b}.{c}.{host}:{MAC_PORT}"))
        .collect();
    let mut probes = futures_util::stream::iter(candidates)
        .map(|base| {
            let client = client.clone();
            async move { is_solar_hub(&client, &base).await.then_some(base) }
        })
        .buffer_unordered(64);
    while let Some(result) = probes.next().await {
        if result.is_some() {
            return Ok(result);
        }
    }
    Ok(None)
}

#[derive(Deserialize)]
pub struct PhoneSetup {
    settings: AppSettings,
    password: String,
    #[serde(default)]
    watchpower_user: String,
    #[serde(default)]
    watchpower_password: String,
    bms_name: Option<String>,
    #[serde(default)]
    battery: Option<BatterySpec>,
}

#[tauri::command]
pub async fn import_mac_setup(
    app: AppHandle,
    inverter: State<'_, InverterState>,
    watchpower: State<'_, WatchPowerClient>,
    automation: State<'_, AutomationState>,
    battery: State<'_, BatteryState>,
    setup: PhoneSetup,
) -> Result<(), String> {
    save_app_settings(&app, &setup.settings)?;
    if !setup.password.is_empty() {
        save_solar_password(&setup.password)?;
    }
    save_watchpower_user(&app, &setup.watchpower_user)?;
    save_watchpower_password(&setup.watchpower_password)?;
    watchpower
        .set_credentials(WatchPowerCredentials {
            user: setup.watchpower_user,
            password: setup.watchpower_password,
        })
        .await;
    inverter
        .solar_client()
        .set_credentials(SolarCredentials {
            user_id: setup.settings.user_id.clone(),
            password: setup.password,
            station_id: setup.settings.station_id.clone(),
            device_id: setup.settings.device_id.clone(),
            time_zone: setup.settings.time_zone.clone(),
        })
        .await;

    let has_bms = setup.bms_name.is_some();
    if let Some(name) = setup.bms_name {
        let known = load_saved_ble_device(&app).is_some_and(|device| device.name == name);
        if !known {
            save_saved_ble_device(&app, &SavedBleDevice { id: String::new(), name })?;
        }
    }
    let from_mac = setup.battery;
    let (household, (old, new)) = update_household(&app, |household| {
        let current = household.battery();
        let mut next = match from_mac {
            Some(chosen) => chosen,
            None if has_bms && current.source == BatterySource::Unset => {
                BatterySpec { source: BatterySource::Ble, ..current.clone() }
            }
            None => return Ok((current.source, current.source)),
        };
        next.clamp();
        let sources = (current.source, next.source);
        household.set_battery(next);
        Ok(sources)
    })?;
    apply_battery_change(&app, battery.inner(), automation.inner(), &household, old, new).await
}

#[tauri::command]
pub fn start_local_services(
    app: AppHandle,
    inverter: State<'_, InverterState>,
    energy: State<'_, EnergyState>,
    watchpower_energy: State<'_, WatchPowerEnergy>,
) {
    if LOCAL_SERVICES_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    spawn_watchpower_recorder(app.clone());
    energy::runner::spawn(energy.inner().clone(), inverter.solar_client(), app.clone());
    energy::watchpower::spawn(watchpower_energy.inner().clone(), app);
}

#[tauri::command]
pub async fn set_direct_mode(app: AppHandle, battery: State<'_, BatteryState>, on: bool) -> Result<(), String> {
    if on {
        if !battery.connection_status().await.connected {
            spawn_reconnect_loop(battery.inner().clone(), app);
        }
        return Ok(());
    }
    *battery.inner.reconnect_generation.lock().await += 1;
    *battery.inner.reconnecting.lock().await = false;
    if battery.inner.connected.lock().await.is_some() {
        disconnect_device(&battery, &app).await?;
    }
    Ok(())
}

#[no_mangle]
pub extern "system" fn Java_com_mohtashimali_solarhub_MainActivity_initBluetooth<'local>(
    mut env: jni::EnvUnowned<'local>,
    _activity: jni::objects::JObject<'local>,
) {
    let outcome = env.with_env(|env| -> jni::errors::Result<()> {
        if let Err(error) = btleplug::platform::init(env) {
            tracing::warn!("Bluetooth could not start: {error}");
        }
        Ok(())
    });
    let _ = outcome;
}

/// Called by `SolarWatchService` every few minutes, off the main thread. Returns
/// a `phone_alerts::Check` as JSON, or an empty string before the app is up.
#[no_mangle]
pub extern "system" fn Java_com_mohtashimali_solarhub_SolarWatchService_checkAlerts<'local>(
    mut env: jni::EnvUnowned<'local>,
    _service: jni::objects::JObject<'local>,
) -> jni::objects::JString<'local> {
    env.with_env(|env| -> jni::errors::Result<_> {
        let app = APP.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
        let json = match app {
            Some(app) => {
                let check = tauri::async_runtime::block_on(crate::phone_alerts::check(&app));
                serde_json::to_string(&check).unwrap_or_default()
            }
            None => String::new(),
        };
        env.new_string(json)
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

/// Called by `SolarWatchService` every few seconds. Returns the waiting
/// switch alerts (tank full, motor off...) as a JSON array, so they don't wait
/// for the slower inverter check.
#[no_mangle]
pub extern "system" fn Java_com_mohtashimali_solarhub_SolarWatchService_takeSwitchAlerts<'local>(
    mut env: jni::EnvUnowned<'local>,
    _service: jni::objects::JObject<'local>,
) -> jni::objects::JString<'local> {
    env.with_env(|env| -> jni::errors::Result<_> {
        let app = APP.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
        let json = match app {
            Some(app) => serde_json::to_string(&crate::phone_alerts::tuya_alerts(&app)).unwrap_or_default(),
            None => String::new(),
        };
        env.new_string(json)
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}
