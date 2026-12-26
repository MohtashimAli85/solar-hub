use std::time::Duration;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use super::manager::{connect_device, disconnect_device, reconnect_saved, scan_devices, spawn_reconnect_loop};
use super::reading::{BatteryReading, InverterInput};
use super::types::BatterySnapshot;
use super::BatteryState;
use crate::automation::config::{clamp_capacity_ah, clamp_nominal_v, AutomationConfig, BatterySource};
use crate::automation::AutomationState;
use crate::household::{BatterySpec, Household};
use crate::inverter::InverterState;
use crate::storage::{
    forget_saved_ble_device, load_household, load_saved_ble_device, save_saved_ble_device, update_household, SavedBleDevice,
};

const TEST_FRAME_WAIT: Duration = Duration::from_secs(10);
const TEST_FRAME_POLL: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BatterySetup {
    pub source: BatterySource,
    pub capacity_ah: Option<f64>,
    pub nominal_v: f64,
    pub ble_device: Option<SavedBleDevice>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BatterySetupInput {
    pub source: BatterySource,
    #[serde(default)]
    pub capacity_ah: Option<f64>,
    #[serde(default)]
    pub nominal_v: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SourceTest {
    pub ok: bool,
    pub soc: Option<f64>,
    pub volts: Option<f64>,
    pub current_a: Option<f64>,
    pub has_current: bool,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceChange {
    pub disconnect_ble: bool,
    pub reconnect_ble: bool,
    pub reset_estimates: bool,
}

pub fn source_change(old: BatterySource, new: BatterySource, has_saved_device: bool) -> SourceChange {
    let changed = old != new;
    SourceChange {
        disconnect_ble: changed,
        reconnect_ble: changed && new == BatterySource::Ble && has_saved_device,
        reset_estimates: changed,
    }
}

pub fn setup_view(spec: &BatterySpec, saved: Option<SavedBleDevice>) -> BatterySetup {
    BatterySetup {
        source: spec.source,
        capacity_ah: (spec.source != BatterySource::Unset).then_some(spec.capacity_ah),
        nominal_v: spec.nominal_v,
        ble_device: saved.filter(SavedBleDevice::is_set),
    }
}

pub fn apply_setup(current: &BatterySpec, input: &BatterySetupInput) -> BatterySpec {
    BatterySpec {
        source: input.source,
        capacity_ah: clamp_capacity_ah(input.capacity_ah.unwrap_or(current.capacity_ah)),
        nominal_v: clamp_nominal_v(input.nominal_v.unwrap_or(current.nominal_v)),
    }
}

fn failed(message: impl Into<String>) -> SourceTest {
    SourceTest { ok: false, soc: None, volts: None, current_a: None, has_current: false, message: message.into() }
}

pub fn describe_test(source: BatterySource, reading: &BatteryReading) -> SourceTest {
    let (Some(soc), true) = (reading.soc, source.reads_battery()) else {
        return match source {
            BatterySource::Ble => failed("The Bluetooth battery connected but sent no reading."),
            BatterySource::Inverter => failed("The inverter answered but reports no battery percent."),
            BatterySource::Unset | BatterySource::None => SourceTest {
                ok: true,
                soc: None,
                volts: None,
                current_a: None,
                has_current: false,
                message: "No battery will be read.".into(),
            },
        };
    };
    let volts = reading.volts.map_or(String::new(), |volts| format!(" at {volts:.1} V"));
    let origin = if source == BatterySource::Ble { "The Bluetooth battery reads" } else { "The inverter reports" };
    let current = if reading.has_current { "" } else { ", with no battery current" };
    SourceTest {
        ok: true,
        soc: Some(soc),
        volts: reading.volts,
        current_a: reading.current_a,
        has_current: reading.has_current,
        message: format!("{origin} {soc:.0}%{volts}{current}."),
    }
}

async fn effective_config(app: &AppHandle) -> AutomationConfig {
    load_household(app).apply(AutomationConfig::default())
}

#[tauri::command]
pub async fn get_battery_reading(app: AppHandle, state: State<'_, BatteryState>) -> Result<Option<BatteryReading>, String> {
    Ok(Some(state.current_reading(&app).await))
}

#[tauri::command]
pub async fn get_battery_setup(app: AppHandle) -> Result<BatterySetup, String> {
    Ok(setup_view(&load_household(&app).battery(), load_saved_ble_device(&app)))
}

pub async fn apply_battery_change(
    app: &AppHandle,
    state: &BatteryState,
    automation: &AutomationState,
    household: &Household,
    old: BatterySource,
    new: BatterySource,
) -> Result<(), String> {
    let saved = load_saved_ble_device(app);
    let change = source_change(old, new, saved.as_ref().is_some_and(SavedBleDevice::is_set));
    if change.reset_estimates {
        automation.battery_source_changed();
    }
    automation.apply_config(app, household.apply(automation.saved_config().await)).await?;
    if change.disconnect_ble {
        let _op_lock = state.inner.op_lock.lock().await;
        disconnect_device(state, app).await?;
        state.forget_bms_data().await;
    }
    if change.reconnect_ble {
        spawn_reconnect_loop(state.clone(), app.clone());
    }
    state.publish_reading(app).await;
    Ok(())
}

#[tauri::command]
pub async fn set_battery_setup(
    app: AppHandle,
    state: State<'_, BatteryState>,
    automation: State<'_, AutomationState>,
    setup: BatterySetupInput,
) -> Result<BatterySetup, String> {
    let (household, (old, new)) = update_household(&app, |household| {
        let current = household.battery();
        let next = apply_setup(&current, &setup);
        let sources = (current.source, next.source);
        household.set_battery(next);
        Ok(sources)
    })?;
    let saved = load_saved_ble_device(&app);
    apply_battery_change(&app, state.inner(), automation.inner(), &household, old, new).await?;
    Ok(setup_view(&household.battery(), saved))
}

async fn read_one_ble_frame(app: &AppHandle, state: &BatteryState) -> Result<(), String> {
    match load_saved_ble_device(app) {
        Some(device) if device.is_set() => {}
        _ => return Err("No Bluetooth battery is saved yet. Pick one first.".into()),
    }
    {
        let _op_lock = state.inner.op_lock.lock().await;
        if !state.connection_status().await.connected {
            *state.inner.latest.lock().await = None;
            *state.inner.latest_basic.lock().await = None;
        }
        reconnect_saved(state, app).await?;
    }
    let started = std::time::Instant::now();
    while started.elapsed() < TEST_FRAME_WAIT {
        if state.inner.latest.lock().await.is_some() {
            return Ok(());
        }
        tokio::time::sleep(TEST_FRAME_POLL).await;
    }
    Err("Connected, but the battery sent nothing within 10 seconds.".into())
}

#[tauri::command]
pub async fn test_battery_source(
    app: AppHandle,
    state: State<'_, BatteryState>,
    inverter: State<'_, InverterState>,
    source: BatterySource,
) -> Result<SourceTest, String> {
    let config = effective_config(&app).await;
    let now = Utc::now();
    match source {
        BatterySource::Unset | BatterySource::None => {
            Ok(describe_test(source, &state.resolve_reading(source, &config, now).await))
        }
        BatterySource::Ble => {
            let outcome = read_one_ble_frame(&app, &state).await;
            let result = match outcome {
                Ok(()) => describe_test(source, &state.resolve_reading(source, &config, Utc::now()).await),
                Err(message) => failed(message),
            };
            if config.battery_source != BatterySource::Ble {
                let _op_lock = state.inner.op_lock.lock().await;
                disconnect_device(&state, &app).await?;
            }
            Ok(result)
        }
        BatterySource::Inverter => match inverter.solar_client().read_inverter_snapshot(None).await {
            Ok(snapshot) => {
                state.record_inverter_snapshot(&snapshot, None).await;
                let input = InverterInput { snapshot: &snapshot, captured_at: Utc::now(), online: None };
                let reading = super::reading::resolve(source, None, Some(&input), &config, Utc::now());
                state.publish_reading(&app).await;
                Ok(describe_test(source, &reading))
            }
            Err(error) => Ok(failed(error.to_string())),
        },
    }
}

#[tauri::command]
pub async fn scan_bms_devices(
    state: State<'_, BatteryState>,
) -> Result<Vec<crate::battery::types::DiscoveredDevice>, String> {
    let _op_lock = state.inner.op_lock.lock().await;
    scan_devices(&state).await
}

#[tauri::command]
pub async fn get_saved_bms_device(app: AppHandle) -> Result<Option<SavedBleDevice>, String> {
    Ok(load_saved_ble_device(&app))
}

#[tauri::command]
pub async fn set_saved_bms_device(
    app: AppHandle,
    device_id: String,
    device_name: String,
) -> Result<(), String> {
    save_saved_ble_device(
        &app,
        &SavedBleDevice {
            id: device_id,
            name: device_name,
        },
    )
}

#[tauri::command]
pub async fn get_battery_state(
    state: State<'_, BatteryState>,
) -> Result<Option<BatterySnapshot>, String> {
    Ok(state.latest_snapshot().await)
}

#[tauri::command]
pub async fn get_battery_connection(
    state: State<'_, BatteryState>,
) -> Result<crate::battery::types::ConnectionStatus, String> {
    Ok(state.connection_status().await)
}

#[tauri::command]
pub async fn connect_bms_device(
    app: AppHandle,
    state: State<'_, BatteryState>,
    device_id: String,
) -> Result<(), String> {
    let _op_lock = state.inner.op_lock.lock().await;
    connect_device(&state, &app, &device_id).await
}

#[tauri::command]
pub async fn disconnect_bms_device(
    app: AppHandle,
    state: State<'_, BatteryState>,
) -> Result<(), String> {
    disconnect_device(&state, &app).await
}

#[tauri::command]
pub async fn reconnect_saved_bms(
    app: AppHandle,
    state: State<'_, BatteryState>,
) -> Result<(), String> {
    let _op_lock = state.inner.op_lock.lock().await;
    reconnect_saved(&state, &app).await
}

#[tauri::command]
pub async fn forget_saved_bms(app: AppHandle, state: State<'_, BatteryState>) -> Result<(), String> {
    let _op_lock = state.inner.op_lock.lock().await;
    disconnect_device(&state, &app).await?;
    forget_saved_ble_device(&app)?;
    *state.inner.meta.lock().await = Default::default();
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::battery::reading::{Freshness, ReadingKind};

    fn spec(source: BatterySource) -> BatterySpec {
        BatterySpec { capacity_ah: 120.0, source, nominal_v: 25.6 }
    }

    #[test]
    fn changing_the_source_disconnects_resets_and_reconnects_only_for_bluetooth() {
        use BatterySource::*;
        let change = source_change(Ble, Inverter, true);
        assert_eq!((change.disconnect_ble, change.reconnect_ble, change.reset_estimates), (true, false, true));
        let change = source_change(Inverter, Ble, true);
        assert_eq!((change.disconnect_ble, change.reconnect_ble, change.reset_estimates), (true, true, true));
        let change = source_change(Unset, Ble, false);
        assert_eq!((change.disconnect_ble, change.reconnect_ble), (true, false));
        let change = source_change(Ble, None, true);
        assert_eq!((change.disconnect_ble, change.reconnect_ble), (true, false));
        let same = source_change(Ble, Ble, true);
        assert_eq!((same.disconnect_ble, same.reconnect_ble, same.reset_estimates), (false, false, false));
    }

    #[test]
    fn the_estimate_reset_hook_counts_source_changes() {
        let dir = std::env::temp_dir().join("solar-hub-battery-source-test");
        let state = AutomationState::new(
            AutomationConfig::default(),
            crate::automation::history::HistoryStore::new(dir),
            crate::automation::SavedDays::default(),
        );
        let before = state.battery_source_generation();
        state.battery_source_changed();
        state.battery_source_changed();
        assert_eq!(state.battery_source_generation(), before + 2);
    }

    #[test]
    fn saving_keeps_unsent_values_and_clamps_the_rest() {
        let current = spec(BatterySource::Ble);
        let kept = apply_setup(&current, &BatterySetupInput { source: BatterySource::Inverter, capacity_ah: None, nominal_v: None });
        assert_eq!(kept, spec(BatterySource::Inverter));
        let wild = apply_setup(
            &current,
            &BatterySetupInput { source: BatterySource::None, capacity_ah: Some(1e9), nominal_v: Some(0.0) },
        );
        assert_eq!((wild.capacity_ah, wild.nominal_v, wild.source), (10_000.0, 5.0, BatterySource::None));
    }

    #[test]
    fn the_setup_json_has_the_contract_shape() {
        let saved = SavedBleDevice { id: "abc".into(), name: "JBD".into() };
        let json = serde_json::to_value(setup_view(&spec(BatterySource::Ble), Some(saved))).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "source": "ble", "capacity_ah": 120.0, "nominal_v": 25.6, "ble_device": { "id": "abc", "name": "JBD" } })
        );
        let fresh = serde_json::to_value(setup_view(&BatterySpec::default(), Some(SavedBleDevice { id: String::new(), name: String::new() }))).unwrap();
        assert_eq!(
            fresh,
            serde_json::json!({ "source": "unset", "capacity_ah": null, "nominal_v": 25.6, "ble_device": null })
        );
    }

    #[test]
    fn the_setup_input_reads_the_contract_args() {
        let args = serde_json::json!({ "setup": { "source": "inverter", "capacity_ah": null, "nominal_v": 51.2 } });
        let input: BatterySetupInput = serde_json::from_value(args["setup"].clone()).unwrap();
        assert_eq!((input.source, input.capacity_ah, input.nominal_v), (BatterySource::Inverter, None, Some(51.2)));
        assert!(serde_json::from_value::<BatterySource>(serde_json::json!("ble")).is_ok());
    }

    #[test]
    fn the_source_test_json_has_the_contract_shape() {
        let reading = BatteryReading {
            kind: ReadingKind::Inverter,
            soc: Some(64.0),
            volts: Some(25.94),
            current_a: None,
            remaining_ah: None,
            rated_ah: None,
            captured_at: None,
            freshness: Freshness::Live,
            has_current: false,
            fast_sampling: false,
            detail: None,
        };
        let test = describe_test(BatterySource::Inverter, &reading);
        let json = serde_json::to_value(&test).unwrap();
        let mut keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["current_a", "has_current", "message", "ok", "soc", "volts"]);
        assert_eq!(json["ok"], true);
        assert_eq!(json["soc"], 64.0);
        assert!(json["current_a"].is_null());
        assert_eq!(test.message, "The inverter reports 64% at 25.9 V, with no battery current.");
    }

    #[test]
    fn a_source_with_no_percent_fails_its_test_and_no_source_passes() {
        let empty = BatteryReading::empty(ReadingKind::Inverter, Freshness::Unavailable);
        assert!(!describe_test(BatterySource::Inverter, &empty).ok);
        assert!(!describe_test(BatterySource::Ble, &empty).ok);
        let none = describe_test(BatterySource::None, &BatteryReading::empty(ReadingKind::None, Freshness::Unavailable));
        assert!(none.ok && none.soc.is_none());
    }
}
