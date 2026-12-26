use std::sync::Mutex;

use serde::Deserialize;
use tauri::{AppHandle, Manager, State};

use crate::automation::config::BatterySource;
use crate::automation::AutomationState;
use crate::battery::commands::apply_battery_change;
use crate::battery::BatteryState;
use crate::inverter::client::SolarCredentials;
use crate::household::BatterySpec;
use crate::inverter::watchpower::{WatchPowerClient, WatchPowerCredentials};
use crate::inverter::InverterState;
use crate::storage::{
    load_saved_ble_device, save_app_settings, save_saved_ble_device, save_solar_password, save_watchpower_password,
    save_watchpower_user, update_household, AppSettings, SavedBleDevice,
};

/// The running app, for the alert service, which calls in from its own thread.
static APP: Mutex<Option<AppHandle>> = Mutex::new(None);

pub fn remember_app(app: &AppHandle) {
    *APP.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(app.clone());
}

#[tauri::command]
pub async fn find_mac(preferred: Option<String>) -> Result<Option<String>, String> {
    Ok(crate::remote::discover::first(preferred).await?.map(|computer| computer.base))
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

fn running_app() -> Option<AppHandle> {
    APP.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

/// The alarm's tick: the engine's own timers stand still while the phone sleeps.
#[no_mangle]
pub extern "system" fn Java_com_mohtashimali_solarhub_SolarWatchService_wakeAutomation<'local>(
    _env: jni::EnvUnowned<'local>,
    _service: jni::objects::JObject<'local>,
) {
    let Some(app) = running_app() else { return };
    if let Some(automation) = app.try_state::<AutomationState>() {
        automation.wake.notify_one();
        automation.controller_check.notify_one();
    }
}

/// The open questions as a JSON list of `phone_questions::Shown`, or an empty
/// string before the app is up.
#[no_mangle]
pub extern "system" fn Java_com_mohtashimali_solarhub_SolarWatchService_openQuestions<'local>(
    mut env: jni::EnvUnowned<'local>,
    _service: jni::objects::JObject<'local>,
) -> jni::objects::JString<'local> {
    env.with_env(|env| -> jni::errors::Result<_> {
        let json = match running_app() {
            Some(app) => {
                let questions = tauri::async_runtime::block_on(crate::phone_questions::open_questions(&app));
                serde_json::to_string(&questions).unwrap_or_default()
            }
            None => String::new(),
        };
        env.new_string(json)
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_com_mohtashimali_solarhub_AnswerReceiver_answerQuestion<'local>(
    _env: jni::EnvUnowned<'local>,
    _receiver: jni::objects::JObject<'local>,
    id: jni::sys::jlong,
    choice: jni::sys::jint,
) {
    let Some(app) = running_app() else { return };
    let (Ok(id), Ok(choice)) = (u64::try_from(id), usize::try_from(choice)) else { return };
    if !tauri::async_runtime::block_on(crate::phone_questions::answer(&app, id, choice)) {
        tracing::info!("loads: a notification answer came too late and was ignored");
    }
}
