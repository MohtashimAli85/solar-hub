use std::sync::atomic::Ordering;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_store::StoreExt as _;

use crate::automation::AutomationState;
use crate::battery::manager::{disconnect_device, spawn_disconnect_watcher, spawn_reconnect_loop};
use crate::battery::BatteryState;
use crate::energy::watchpower::WatchPowerEnergy;
use crate::energy::EnergyState;
use crate::inverter::local::LocalLink;
use crate::inverter::sources::spawn_watchpower_recorder;
use crate::inverter::InverterState;
use crate::notifications::Notifier;
use crate::storage::{load_local_settings, load_phone_mirroring};
use crate::tuya::TuyaState;

const PHONE_STORE: &str = "phone.json";
const TIMER_RUNNING: &str = "A timer is running on this phone, and nothing would end it after switching. Stop it first, then try again.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PhoneMode {
    Mirroring,
    Direct,
    Standalone,
}

impl PhoneMode {
    pub fn load(app: &AppHandle) -> Self {
        let saved = app
            .store(PHONE_STORE)
            .ok()
            .and_then(|store| store.get("mode"))
            .and_then(|value| serde_json::from_value::<Self>(value).ok());
        saved.unwrap_or(match load_phone_mirroring(app) {
            Some(false) => Self::Direct,
            _ => Self::Mirroring,
        })
    }

    pub fn automation_paused(self) -> bool {
        self != Self::Standalone
    }

    fn save(self, app: &AppHandle) -> Result<(), String> {
        let store = app.store(PHONE_STORE).map_err(|error| error.to_string())?;
        store.set("mode", json!(self));
        store.save().map_err(|error| error.to_string())
    }
}

type Tasks = Mutex<Option<Vec<JoinHandle<()>>>>;

/// Mirroring runs none of these loops. Direct runs the ones that only read
/// devices (Bluetooth, inverter, WatchPower, energy). Standalone also runs the
/// ones that act on devices (resume, Tuya).
#[derive(Default)]
pub struct DeviceServices {
    reading: Tasks,
    acting: Tasks,
}

impl DeviceServices {
    pub fn start(&self, app: &AppHandle) {
        self.apply(app, PhoneMode::Standalone);
    }

    fn apply(&self, app: &AppHandle, mode: PhoneMode) {
        match mode {
            PhoneMode::Mirroring => {
                stop_tasks(&self.reading);
                self.stop_acting(app);
                app.state::<LocalLink>().stop();
            }
            PhoneMode::Direct => {
                self.start_reading(app);
                self.stop_acting(app);
            }
            PhoneMode::Standalone => {
                self.start_reading(app);
                self.start_acting(app);
            }
        }
    }

    fn start_reading(&self, app: &AppHandle) {
        let mut tasks = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        if tasks.is_some() {
            return;
        }
        let battery = app.state::<BatteryState>().inner().clone();
        let energy = app.state::<EnergyState>().inner().clone();
        let watchpower_energy = app.state::<WatchPowerEnergy>().inner().clone();
        let client = app.state::<InverterState>().solar_client();
        let link = app.state::<LocalLink>().inner().clone();
        link.configure(load_local_settings(app));
        *tasks = Some(vec![
            spawn_watchpower_recorder(app.clone()),
            crate::inverter::local::watch_grid(app.clone(), link),
            spawn_disconnect_watcher(battery, app.clone()),
            crate::energy::runner::spawn(energy, client, app.clone()),
            crate::energy::watchpower::spawn(watchpower_energy, app.clone()),
        ]);
    }

    fn stop_acting(&self, app: &AppHandle) {
        stop_tasks(&self.acting);
        crate::one_controller::release(app.state::<AutomationState>().inner());
    }

    fn start_acting(&self, app: &AppHandle) {
        let mut tasks = self.acting.lock().unwrap_or_else(PoisonError::into_inner);
        if tasks.is_some() {
            return;
        }
        let automation = app.state::<AutomationState>().inner().clone();
        let battery = app.state::<BatteryState>().inner().clone();
        let energy = app.state::<EnergyState>().inner().clone();
        let tuya = app.state::<TuyaState>().inner().clone();
        let notifier = app.state::<Notifier>().inner().clone();
        let client = app.state::<InverterState>().solar_client();
        let mut running = Vec::new();
        running.push(crate::one_controller::spawn(app.clone(), automation.clone()));
        running.push(crate::resume::spawn(app.clone(), automation.clone(), energy, battery, client));
        running.push(crate::tuya::runner::spawn(tuya, automation, Some(notifier), app.clone()));
        *tasks = Some(running);
    }
}

fn stop_tasks(slot: &Tasks) {
    let tasks = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
    for task in tasks.into_iter().flatten() {
        task.abort();
    }
}

async fn release_bms(battery: &BatteryState, app: &AppHandle) -> Result<(), String> {
    *battery.inner.reconnect_generation.lock().await += 1;
    *battery.inner.reconnecting.lock().await = false;
    if battery.inner.connected.lock().await.is_some() {
        disconnect_device(battery, app).await?;
    }
    Ok(())
}

#[tauri::command]
pub async fn set_phone_mode(
    app: AppHandle,
    mode: PhoneMode,
    automation: State<'_, AutomationState>,
    battery: State<'_, BatteryState>,
    services: State<'_, DeviceServices>,
) -> Result<(), String> {
    let acting = !automation.mirroring_mac.load(Ordering::SeqCst);
    if acting && mode.automation_paused() && automation.timer_live().await {
        return Err(TIMER_RUNNING.into());
    }
    if let Err(error) = mode.save(&app) {
        tracing::warn!("could not save the phone mode: {error}");
    }
    automation.mirroring_mac.store(mode.automation_paused(), Ordering::SeqCst);
    automation.phone_direct.store(mode == PhoneMode::Direct, Ordering::SeqCst);
    automation.wake.notify_one();
    services.apply(&app, mode);
    if mode == PhoneMode::Mirroring {
        release_bms(battery.inner(), &app).await?;
    } else if !battery.connection_status().await.connected {
        spawn_reconnect_loop(battery.inner().clone(), app.clone());
    }
    Ok(())
}
