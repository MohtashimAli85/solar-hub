mod catalog;
mod providers;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::automation::agent::AgentError;

use super::system_prompt::SYSTEM_PROMPT;

pub use catalog::list_models;
pub use providers::{build_ladder, entries_from_env, expand_keys, normalize_entry, Entry, Rung};

const ATTEMPT_TIMEOUT_MS: u64 = 12_000;
const LAST_MODEL_RESERVE_MS: u64 = 20_000;
const MIN_ATTEMPT_MS: u64 = 3_000;
const TOTAL_BUDGET_MS: u64 = 50_000;
const DEFAULT_COOLDOWN_MS: u64 = 10 * 60_000;
const MAX_COOLDOWN_MS: u64 = 6 * 60 * 60_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructuredRequest {
    pub schema: Value,
    pub prompt: String,
    #[serde(default)]
    pub instructions: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct KeyState {
    #[serde(default)]
    turn: u64,
    #[serde(default)]
    cooling: HashMap<String, u64>,
}

static KEY_STATE_DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn set_key_state_dir(dir: PathBuf) {
    let _ = KEY_STATE_DIR.set(dir);
}

fn key_state_file_from(dir: Option<&Path>) -> PathBuf {
    dir.map(Path::to_path_buf).unwrap_or_else(std::env::temp_dir).join("solar-hub-ai-keys.json")
}

fn key_state_file() -> PathBuf {
    key_state_file_from(KEY_STATE_DIR.get().map(PathBuf::as_path))
}

fn read_key_state() -> KeyState {
    std::fs::read_to_string(key_state_file())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_key_state(state: &KeyState) {
    let now = now_ms();
    let cooling = state
        .cooling
        .iter()
        .filter(|(_, until)| **until > now)
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    let trimmed = KeyState { turn: state.turn, cooling };
    let path = key_state_file();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, serde_json::to_string(&trimmed).unwrap_or_default());
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn take_number<'a>(text: &'a str, allow_dot: bool, unit: char, not_followed_by: Option<char>) -> Option<(f64, &'a str)> {
    let digits = text.chars().take_while(|c| c.is_ascii_digit() || (allow_dot && *c == '.')).count();
    if digits == 0 {
        return None;
    }
    let after = text[digits..].strip_prefix(unit)?;
    if not_followed_by.is_some_and(|c| after.starts_with(c)) {
        return None;
    }
    Some((text[..digits].parse().unwrap_or(0.0), after))
}

fn cooldown_ms(message: &str) -> u64 {
    const HINT: &str = "try again in ";
    let Some(position) = message.find(HINT) else {
        return DEFAULT_COOLDOWN_MS;
    };
    let rest = &message[position + HINT.len()..];
    let hours = take_number(rest, false, 'h', None);
    let rest = hours.map_or(rest, |(_, after)| after);
    let minutes = take_number(rest, false, 'm', Some('s'));
    let rest = minutes.map_or(rest, |(_, after)| after);
    let seconds = take_number(rest, true, 's', None);
    if hours.is_none() && minutes.is_none() && seconds.is_none() {
        return 60_000;
    }
    let value = |part: Option<(f64, &str)>| part.map_or(0.0, |(number, _)| number);
    let total = ((value(hours) * 60.0 + value(minutes)) * 60.0 + value(seconds)) * 1000.0 + 5_000.0;
    (total as u64).min(MAX_COOLDOWN_MS)
}

fn is_json_failure(message: &str, response_body: Option<&str>) -> bool {
    let body = response_body.unwrap_or("");
    format!("{message} {body}").contains("json_validate_failed")
}

fn provider_fatal_status(status: u16) -> bool {
    matches!(status, 400 | 401 | 403)
}

fn attempt_timeout(is_last: bool, deadline: Instant, timeout_ms: u64) -> Option<Duration> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if is_last {
        return Some(remaining);
    }
    let reserve = Duration::from_millis(LAST_MODEL_RESERVE_MS);
    if remaining <= reserve {
        return None;
    }
    Some(std::cmp::min(Duration::from_millis(timeout_ms), remaining - reserve))
}

