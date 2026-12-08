use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, State};

use super::{is_keyless, AiProviderEntry, AiProviderInput};
use crate::automation::agent::{run_tool, AgentError};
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

fn tool_payload(app: &AppHandle, entry: &AiProviderInput) -> Result<Vec<u8>, String> {
    let checked = super::check_input(entry)?;
    let key = super::key_for_test(app, entry)?;
    if key.is_none() && !is_keyless(&checked.provider) {
        return Err("Add an API key first".into());
    }
    serde_json::to_vec(&json!({
        "provider": checked.provider,
        "model": checked.model,
        "apiKey": key,
        "baseUrl": checked.base_url,
    }))
    .map_err(|error| error.to_string())
}

fn parse_output<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    let text = String::from_utf8_lossy(bytes);
    serde_json::from_str(text.trim())
        .ok()
        .or_else(|| text.lines().rev().find(|line| !line.trim().is_empty()).and_then(|line| serde_json::from_str(line.trim()).ok()))
}

async fn run_entry<T: serde::de::DeserializeOwned>(app: &AppHandle, script: &str, entry: &AiProviderInput) -> Result<T, String> {
    let payload = tool_payload(app, entry)?;
    let node_path = crate::storage::load_app_settings(app).node_path;
    match run_tool(script, &payload, &node_path).await {
        Ok(bytes) => parse_output(&bytes).ok_or_else(|| "The AI helper's answer wasn't valid".to_string()),
        Err(AgentError::NodeNotFound) => Err(crate::automation::agent::NODE_MISSING.to_string()),
        Err(error) => Err(error.user_reason()),
    }
}

#[tauri::command]
pub async fn ai_provider_test(app: AppHandle, entry: AiProviderInput) -> Result<AiTestResult, String> {
    Ok(run_entry(&app, "test.js", &entry).await.unwrap_or_else(|message| AiTestResult { ok: false, message }))
}

#[tauri::command]
pub async fn ai_provider_models(app: AppHandle, entry: AiProviderInput) -> Result<AiModelsResult, String> {
    Ok(run_entry(&app, "models.js", &entry)
        .await
        .unwrap_or_else(|message| AiModelsResult { ok: false, models: Vec::new(), message }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helpers_answer_is_read_even_with_noise_before_it() {
        let ok: AiTestResult = parse_output(b"warning\n{\"ok\":true,\"message\":\"Works\"}\n").unwrap();
        assert!(ok.ok && ok.message == "Works");
        let models: AiModelsResult = parse_output(b"{\"ok\":true,\"models\":[\"a\",\"b\"]}").unwrap();
        assert_eq!(models.models, vec!["a", "b"]);
        assert!(parse_output::<AiTestResult>(b"not json").is_none());
    }
}
