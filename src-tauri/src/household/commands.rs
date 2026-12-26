use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use super::{ApplianceSpec, Device, DeviceKind, Household};
use crate::automation::config::AutomationConfig;
use crate::automation::loads::Appliance;
use crate::automation::AutomationState;
use crate::storage::{load_household, replace_household, update_household, PRODUCTION_IDENTIFIER};

#[derive(Debug, Clone, Serialize)]
pub struct HouseholdView {
    pub devices: Vec<Device>,
    /// A dev build with no loads yet can copy them from the installed app.
    pub can_copy_from_production: bool,
}

fn production_automation_file(app: &AppHandle) -> Option<std::path::PathBuf> {
    if app.config().identifier == PRODUCTION_IDENTIFIER {
        return None;
    }
    let path = app.path().app_data_dir().ok()?.parent()?.join(PRODUCTION_IDENTIFIER).join("automation.json");
    path.is_file().then_some(path)
}

fn view(app: &AppHandle, household: Household) -> HouseholdView {
    let can_copy_from_production = !household.has_loads() && production_automation_file(app).is_some();
    HouseholdView { devices: household.devices, can_copy_from_production }
}

/// Hands the changed list to the running automation.
async fn refresh(app: &AppHandle, state: &AutomationState, household: &Household) -> Result<(), String> {
    state.apply_config(app, household.apply(state.saved_config().await)).await?;
    let appliances = household.appliances();
    *state.appliances.lock().await = appliances.clone();
    state.set_status(|status| status.loads.appliances = appliances).await;
    state.loads_touched();
    Ok(())
}

#[tauri::command]
pub async fn get_household(app: AppHandle) -> Result<HouseholdView, String> {
    Ok(view(&app, load_household(&app)))
}

#[tauri::command]
pub async fn add_device(
    app: AppHandle,
    state: State<'_, AutomationState>,
    kind: DeviceKind,
    name: String,
    appliance: Option<ApplianceSpec>,
) -> Result<HouseholdView, String> {
    let (household, _) = update_household(&app, |household| household.add(kind, &name, appliance))?;
    refresh(&app, &state, &household).await?;
    Ok(view(&app, household))
}

#[tauri::command]
pub async fn update_device(app: AppHandle, state: State<'_, AutomationState>, device: Device) -> Result<HouseholdView, String> {
    let (household, ()) = update_household(&app, |household| household.update(&device))?;
    refresh(&app, &state, &household).await?;
    Ok(view(&app, household))
}

#[tauri::command]
pub async fn remove_device(app: AppHandle, state: State<'_, AutomationState>, id: String) -> Result<HouseholdView, String> {
    let (household, _) = update_household(&app, |household| household.remove(&id))?;
    refresh(&app, &state, &household).await?;
    Ok(view(&app, household))
}

/// Reads the installed Solar Hub's saved settings (never writes them) and
/// makes this app's device list from them.
#[tauri::command]
pub async fn copy_production_devices(app: AppHandle, state: State<'_, AutomationState>) -> Result<HouseholdView, String> {
    let path = production_automation_file(&app).ok_or("Couldn't find the installed Solar Hub's settings.")?;
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).map_err(|error| error.to_string())?)
        .map_err(|error| format!("Couldn't read the installed Solar Hub's settings: {error}"))?;
    let config: AutomationConfig = saved
        .get("config")
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .ok_or("The installed Solar Hub has no saved automation settings.")?;
    let appliances: Vec<Appliance> =
        saved.get("appliances").cloned().and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default();
    if load_household(&app).has_loads() {
        return Err("This app already has loads; remove them first.".into());
    }
    let household = Household::seed(&config, &appliances, true);
    replace_household(&app, &household)?;
    refresh(&app, &state, &household).await?;
    Ok(view(&app, household))
}