pub fn strict(schema: &Value) -> Value {
    match schema {
        Value::Array(items) => Value::Array(items.iter().map(strict).collect()),
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, value) in map {
                out.insert(key.clone(), strict(value));
            }
            if out.get("type").and_then(Value::as_str) == Some("object") {
                out.insert("additionalProperties".to_string(), Value::Bool(false));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

pub async fn generate_structured(
    request: StructuredRequest,
    keys: &[(&str, String)],
    strong_only: bool,
    loads: bool,
) -> Result<(Value, String), AgentError> {
    let strong = strong_only || loads;
    let env: HashMap<String, String> = keys
        .iter()
        .map(|(name, value)| (name.to_string(), value.clone()))
        .collect();
    let entries = entries_from_env(&env).map_err(AgentError::ScriptFailed)?;
    let ladder = build_ladder(&entries, strong);
    let mut state = read_key_state();
    let now = now_ms();
    let available: Vec<_> = ladder
        .iter()
        .flat_map(|rung| expand_keys(rung, state.turn))
        .filter(|target| {
            let key = format!("{}|{}", target.slot, target.model.as_deref().unwrap_or(""));
            state.cooling.get(&key).copied().unwrap_or(0) <= now
        })
        .collect();
    state.turn += 1;
    if available.is_empty() {
        write_key_state(&state);
        let msg = if ladder.is_empty() || state.cooling.is_empty() {
            "no AI provider is configured"
        } else {
            "every AI key is rate-limited for now"
        };
        return Err(AgentError::ScriptFailed(msg.into()));
    }

    let deadline = Instant::now() + Duration::from_millis(TOTAL_BUDGET_MS);
    let mut failed_slots: HashSet<String> = HashSet::new();
    let mut failures: Vec<String> = Vec::new();
    let total = available.len();
    for (index, target) in available.into_iter().enumerate() {
        let timeout = match attempt_timeout(index + 1 == total, deadline, choose_timeout_ms_from_target(&target)) {
            Some(value) if value >= Duration::from_millis(MIN_ATTEMPT_MS) => value,
            _ => continue,
        };
        if failed_slots.contains(&target.slot) {
            continue;
        }
        let label = target_label(&target);
        tracing::info!("Calling {label}...");
        let started = Instant::now();
        match ask_model(&target, &request, timeout).await {
            Ok((result, answered)) => {
                tracing::info!("Got a response from {label} in {}ms", started.elapsed().as_millis());
                write_key_state(&state);
                return Ok((result, answered));
            }
            Err(err) => {
                let (status, message, response_body) = describe_error(&err);
                tracing::warn!("{label} failed after {}ms: {} {}", started.elapsed().as_millis(), status.map(|s| s.to_string()).unwrap_or_else(|| "error".into()), truncate(&message, 200));
                if status == Some(429) {
                    let key = format!("{}|{}", target.slot, target.model.as_deref().unwrap_or(""));
                    state.cooling.insert(key, now_ms() + cooldown_ms(&message));
                } else if status.is_some_and(provider_fatal_status) && !is_json_failure(&message, response_body.as_deref()) {
                    failed_slots.insert(target.slot.clone());
                }
                failures.push(format!("{label} failed: {}", failure_text(&err, &message)));
            }
        }
    }
    write_key_state(&state);
    if failures.is_empty() {
        return Err(AgentError::ScriptFailed("no model could be tried in time".into()));
    }
    Err(AgentError::ScriptFailed(failures.join("\n")))
}

fn failure_text(err: &AgentError, message: &str) -> String {
    match err {
        AgentError::Timeout => "TimeoutError: the operation was aborted due to timeout".into(),
        _ => message.to_string(),
    }
}

fn choose_timeout_ms_from_target(target: &providers::Target) -> u64 {
    target.timeout_ms.unwrap_or(ATTEMPT_TIMEOUT_MS)
}

fn target_label(target: &providers::Target) -> String {
    let name = target.model.as_deref().unwrap_or(&target.provider);
    if target.key_index == 0 {
        name.to_string()
    } else {
        format!("{name} (key {})", target.key_index + 1)
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    text.chars().take(max).collect()
}

fn describe_error(err: &AgentError) -> (Option<u16>, String, Option<String>) {
    match err {
        AgentError::ScriptFailed(msg) => parse_status_from_message(msg),
        AgentError::Timeout => (None, "timeout".into(), None),
        AgentError::Io(e) => (None, e.to_string(), None),
        AgentError::Json(e) => (None, e.to_string(), None),
        AgentError::NodeNotFound => (None, "node not found".into(), None),
    }
}

fn parse_status_from_message(msg: &str) -> (Option<u16>, String, Option<String>) {
    let status = extract_status(msg);
    (status, msg.to_string(), Some(msg.to_string()))
}

fn extract_status(msg: &str) -> Option<u16> {
    for marker in ["status:", "HTTP ", "\"code\":", "code "] {
        if let Some(pos) = msg.find(marker) {
            let rest = &msg[pos + marker.len()..];
            let digits: String = rest.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = digits.parse::<u16>() {
                if (100..=599).contains(&n) {
                    return Some(n);
                }
            }
        }
    }
    for code in [400u16, 401, 403, 429, 500, 503] {
        let s = code.to_string();
        if msg.contains(&s) {
            return Some(code);
        }
    }
    None
}

async fn ask_model(
    target: &providers::Target,
    request: &StructuredRequest,
    timeout: Duration,
) -> Result<(Value, String), AgentError> {
    let model = choose_model(target).await?;
    let instructions = request.instructions.as_deref().unwrap_or(SYSTEM_PROMPT);
    let schema = if target.provider == "gemini" {
        request.schema.clone()
    } else {
        strict(&request.schema)
    };
    let result = tokio::time::timeout(timeout, call_provider(target, &model, instructions, &request.prompt, &schema))
        .await
        .map_err(|_| AgentError::Timeout)??;
    Ok((result, model))
}

async fn choose_model(target: &providers::Target) -> Result<String, AgentError> {
    if let Some(model) = &target.model {
        return Ok(model.clone());
    }
    match list_models(target).await {
        Ok(models) => {
            if let Some(first) = models.into_iter().next() {
                return Ok(first);
            }
        }
        Err(_) => {}
    }
    Err(AgentError::ScriptFailed(format!(
        "No model is chosen for {} and it has none to offer; pick one in the AI provider settings",
        target.provider
    )))
}

async fn call_provider(
    target: &providers::Target,
    model: &str,
    instructions: &str,
    prompt: &str,
    schema: &Value,
) -> Result<Value, AgentError> {
    match target.provider.as_str() {
        "gemini" => call_gemini(target, model, instructions, prompt, schema).await,
        "anthropic" => call_anthropic(target, model, instructions, prompt, schema).await,
        "openai" if target.base_url.is_none() => call_openai_responses(target, model, instructions, prompt, schema).await,
        _ => call_openai_compatible(target, model, instructions, prompt, schema).await,
    }
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

async fn call_openai_responses(
    target: &providers::Target,
    model: &str,
    instructions: &str,
    prompt: &str,
    schema: &Value,
) -> Result<Value, AgentError> {
    let url = format!("{}/responses", providers::base_url(target).trim_end_matches('/'));
    let body = json!({
        "model": model,
        "input": [
            {"role": "system", "content": instructions},
            {"role": "user", "content": prompt}
        ],
        "text": {
            "format": {
                "type": "json_schema",
                "strict": true,
                "name": "response",
                "schema": schema
            }
        }
    });
    let mut req = http_client().post(url).json(&body);
    if let Some(key) = &target.api_key {
        req = req.bearer_auth(key);
    }
    let resp = req.send().await.map_err(map_reqwest_error)?;
    let status = resp.status();
    let text = resp.text().await.map_err(map_reqwest_error)?;
    if !status.is_success() {
        return Err(AgentError::ScriptFailed(format!("status: {} {}", status.as_u16(), truncate(&text, 500))));
    }
    let value: Value = serde_json::from_str(&text).map_err(AgentError::Json)?;
    let content = value
        .get("output")
        .and_then(Value::as_array)
        .and_then(|items| {
            items.iter().find_map(|item| {
                item.get("content").and_then(Value::as_array).and_then(|parts| {
                    parts.iter().find_map(|part| {
                        if part.get("type").and_then(Value::as_str) == Some("output_text") {
                            part.get("text").and_then(Value::as_str).map(str::to_string)
                        } else {
                            None
                        }
                    })
                })
            })
        })
        .ok_or_else(|| AgentError::ScriptFailed(format!("status: {} missing output text", status.as_u16())))?;
    parse_json_object(&content)
}

fn openai_compatible_body(provider: &str, model: &str, instructions: &str, prompt: &str, schema: &Value) -> Value {
    if provider == "deepseek" {
        return json!({
            "model": model,
            "messages": [
                {"role": "system", "content": format!("Return JSON that conforms to the following schema: {schema}")},
                {"role": "system", "content": instructions},
                {"role": "user", "content": prompt}
            ],
            "response_format": {"type": "json_object"}
        });
    }
    json!({
        "model": model,
        "messages": [
            {"role": "system", "content": instructions},
            {"role": "user", "content": prompt}
        ],
        "response_format": {
            "type": "json_schema",
            "json_schema": {
                "name": "response",
                "strict": true,
                "schema": schema
            }
        }
    })
}

async fn call_openai_compatible(
    target: &providers::Target,
    model: &str,
    instructions: &str,
    prompt: &str,
    schema: &Value,
) -> Result<Value, AgentError> {
    let base = providers::base_url(target);
    let url = format!("{}/chat/completions", base.trim_end_matches('/'));
    let body = openai_compatible_body(&target.provider, model, instructions, prompt, schema);
    let mut req = http_client().post(url).json(&body);
    if let Some(key) = &target.api_key {
        req = req.bearer_auth(key);
    }
    let resp = req.send().await.map_err(map_reqwest_error)?;
    let status = resp.status();
    let text = resp.text().await.map_err(map_reqwest_error)?;
    if !status.is_success() {
        return Err(AgentError::ScriptFailed(format!("status: {} {}", status.as_u16(), truncate(&text, 500))));
    }
    let value: Value = serde_json::from_str(&text).map_err(AgentError::Json)?;
    let content = value
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .ok_or_else(|| AgentError::ScriptFailed(format!("status: {} missing content", status.as_u16())))?;
    parse_json_object(content)
}

fn anthropic_max_tokens(model: &str) -> u64 {
    if model.contains("claude-sonnet-5-5") || model.contains("claude-haiku-5-5") {
        128_000
    } else {
        4096
    }
}

fn sanitize_anthropic_definition(definition: &Value) -> Value {
    if definition.is_object() {
        sanitize_anthropic_json_schema(definition)
    } else {
        definition.clone()
    }
}

fn sanitize_anthropic_definitions(definitions: &Value) -> Value {
    match definitions {
        Value::Object(map) => Value::Object(map.iter().map(|(key, value)| (key.clone(), sanitize_anthropic_definition(value))).collect()),
        other => other.clone(),
    }
}

fn sanitize_anthropic_json_schema(schema: &Value) -> Value {
    let Some(map) = schema.as_object() else {
        return schema.clone();
    };
    let mut out = serde_json::Map::new();
    for key in ["$schema", "$id", "title", "description", "default", "const", "enum", "type"] {
        if let Some(value) = map.get(key) {
            out.insert(key.to_string(), value.clone());
        }
    }
    if let Some(any_of) = map.get("anyOf") {
        out.insert("anyOf".to_string(), sanitize_anthropic_definitions(any_of));
    } else if let Some(one_of) = map.get("oneOf") {
        out.insert("anyOf".to_string(), sanitize_anthropic_definitions(one_of));
    }
    if let Some(all_of) = map.get("allOf") {
        out.insert("allOf".to_string(), sanitize_anthropic_definitions(all_of));
    }
    if let Some(definitions) = map.get("definitions") {
        out.insert("definitions".to_string(), sanitize_anthropic_definitions(definitions));
    }
    if let Some(defs) = map.get("$defs") {
        out.insert("$defs".to_string(), sanitize_anthropic_definitions(defs));
    }
    if map.get("type").and_then(Value::as_str) == Some("object") || map.contains_key("properties") {
        if let Some(properties) = map.get("properties") {
            out.insert("properties".to_string(), sanitize_anthropic_definitions(properties));
        }
        out.insert("additionalProperties".to_string(), Value::Bool(false));
        if let Some(required) = map.get("required") {
            out.insert("required".to_string(), required.clone());
        }
    }
    if let Some(items) = map.get("items") {
        out.insert(
            "items".to_string(),
            match items {
                Value::Array(values) => Value::Array(values.iter().map(sanitize_anthropic_definition).collect()),
                other => sanitize_anthropic_definition(other),
            },
        );
    }
    if let Some(format) = map.get("format").and_then(Value::as_str) {
        if ["date-time", "date", "time", "duration", "email", "hostname", "ipv4", "ipv6", "uuid", "uri"].contains(&format) {
            out.insert("format".to_string(), Value::String(format.to_string()));
        }
    }
    Value::Object(out)
}

async fn call_anthropic(
    target: &providers::Target,
    model: &str,
    instructions: &str,
    prompt: &str,
    schema: &Value,
) -> Result<Value, AgentError> {
    let base = target.base_url.clone().unwrap_or_else(|| "https://api.anthropic.com/v1".to_string());
    let url = format!("{}/messages", base.trim_end_matches('/'));
    let body = json!({
        "model": model,
        "max_tokens": anthropic_max_tokens(model),
        "system": [{"type": "text", "text": instructions}],
        "messages": [
            {"role": "user", "content": [{"type": "text", "text": prompt}]}
        ],
        "output_config": {
            "format": {
                "type": "json_schema",
                "schema": sanitize_anthropic_json_schema(schema)
            }
        }
    });
    let mut req = http_client().post(url).json(&body);
    if let Some(key) = &target.api_key {
        req = req.header("x-api-key", key);
    }
    req = req.header("anthropic-version", "2023-06-01");
    let resp = req.send().await.map_err(map_reqwest_error)?;
    let status = resp.status();
    let text = resp.text().await.map_err(map_reqwest_error)?;
    if !status.is_success() {
        return Err(AgentError::ScriptFailed(format!("status: {} {}", status.as_u16(), truncate(&text, 500))));
    }
    let value: Value = serde_json::from_str(&text).map_err(AgentError::Json)?;
    let content = value
        .get("content")
        .and_then(Value::as_array)
        .and_then(|items| {
            items.iter().find_map(|item| match item.get("type").and_then(Value::as_str) {
                Some("text") => item.get("text").and_then(Value::as_str).map(str::to_string),
                Some("tool_use") => item.get("input").map(|input| input.to_string()),
                _ => None,
            })
        })
        .ok_or_else(|| AgentError::ScriptFailed(format!("status: {} missing output", status.as_u16())))?;
    parse_json_object(&content)
}

fn sanitize_response_definition(definition: &Value) -> Value {
    if definition.is_object() {
        sanitize_response_json_schema(definition)
    } else {
        definition.clone()
    }
}

fn sanitize_response_definitions(definitions: &Value) -> Value {
    match definitions {
        Value::Object(map) => Value::Object(map.iter().map(|(key, value)| (key.clone(), sanitize_response_definition(value))).collect()),
        other => other.clone(),
    }
}

fn sanitize_response_json_schema(schema: &Value) -> Value {
    let Some(map) = schema.as_object() else {
        return schema.clone();
    };
    let mut out = serde_json::Map::new();
    for (key, value) in map {
        if !matches!(key.as_str(), "const" | "properties" | "items" | "additionalProperties" | "anyOf" | "oneOf") {
            out.insert(key.clone(), value.clone());
        }
    }
    if let Some(value) = map.get("const") {
        out.insert("enum".to_string(), json!([value]));
    }
    if let Some(properties) = map.get("properties") {
        out.insert("properties".to_string(), sanitize_response_definitions(properties));
    }
    if let Some(items) = map.get("items") {
        out.insert(
            "items".to_string(),
            match items {
                Value::Array(values) => Value::Array(values.iter().map(sanitize_response_definition).collect()),
                other => sanitize_response_definition(other),
            },
        );
    }
    if let Some(additional) = map.get("additionalProperties") {
        out.insert("additionalProperties".to_string(), sanitize_response_definition(additional));
    }
    if let Some(any_of) = map.get("anyOf") {
        out.insert("anyOf".to_string(), sanitize_response_definitions(any_of));
    }
    if let Some(one_of) = map.get("oneOf") {
        out.insert("oneOf".to_string(), sanitize_response_definitions(one_of));
    }
    if let Some(defs) = out.get("$defs").cloned() {
        out.insert("$defs".to_string(), sanitize_response_definitions(&defs));
    }
    Value::Object(out)
}

fn gemini_generation_config(schema: &Value) -> Value {
    json!({
        "responseMimeType": "application/json",
        "responseJsonSchema": sanitize_response_json_schema(schema),
    })
}

async fn call_gemini(
    target: &providers::Target,
    model: &str,
    instructions: &str,
    prompt: &str,
    schema: &Value,
) -> Result<Value, AgentError> {
    let base = target
        .base_url
        .clone()
        .unwrap_or_else(|| "https://generativelanguage.googleapis.com/v1beta".to_string());
    let url = format!(
        "{}/models/{}:generateContent",
        base.trim_end_matches('/'),
        model.trim_start_matches("models/")
    );
    let body = gemini_body(model, instructions, prompt, schema);
    let mut req = http_client().post(url).json(&body);
    if let Some(key) = &target.api_key {
        req = req.header("x-goog-api-key", key);
    }
    let resp = req.send().await.map_err(map_reqwest_error)?;
    let status = resp.status();
    let text = resp.text().await.map_err(map_reqwest_error)?;
    if !status.is_success() {
        return Err(AgentError::ScriptFailed(format!("status: {} {}", status.as_u16(), truncate(&text, 500))));
    }
    let value: Value = serde_json::from_str(&text).map_err(AgentError::Json)?;
    let content = gemini_answer_text(&value)
        .ok_or_else(|| AgentError::ScriptFailed(format!("status: {} missing content", status.as_u16())))?;
    parse_json_object(&content)
}

fn gemini_body(model: &str, instructions: &str, prompt: &str, schema: &Value) -> Value {
    let generation_config = gemini_generation_config(schema);
    if model.to_ascii_lowercase().starts_with("gemma-") {
        return json!({
            "contents": [{"role": "user", "parts": [{"text": format!("{instructions}\n\n")}, {"text": prompt}]}],
            "generationConfig": generation_config
        });
    }
    json!({
        "systemInstruction": {"parts": [{"text": instructions}]},
        "contents": [{"role": "user", "parts": [{"text": prompt}]}],
        "generationConfig": generation_config
    })
}

fn gemini_answer_text(value: &Value) -> Option<String> {
    let parts = value.pointer("/candidates/0/content/parts")?.as_array()?;
    Some(
        parts
            .iter()
            .filter(|part| part.get("thought").and_then(Value::as_bool) != Some(true))
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect(),
    )
}

fn parse_json_object(text: &str) -> Result<Value, AgentError> {
    let value: Value = serde_json::from_str(text).map_err(AgentError::Json)?;
    if value.is_object() {
        Ok(value)
    } else {
        Err(AgentError::ScriptFailed("model output was not a JSON object".into()))
    }
}

fn map_reqwest_error(error: reqwest::Error) -> AgentError {
    if error.is_timeout() {
        return AgentError::Timeout;
    }
    let msg = error.to_string();
    let lower = msg.to_ascii_lowercase();
    if lower.contains("dns") || lower.contains("connection") || lower.contains("network") || lower.contains("timed out") {
        return AgentError::ScriptFailed(format!("network: {msg}"));
    }
    AgentError::ScriptFailed(msg)
}

fn scrub_secret(text: &str, secret: Option<&str>) -> String {
    let trimmed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = if trimmed.chars().count() > 240 { trimmed.chars().take(240).collect() } else { trimmed };
    match secret.filter(|s| !s.is_empty()) {
        Some(secret) => trimmed.replace(secret, "***"),
        None => trimmed,
    }
}

pub async fn test_provider(entry: &serde_json::Value) -> Result<(bool, String), String> {
    let Some(entry) = providers::normalize_entry(entry) else {
        return Ok((false, "That provider is not recognised, or it needs a base URL.".into()));
    };
    if entry.api_key.is_none() && !matches!(entry.provider.as_str(), "ollama" | "lmstudio" | "custom") {
        return Ok((false, "This provider needs an API key.".into()));
    }
    let target = providers::Target {
        provider: entry.provider.clone(),
        model: entry.model.clone(),
        base_url: entry.base_url.clone(),
        timeout_ms: Some(15_000),
        api_key: entry.api_key.clone(),
        key_index: 0,
        slot: "test:0".into(),
    };
    let request = StructuredRequest {
        schema: serde_json::json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"]}),
        prompt: "Answer with ok set to true.".into(),
        instructions: Some("You answer in JSON that matches the schema.".into()),
    };
    let started = std::time::Instant::now();
    match ask_model(&target, &request, std::time::Duration::from_secs(15)).await {
        Ok((result, model)) => {
            let ok = result.get("ok").and_then(serde_json::Value::as_bool) == Some(true);
            Ok((ok, format!("{model} answered in {} ms", started.elapsed().as_millis())))
        }
        Err(err) => {
            let (_, message, _) = describe_error(&err);
            Ok((false, scrub_secret(&message, target.api_key.as_deref())))
        }
    }
}

pub async fn list_models_for_entry(entry: &serde_json::Value) -> Result<Vec<String>, String> {
    let Some(entry) = providers::normalize_entry(entry) else {
        return Err("That provider is not recognised, or it needs a base URL.".into());
    };
    let target = providers::Target {
        provider: entry.provider.clone(),
        model: entry.model.clone(),
        base_url: entry.base_url.clone(),
        timeout_ms: None,
        api_key: entry.api_key.clone(),
        key_index: 0,
        slot: "models:0".into(),
    };
    match catalog::list_models(&target).await {
        Ok(models) => Ok(models),
        Err(err) => {
            let (_, message, _) = describe_error(&err);
            Err(scrub_secret(&message, target.api_key.as_deref()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strict_adds_additional_properties_false_to_every_object() {
        let schema = json!({
            "type": "object",
            "properties": {
                "nested": {
                    "type": "object",
                    "properties": {"value": {"type": "number"}}
                },
                "items": {
                    "type": "array",
                    "items": {"type": "object", "properties": {"id": {"type": "string"}}}
                }
            }
        });
        let out = strict(&schema);
        assert_eq!(out["additionalProperties"], json!(false));
        assert_eq!(out["properties"]["nested"]["additionalProperties"], json!(false));
        assert_eq!(out["properties"]["items"]["items"]["additionalProperties"], json!(false));
    }

    #[test]
    fn gemini_config_keeps_openapi_subset_shape_and_sanitizes_const() {
        let schema = json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "nested": {
                    "type": ["object", "null"],
                    "const": {"value": 1},
                    "properties": {"value": {"type": "number"}}
                },
                "items": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {"id": {"type": "string"}}
                    }
                },
                "choice": {"anyOf": [{"type": "string"}, {"type": "null"}], "oneOf": [{"type": "number"}]}
            }
        });
        let config = gemini_generation_config(&schema);
        assert_eq!(config["responseMimeType"], json!("application/json"));
        assert!(config.get("responseSchema").is_none());
        let out = &config["responseJsonSchema"];
        assert_eq!(out["additionalProperties"], json!(false));
        assert_eq!(out["properties"]["nested"]["additionalProperties"], Value::Null);
        assert_eq!(out["properties"]["nested"]["enum"], json!([{"value": 1}]));
        assert!(out["properties"]["nested"].get("const").is_none());
        assert_eq!(out["properties"]["nested"]["type"], json!(["object", "null"]));
        assert_eq!(out["properties"]["items"]["items"]["additionalProperties"], json!(false));
        assert_eq!(out["properties"]["choice"]["oneOf"][0]["type"], json!("number"));
    }

    #[test]
    fn key_state_uses_the_app_data_dir_when_set() {
        let dir = Path::new("/app/data");
        assert_eq!(key_state_file_from(Some(dir)), Path::new("/app/data/solar-hub-ai-keys.json"));
        assert_eq!(key_state_file_from(None), std::env::temp_dir().join("solar-hub-ai-keys.json"));
    }

    #[test]
    fn anthropic_schema_uses_a_single_any_of_and_forbids_extra_keys() {
        let schema = strict(&json!({
            "type": "object",
            "properties": {
                "choice": {"oneOf": [{"type": "string"}, {"type": "number"}]},
                "nested": {"type": "object", "properties": {"value": {"type": "boolean"}}}
            }
        }));
        let out = sanitize_anthropic_json_schema(&schema);
        assert_eq!(out["additionalProperties"], json!(false));
        assert_eq!(out["properties"]["nested"]["additionalProperties"], json!(false));
        assert_eq!(out["properties"]["choice"]["anyOf"][1]["type"], json!("number"));
        assert!(out["properties"]["choice"].get("oneOf").is_none());
    }

    #[test]
    fn strict_leaves_non_objects_unchanged() {
        let schema = json!({"type": "string", "enum": ["a", "b"]});
        assert_eq!(strict(&schema), schema);
    }

    #[test]
    fn cooldown_parses_retry_hint_and_clamps() {
        assert_eq!(cooldown_ms("try again in 30s"), 35_000);
        assert_eq!(cooldown_ms("try again in 2m"), 125_000);
        assert_eq!(cooldown_ms("try again in 1h2m3s"), 3_728_000);
        assert_eq!(cooldown_ms("no hint"), DEFAULT_COOLDOWN_MS);
        assert_eq!(cooldown_ms("try again in 999h"), MAX_COOLDOWN_MS);
        assert_eq!(cooldown_ms("try again in 1.5s"), 6_500);
        assert_eq!(cooldown_ms("try again in 0s"), 5_000);
        assert_eq!(cooldown_ms("try again in 30ms"), 60_000);
        assert_eq!(cooldown_ms("try again in soon"), 60_000);
        assert_eq!(cooldown_ms("Try again in 30s"), DEFAULT_COOLDOWN_MS);
    }

    #[test]
    fn cooldown_ignores_durations_that_do_not_follow_try_again_in() {
        let gemini = "status: 429 {\"error\":{\"code\":429,\"message\":\"You exceeded your current quota. Please retry in 25.6s.\",\"details\":[{\"retryDelay\":\"25s\"}]}} \"retryDelay\":\"25s\"";
        assert_eq!(cooldown_ms(gemini), DEFAULT_COOLDOWN_MS);
        assert_eq!(cooldown_ms("limit hit, took 30s. try again in 2m"), 125_000);
    }

    #[test]
    fn deepseek_gets_json_object_with_the_schema_in_a_system_message() {
        let schema = json!({"type": "object", "properties": {"ok": {"type": "boolean"}}});
        let body = openai_compatible_body("deepseek", "deepseek-v4-flash", "be brief", "answer", &schema);
        assert_eq!(body["response_format"], json!({"type": "json_object"}));
        assert_eq!(
            body["messages"],
            json!([
                {"role": "system", "content": format!("Return JSON that conforms to the following schema: {}", schema)},
                {"role": "system", "content": "be brief"},
                {"role": "user", "content": "answer"}
            ])
        );
    }

    #[test]
    fn other_openai_compatible_providers_keep_the_json_schema_format() {
        let schema = json!({"type": "object"});
        let body = openai_compatible_body("groq", "m", "be brief", "answer", &schema);
        assert_eq!(body["response_format"]["type"], json!("json_schema"));
        assert_eq!(body["response_format"]["json_schema"]["schema"], schema);
        assert_eq!(body["messages"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn gemini_answer_joins_every_non_thought_text_part() {
        let value = json!({"candidates": [{"content": {"parts": [
            {"text": "thinking", "thought": true},
            {"text": "{\"a\":"},
            {"text": "", "thoughtSignature": "x"},
            {"text": "1}"},
            {"text": "more thinking", "thought": true}
        ]}}]});
        assert_eq!(gemini_answer_text(&value).as_deref(), Some("{\"a\":1}"));
        assert_eq!(gemini_answer_text(&json!({"candidates": []})), None);
    }

    #[test]
    fn gemma_gets_the_system_prompt_as_the_first_user_part() {
        let schema = json!({"type": "object"});
        let body = gemini_body("gemma-4-26b-a4b-it", "rules", "question", &schema);
        assert!(body.get("systemInstruction").is_none());
        assert_eq!(
            body["contents"],
            json!([{"role": "user", "parts": [{"text": "rules\n\n"}, {"text": "question"}]}])
        );
        assert_eq!(body["generationConfig"], gemini_generation_config(&schema));
    }

    #[test]
    fn gemini_keeps_the_system_instruction() {
        let schema = json!({"type": "object"});
        let body = gemini_body("gemini-3.5-flash", "rules", "question", &schema);
        assert_eq!(body["systemInstruction"], json!({"parts": [{"text": "rules"}]}));
        assert_eq!(body["contents"], json!([{"role": "user", "parts": [{"text": "question"}]}]));
    }

    #[test]
    fn json_failure_detection_matches_js_behavior() {
        assert!(is_json_failure("bad output", Some("json_validate_failed at $")));
        assert!(is_json_failure("json_validate_failed", None));
        assert!(!is_json_failure("status: 401 unauthorized", None));
    }

    #[test]
    fn extract_status_finds_common_forms() {
        assert_eq!(extract_status("status: 503 UNAVAILABLE"), Some(503));
        assert_eq!(extract_status("HTTP 429"), Some(429));
        assert_eq!(extract_status("{\"code\":500}"), Some(500));
        assert_eq!(extract_status("got 401 from provider"), Some(401));
        assert_eq!(extract_status("nope"), None);
    }

    #[test]
    fn attempt_timeout_reserves_time_for_last_model() {
        let deadline = Instant::now() + Duration::from_millis(50_000);
        let t = attempt_timeout(false, deadline, 12_000).unwrap();
        assert!(t >= Duration::from_millis(11_900) && t <= Duration::from_millis(12_000));
        let tight_deadline = Instant::now() + Duration::from_millis(22_000);
        let t = attempt_timeout(false, tight_deadline, 12_000).unwrap();
        assert!(t <= Duration::from_millis(2_100));
        let last = attempt_timeout(true, tight_deadline, 12_000).unwrap();
        assert!(last <= Duration::from_millis(22_100));
        let too_tight = Instant::now() + Duration::from_millis(10_000);
        assert!(attempt_timeout(false, too_tight, 12_000).is_none());
    }
}
