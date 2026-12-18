use serde_json::Value;

use crate::automation::agent::AgentError;

use super::providers::{base_url, Target};

fn headers_for(provider: &str, api_key: Option<&str>) -> Vec<(&'static str, String)> {
    match provider {
        "gemini" => api_key
            .map(|key| vec![("x-goog-api-key", key.to_string())])
            .unwrap_or_default(),
        "anthropic" => {
            let mut out = vec![("anthropic-version", "2023-06-01".to_string())];
            if let Some(key) = api_key {
                out.push(("x-api-key", key.to_string()));
            }
            out
        }
        _ => api_key
            .map(|key| vec![("Authorization", format!("Bearer {key}"))])
            .unwrap_or_default(),
    }
}

fn url_for(target: &Target) -> String {
    let root = base_url(target).trim_end_matches('/').to_string();
    match target.provider.as_str() {
        "gemini" => format!("{root}/models?pageSize=1000"),
        "anthropic" => format!("{root}/models?limit=1000"),
        _ => format!("{root}/models"),
    }
}

fn not_chat(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        "embed", "whisper", "tts", "dall-e", "moderation", "image", "transcribe", "realtime", "audio", "rerank",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn names_from(provider: &str, body: &Value) -> Vec<String> {
    if provider == "gemini" {
        return body
            .get("models")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|model| {
                model
                    .get("supportedGenerationMethods")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .any(|method| method.as_str() == Some("generateContent"))
            })
            .filter_map(|model| model.get("name").and_then(Value::as_str))
            .map(|name| name.strip_prefix("models/").unwrap_or(name).to_string())
            .collect();
    }
    let items = body
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| body.get("models").and_then(Value::as_array))
        .cloned()
        .unwrap_or_default();
    let names = items
        .iter()
        .filter_map(|model| {
            model
                .get("id")
                .or_else(|| model.get("name"))
                .or_else(|| model.get("model"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect::<Vec<_>>();
    if provider == "openai" {
        names.into_iter().filter(|name| !not_chat(name)).collect()
    } else {
        names
    }
}

pub async fn list_models(target: &Target) -> Result<Vec<String>, AgentError> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    let mut req = client.get(url_for(target));
    for (name, value) in headers_for(&target.provider, target.api_key.as_deref()) {
        req = req.header(name, value);
    }
    let resp = req.send().await.map_err(|e| AgentError::ScriptFailed(e.to_string()))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(AgentError::ScriptFailed(format!("The provider answered HTTP {}", status.as_u16())));
    }
    let body: Value = resp.json().await.map_err(|e| AgentError::ScriptFailed(e.to_string()))?;
    let mut names = names_from(&target.provider, &body)
        .into_iter()
        .filter(|name| !name.is_empty() && name != "undefined")
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    Ok(names)
}
