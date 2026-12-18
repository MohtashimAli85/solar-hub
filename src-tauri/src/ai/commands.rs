use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, State};

use super::{is_keyless, AiProviderEntry, AiProviderInput};
use crate::automation::AutomationState;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiTestResult {
    pub ok: bool,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiModelsResult {
    pub ok: bool,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AiAutomationStatus {
    pub enabled: bool,
    pub providers: usize,
}

#[tauri::command]
pub async fn ai_providers_get(app: AppHandle, state: State<'_, AutomationState>) -> Result<Vec<AiProviderEntry>, String> {
    let entries = super::providers(&app)?;
    state.set_ai_providers(entries.len()).await;
    Ok(entries)
}

#[tauri::command]
pub async fn ai_providers_save(
    app: AppHandle,
    state: State<'_, AutomationState>,
    entries: Vec<AiProviderInput>,
) -> Result<Vec<AiProviderEntry>, String> {
    let saved = super::save_providers(&app, &entries)?;
    state.set_ai_providers(saved.len()).await;
    Ok(saved)
}

#[tauri::command]
pub async fn ai_providers_reorder(
    app: AppHandle,
    state: State<'_, AutomationState>,
    ids: Vec<String>,
) -> Result<Vec<AiProviderEntry>, String> {
    let reordered = super::reorder_providers(&app, &ids)?;
    state.set_ai_providers(reordered.len()).await;
    Ok(reordered)
}

#[tauri::command]
pub async fn ai_automation_status(state: State<'_, AutomationState>) -> Result<AiAutomationStatus, String> {
    Ok(AiAutomationStatus {
        enabled: state.config().await.enabled && state.ai_configured(),
        providers: state.ai_provider_count(),
    })
}

fn entry_json(app: &AppHandle, entry: &AiProviderInput) -> Result<serde_json::Value, String> {
    let checked = super::check_input(entry)?;
    let key = super::key_for_test(app, entry)?;
    if key.is_none() && !is_keyless(&checked.provider) {
        return Err("Add an API key first".into());
    }
    Ok(json!({
        "provider": checked.provider,
        "model": checked.model,
        "apiKey": key,
        "baseUrl": checked.base_url,
    }))
}

#[tauri::command]
pub async fn ai_provider_test(app: AppHandle, entry: AiProviderInput) -> Result<AiTestResult, String> {
    let payload = match entry_json(&app, &entry) {
        Ok(value) => value,
        Err(message) => return Ok(AiTestResult { ok: false, message }),
    };
    let (ok, message) = crate::ai::llm::test_provider(&payload)
        .await
        .unwrap_or_else(|message| (false, message));
    Ok(AiTestResult { ok, message })
}

#[tauri::command]
pub async fn ai_provider_models(app: AppHandle, entry: AiProviderInput) -> Result<AiModelsResult, String> {
    let payload = match entry_json(&app, &entry) {
        Ok(value) => value,
        Err(message) => return Ok(AiModelsResult { ok: false, models: Vec::new(), message }),
    };
    match crate::ai::llm::list_models_for_entry(&payload).await {
        Ok(models) => {
            let message = if models.is_empty() {
                "The provider lists no models.".to_string()
            } else {
                format!("{} models found", models.len())
            };
            Ok(AiModelsResult { ok: true, models, message })
        }
        Err(message) => Ok(AiModelsResult { ok: false, models: Vec::new(), message }),
    }
}
