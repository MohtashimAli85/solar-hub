pub mod commands;
pub mod llm;
pub mod system_prompt;
pub mod tasks;

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt as _;

const AI_STORE: &str = "ai.json";
const PROVIDERS_KEY: &str = "providers";

pub const PROVIDER_IDS: [&str; 11] = [
    "gemini",
    "groq",
    "openai",
    "anthropic",
    "mistral",
    "deepseek",
    "xai",
    "openrouter",
    "ollama",
    "lmstudio",
    "custom",
];

const KEYLESS: [&str; 3] = ["ollama", "lmstudio", "custom"];

static AI_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredProvider {
    pub id: String,
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderEntry {
    pub id: String,
    pub provider: String,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub has_key: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderInput {
    #[serde(default)]
    pub id: Option<String>,
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct LegacyKeys {
    pub groq: Option<String>,
    pub gemini: Option<String>,
    pub groq_extra: Vec<String>,
}

pub trait Backend {
    fn load_list(&self) -> Result<Option<Vec<StoredProvider>>, String>;
    fn save_list(&self, list: &[StoredProvider]) -> Result<(), String>;
    fn key_get(&self, id: &str) -> Result<Option<String>, String>;
    fn key_set(&self, id: &str, key: &str) -> Result<(), String>;
    fn key_clear(&self, id: &str) -> Result<(), String>;
    fn legacy_keys(&self) -> Result<LegacyKeys, String>;
}

struct AppBackend<'a>(&'a AppHandle);

impl Backend for AppBackend<'_> {
    fn load_list(&self) -> Result<Option<Vec<StoredProvider>>, String> {
        let store = self.0.store(AI_STORE).map_err(|error| error.to_string())?;
        match store.get(PROVIDERS_KEY) {
            None => Ok(None),
            Some(value) => serde_json::from_value(value)
                .map(Some)
                .map_err(|error| format!("The saved AI providers could not be read: {error}")),
        }
    }

    fn save_list(&self, list: &[StoredProvider]) -> Result<(), String> {
        let store = self.0.store(AI_STORE).map_err(|error| error.to_string())?;
        store.set(PROVIDERS_KEY, json!(list));
        store.save().map_err(|error| error.to_string())
    }

    fn key_get(&self, id: &str) -> Result<Option<String>, String> {
        crate::storage::get_ai_key(id)
    }

    fn key_set(&self, id: &str, key: &str) -> Result<(), String> {
        crate::storage::save_ai_key(id, key)
    }

    fn key_clear(&self, id: &str) -> Result<(), String> {
        crate::storage::clear_ai_key(id)
    }

    fn legacy_keys(&self) -> Result<LegacyKeys, String> {
        Ok(LegacyKeys {
            groq: crate::storage::get_groq_api_key()?,
            gemini: crate::storage::get_gemini_api_key()?,
            groq_extra: crate::storage::get_extra_groq_keys()?,
        })
    }
}

pub fn is_keyless(provider: &str) -> bool {
    KEYLESS.contains(&provider)
}

fn label(provider: &str) -> &'static str {
    match provider {
        "gemini" => "Gemini",
        "groq" => "Groq",
        "openai" => "OpenAI",
        "anthropic" => "Anthropic",
        "mistral" => "Mistral",
        "deepseek" => "DeepSeek",
        "xai" => "xAI",
        "openrouter" => "OpenRouter",
        "ollama" => "Ollama",
        "lmstudio" => "LM Studio",
        _ => "Custom",
    }
}

fn present(value: &Option<String>) -> Option<String> {
    value.as_deref().map(str::trim).filter(|value| !value.is_empty()).map(str::to_string)
}

fn migrated(legacy: &LegacyKeys) -> Vec<(StoredProvider, String)> {
    let entry = |id: &str, provider: &str| StoredProvider {
        id: id.to_string(),
        provider: provider.to_string(),
        model: None,
        base_url: None,
    };
    let mut list = Vec::new();
    if let Some(key) = present(&legacy.groq) {
        list.push((entry("groq", "groq"), key));
    }
    for (index, key) in legacy.groq_extra.iter().map(|key| key.trim()).filter(|key| !key.is_empty()).enumerate() {
        list.push((entry(&format!("groq-extra-{}", index + 1), "groq"), key.to_string()));
    }
    if let Some(key) = present(&legacy.gemini) {
        list.push((entry("gemini", "gemini"), key));
    }
    list
}

pub fn ensure_initialised(backend: &impl Backend) -> Result<Vec<StoredProvider>, String> {
    if let Some(list) = backend.load_list()? {
        return Ok(list);
    }
    let migrated = migrated(&backend.legacy_keys()?);
    for (entry, key) in &migrated {
        backend.key_set(&entry.id, key)?;
    }
    let list: Vec<StoredProvider> = migrated.into_iter().map(|(entry, _)| entry).collect();
    backend.save_list(&list)?;
    Ok(list)
}

fn has_key(backend: &impl Backend, id: &str) -> bool {
    backend.key_get(id).ok().flatten().is_some_and(|key| !key.is_empty())
}

fn entries_of(backend: &impl Backend, list: &[StoredProvider]) -> Vec<AiProviderEntry> {
    list.iter()
        .map(|stored| AiProviderEntry {
            id: stored.id.clone(),
            provider: stored.provider.clone(),
            model: stored.model.clone(),
            base_url: stored.base_url.clone(),
            has_key: has_key(backend, &stored.id),
        })
        .collect()
}

pub fn list_entries(backend: &impl Backend) -> Result<Vec<AiProviderEntry>, String> {
    let list = ensure_initialised(backend)?;
    Ok(entries_of(backend, &list))
}

pub(super) struct Checked {
    pub provider: String,
    pub model: Option<String>,
    pub base_url: Option<String>,
}

pub(super) fn check_input(input: &AiProviderInput) -> Result<Checked, String> {
    let provider = input.provider.trim().to_string();
    if !PROVIDER_IDS.contains(&provider.as_str()) {
        return Err(format!("Unknown AI provider \"{provider}\""));
    }
    let model = present(&input.model);
    let base_url = present(&input.base_url);
    if let Some(url) = &base_url {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err("The server address must start with http:// or https://".into());
        }
    }
    if provider == "custom" && base_url.is_none() {
        return Err("A custom provider needs its server address".into());
    }
    Ok(Checked { provider, model, base_url })
}

enum KeyAction {
    Keep,
    Set(String),
    Clear,
}

pub fn save_entries(
    backend: &impl Backend,
    inputs: &[AiProviderInput],
    mut new_id: impl FnMut() -> String,
) -> Result<Vec<AiProviderEntry>, String> {
    let existing = ensure_initialised(backend)?;
    let mut seen: Vec<&str> = Vec::new();
    let mut planned: Vec<(StoredProvider, KeyAction)> = Vec::new();
    for input in inputs {
        let checked = check_input(input)?;
        let supplied = present(&input.api_key);
        let previous = match input.id.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
            Some(id) => {
                if seen.contains(&id) {
                    return Err("The same provider appears twice in the list".into());
                }
                seen.push(id);
                Some(
                    existing
                        .iter()
                        .find(|stored| stored.id == id)
                        .ok_or("A provider in the list no longer exists. Reload and try again.")?,
                )
            }
            None => None,
        };
        let keeps_old_key = previous.is_some_and(|stored| stored.provider == checked.provider && has_key(backend, &stored.id));
        let action = match supplied {
            Some(key) => KeyAction::Set(key),
            None if keeps_old_key => KeyAction::Keep,
            None if is_keyless(&checked.provider) => {
                if previous.is_some_and(|stored| has_key(backend, &stored.id)) {
                    KeyAction::Clear
                } else {
                    KeyAction::Keep
                }
            }
            None => return Err(format!("{} needs an API key", label(&checked.provider))),
        };
        let id = match previous {
            Some(stored) => stored.id.clone(),
            None => loop {
                let candidate = new_id();
                if !existing.iter().any(|stored| stored.id == candidate) && !planned.iter().any(|(stored, _)| stored.id == candidate) {
                    break candidate;
                }
            },
        };
        planned.push((
            StoredProvider { id, provider: checked.provider, model: checked.model, base_url: checked.base_url },
            action,
        ));
    }
    for (stored, action) in &planned {
        if let KeyAction::Set(key) = action {
            backend.key_set(&stored.id, key)?;
        }
    }
    let list: Vec<StoredProvider> = planned.iter().map(|(stored, _)| stored.clone()).collect();
    backend.save_list(&list)?;
    for (stored, action) in &planned {
        if matches!(action, KeyAction::Clear) {
            backend.key_clear(&stored.id)?;
        }
    }
    for removed in existing.iter().filter(|old| !list.iter().any(|stored| stored.id == old.id)) {
        backend.key_clear(&removed.id)?;
    }
    Ok(entries_of(backend, &list))
}

pub fn reorder_entries(backend: &impl Backend, ids: &[String]) -> Result<Vec<AiProviderEntry>, String> {
    let existing = ensure_initialised(backend)?;
    let mut ordered: Vec<StoredProvider> = Vec::new();
    for id in ids {
        if ordered.iter().any(|stored| &stored.id == id) {
            return Err("The same provider appears twice in the new order".into());
        }
        let stored = existing
            .iter()
            .find(|stored| &stored.id == id)
            .ok_or("A provider in the new order no longer exists. Reload and try again.")?;
        ordered.push(stored.clone());
    }
    ordered.extend(existing.iter().filter(|stored| !ids.contains(&stored.id)).cloned());
    backend.save_list(&ordered)?;
    Ok(entries_of(backend, &ordered))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EnvEntry<'a> {
    provider: &'a str,
    model: Option<&'a str>,
    api_key: Option<String>,
    base_url: Option<&'a str>,
}

pub fn build_env(list: &[StoredProvider], key_of: &dyn Fn(&str) -> Option<String>) -> String {
    let entries: Vec<EnvEntry> = list
        .iter()
        .filter_map(|stored| {
            let api_key = key_of(&stored.id).filter(|key| !key.is_empty());
            if api_key.is_none() && !is_keyless(&stored.provider) {
                return None;
            }
            Some(EnvEntry {
                provider: &stored.provider,
                model: stored.model.as_deref(),
                api_key,
                base_url: stored.base_url.as_deref(),
            })
        })
        .collect();
    serde_json::to_string(&entries).unwrap_or_else(|_| "[]".into())
}

pub fn env_json(backend: &impl Backend) -> Result<Option<String>, String> {
    let list = ensure_initialised(backend)?;
    let mut keys = std::collections::HashMap::new();
    for stored in &list {
        if let Some(key) = backend.key_get(&stored.id)? {
            keys.insert(stored.id.clone(), key);
        }
    }
    let json = build_env(&list, &|id| keys.get(id).cloned());
    Ok((json != "[]").then_some(json))
}

pub fn resolve_key(backend: &impl Backend, input: &AiProviderInput) -> Result<Option<String>, String> {
    if let Some(key) = present(&input.api_key) {
        return Ok(Some(key));
    }
    match input.id.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => Ok(backend.key_get(id)?.filter(|key| !key.is_empty())),
        None => Ok(None),
    }
}

pub fn fresh_id() -> String {
    uuid::Uuid::new_v4().simple().to_string().chars().take(12).collect()
}

fn locked<T>(work: impl FnOnce() -> T) -> T {
    let _guard = AI_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    work()
}

pub fn providers(app: &AppHandle) -> Result<Vec<AiProviderEntry>, String> {
    locked(|| list_entries(&AppBackend(app)))
}

pub fn save_providers(app: &AppHandle, inputs: &[AiProviderInput]) -> Result<Vec<AiProviderEntry>, String> {
    locked(|| save_entries(&AppBackend(app), inputs, fresh_id))
}

pub fn reorder_providers(app: &AppHandle, ids: &[String]) -> Result<Vec<AiProviderEntry>, String> {
    locked(|| reorder_entries(&AppBackend(app), ids))
}

pub fn has_provider(app: &AppHandle) -> bool {
    provider_env(app).ok().flatten().is_some()
}

pub fn provider_env(app: &AppHandle) -> Result<Option<String>, String> {
    locked(|| env_json(&AppBackend(app)))
}

pub fn provider_count(app: &AppHandle) -> Result<usize, String> {
    locked(|| ensure_initialised(&AppBackend(app)).map(|list| list.len()))
}

const RETRY_FIRST: std::time::Duration = std::time::Duration::from_secs(5);
const RETRY_LONGEST: std::time::Duration = std::time::Duration::from_secs(60);

pub async fn count_when_readable<F, Fut>(mut read: F, first: std::time::Duration, longest: std::time::Duration) -> usize
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<usize, String>>,
{
    let mut delay = first;
    loop {
        tokio::time::sleep(delay).await;
        match read().await {
            Ok(count) => return count,
            Err(error) => tracing::warn!("could not read the AI providers yet: {error}"),
        }
        delay = (delay * 2).min(longest);
    }
}

pub fn spawn_provider_retry(app: AppHandle, state: crate::automation::AutomationState) {
    tauri::async_runtime::spawn(async move {
        let reader = app.clone();
        let count = count_when_readable(
            move || {
                let app = reader.clone();
                async move { tokio::task::spawn_blocking(move || provider_count(&app)).await.map_err(|error| error.to_string())? }
            },
            RETRY_FIRST,
            RETRY_LONGEST,
        )
        .await;
        state.set_ai_providers(count).await;
    });
}

pub fn key_for_test(app: &AppHandle, input: &AiProviderInput) -> Result<Option<String>, String> {
    locked(|| resolve_key(&AppBackend(app), input))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Memory {
        list: RefCell<Option<Vec<StoredProvider>>>,
        keys: RefCell<HashMap<String, String>>,
        legacy: LegacyKeys,
        saves: RefCell<usize>,
    }

    impl Memory {
        fn with_legacy(groq: Option<&str>, gemini: Option<&str>, extra: &[&str]) -> Self {
            Self {
                legacy: LegacyKeys {
                    groq: groq.map(str::to_string),
                    gemini: gemini.map(str::to_string),
                    groq_extra: extra.iter().map(|key| key.to_string()).collect(),
                },
                ..Self::default()
            }
        }

        fn key(&self, id: &str) -> Option<String> {
            self.keys.borrow().get(id).cloned()
        }
    }

    impl Backend for Memory {
        fn load_list(&self) -> Result<Option<Vec<StoredProvider>>, String> {
            Ok(self.list.borrow().clone())
        }
        fn save_list(&self, list: &[StoredProvider]) -> Result<(), String> {
            *self.saves.borrow_mut() += 1;
            *self.list.borrow_mut() = Some(list.to_vec());
            Ok(())
        }
        fn key_get(&self, id: &str) -> Result<Option<String>, String> {
            Ok(self.key(id))
        }
        fn key_set(&self, id: &str, key: &str) -> Result<(), String> {
            self.keys.borrow_mut().insert(id.to_string(), key.to_string());
            Ok(())
        }
        fn key_clear(&self, id: &str) -> Result<(), String> {
            self.keys.borrow_mut().remove(id);
            Ok(())
        }
        fn legacy_keys(&self) -> Result<LegacyKeys, String> {
            Ok(self.legacy.clone())
        }
    }

    fn input(id: Option<&str>, provider: &str, model: Option<&str>, key: Option<&str>) -> AiProviderInput {
        AiProviderInput {
            id: id.map(str::to_string),
            provider: provider.into(),
            model: model.map(str::to_string),
            base_url: None,
            api_key: key.map(str::to_string),
        }
    }

    fn counter() -> impl FnMut() -> String {
        let mut next = 0;
        move || {
            next += 1;
            format!("new{next}")
        }
    }

    fn env_of(memory: &Memory) -> serde_json::Value {
        serde_json::from_str(&env_json(memory).unwrap().unwrap()).unwrap()
    }

    #[test]
    fn migration_gives_todays_ladder_groq_extras_then_gemini() {
        let memory = Memory::with_legacy(Some("g1"), Some("m1"), &["g2", " g3 ", ""]);
        let list = ensure_initialised(&memory).unwrap();
        assert_eq!(
            list.iter().map(|entry| (entry.provider.as_str(), entry.model.as_deref())).collect::<Vec<_>>(),
            vec![("groq", None), ("groq", None), ("groq", None), ("gemini", None)]
        );
        assert_eq!(
            env_of(&memory),
            json!([
                { "provider": "groq", "model": null, "apiKey": "g1", "baseUrl": null },
                { "provider": "groq", "model": null, "apiKey": "g2", "baseUrl": null },
                { "provider": "groq", "model": null, "apiKey": "g3", "baseUrl": null },
                { "provider": "gemini", "model": null, "apiKey": "m1", "baseUrl": null },
            ])
        );
    }

    #[test]
    fn migration_only_takes_the_keys_that_exist() {
        let only_gemini = Memory::with_legacy(None, Some("m1"), &[]);
        assert_eq!(ensure_initialised(&only_gemini).unwrap().len(), 1);
        let none = Memory::with_legacy(None, None, &[]);
        assert!(ensure_initialised(&none).unwrap().is_empty());
        assert!(env_json(&none).unwrap().is_none());
        let blank = Memory::with_legacy(Some("  "), Some(""), &[]);
        assert!(ensure_initialised(&blank).unwrap().is_empty());
    }

    #[test]
    fn migration_runs_once_and_never_again_even_after_everything_is_removed() {
        let memory = Memory::with_legacy(Some("g1"), Some("m1"), &[]);
        ensure_initialised(&memory).unwrap();
        ensure_initialised(&memory).unwrap();
        assert_eq!(*memory.saves.borrow(), 1);
        save_entries(&memory, &[], counter()).unwrap();
        assert!(list_entries(&memory).unwrap().is_empty());
        assert!(env_json(&memory).unwrap().is_none());
        assert_eq!(memory.key("groq"), None);
    }

    #[test]
    fn migration_is_repeatable_after_an_interrupted_run() {
        let memory = Memory::with_legacy(Some("g1"), Some("m1"), &["g2"]);
        memory.key_set("groq", "g1").unwrap();
        let first = ensure_initialised(&memory).unwrap();
        assert_eq!(memory.keys.borrow().len(), 3);
        assert_eq!(first.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>(), vec!["groq", "groq-extra-1", "gemini"]);
    }

    #[test]
    fn a_corrupt_list_is_an_error_not_a_reason_to_migrate_again() {
        struct Corrupt;
        impl Backend for Corrupt {
            fn load_list(&self) -> Result<Option<Vec<StoredProvider>>, String> {
                Err("broken".into())
            }
            fn save_list(&self, _: &[StoredProvider]) -> Result<(), String> {
                panic!("must not overwrite")
            }
            fn key_get(&self, _: &str) -> Result<Option<String>, String> {
                Ok(None)
            }
            fn key_set(&self, _: &str, _: &str) -> Result<(), String> {
                panic!("must not write keys")
            }
            fn key_clear(&self, _: &str) -> Result<(), String> {
                Ok(())
            }
            fn legacy_keys(&self) -> Result<LegacyKeys, String> {
                Ok(LegacyKeys { groq: Some("g".into()), ..LegacyKeys::default() })
            }
        }
        assert!(ensure_initialised(&Corrupt).is_err());
    }

    #[test]
    fn env_keeps_order_and_null_fields_and_a_keyless_ollama_has_no_key() {
        let memory = Memory::default();
        ensure_initialised(&memory).unwrap();
        let mut ollama = input(None, "ollama", Some("llama3.2"), None);
        ollama.base_url = Some("http://localhost:11434".into());
        save_entries(
            &memory,
            &[input(None, "openai", Some("gpt-5"), Some("sk-1")), ollama, input(None, "groq", None, Some("gsk"))],
            counter(),
        )
        .unwrap();
        assert_eq!(
            env_of(&memory),
            json!([
                { "provider": "openai", "model": "gpt-5", "apiKey": "sk-1", "baseUrl": null },
                { "provider": "ollama", "model": "llama3.2", "apiKey": null, "baseUrl": "http://localhost:11434" },
                { "provider": "groq", "model": null, "apiKey": "gsk", "baseUrl": null },
            ])
        );
    }

    #[test]
    fn an_entry_whose_key_is_missing_is_left_out_of_the_env() {
        let list = vec![
            StoredProvider { id: "a".into(), provider: "openai".into(), model: None, base_url: None },
            StoredProvider { id: "b".into(), provider: "ollama".into(), model: None, base_url: None },
        ];
        let json: serde_json::Value = serde_json::from_str(&build_env(&list, &|_| None)).unwrap();
        assert_eq!(json.as_array().unwrap().len(), 1);
        assert_eq!(json[0]["provider"], "ollama");
    }

    #[test]
    fn saving_validates_provider_address_and_key() {
        let memory = Memory::default();
        let bad = |item: AiProviderInput| save_entries(&memory, &[item], counter()).unwrap_err();
        assert!(bad(input(None, "bard", None, Some("k"))).contains("Unknown AI provider"));
        assert!(bad(input(None, "custom", Some("m"), Some("k"))).contains("server address"));
        assert!(bad(input(None, "openai", None, None)).contains("needs an API key"));
        assert!(bad(input(None, "openai", None, Some("   "))).contains("needs an API key"));
        let mut address = input(None, "ollama", None, None);
        address.base_url = Some("localhost:11434".into());
        assert!(bad(address).contains("http"));
        assert!(bad(input(Some("ghost"), "openai", None, Some("k"))).contains("no longer exists"));
        assert!(memory.list.borrow().as_ref().is_none_or(|list| list.is_empty()));
    }

    #[test]
    fn saving_keeps_replaces_and_removes_keys() {
        let memory = Memory::with_legacy(Some("g1"), Some("m1"), &[]);
        ensure_initialised(&memory).unwrap();
        let saved = save_entries(
            &memory,
            &[input(Some("gemini"), "gemini", Some("gemini-3"), None), input(Some("groq"), "groq", None, Some("g-new")), input(None, "ollama", None, None)],
            counter(),
        )
        .unwrap();
        assert_eq!(saved.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>(), vec!["gemini", "groq", "new1"]);
        assert_eq!(saved[0].model.as_deref(), Some("gemini-3"));
        assert_eq!(memory.key("gemini").as_deref(), Some("m1"));
        assert_eq!(memory.key("groq").as_deref(), Some("g-new"));
        assert!(saved[0].has_key && saved[1].has_key && !saved[2].has_key);
        let saved = save_entries(&memory, &[input(Some("groq"), "groq", None, None)], counter()).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(memory.key("gemini"), None);
        assert_eq!(memory.key("groq").as_deref(), Some("g-new"));
    }

    #[test]
    fn changing_the_provider_drops_the_old_providers_key() {
        let memory = Memory::with_legacy(Some("g1"), None, &[]);
        ensure_initialised(&memory).unwrap();
        let error = save_entries(&memory, &[input(Some("groq"), "openai", None, None)], counter()).unwrap_err();
        assert!(error.contains("OpenAI needs an API key"));
        save_entries(&memory, &[input(Some("groq"), "ollama", None, None)], counter()).unwrap();
        assert_eq!(memory.key("groq"), None);
    }

    #[test]
    fn two_new_entries_get_distinct_ids_and_a_duplicate_id_is_refused() {
        let memory = Memory::default();
        let saved = save_entries(&memory, &[input(None, "openai", None, Some("a")), input(None, "openai", None, Some("b"))], counter()).unwrap();
        assert_ne!(saved[0].id, saved[1].id);
        let twice = [input(Some("new1"), "openai", None, None), input(Some("new1"), "openai", None, None)];
        assert!(save_entries(&memory, &twice, counter()).unwrap_err().contains("twice"));
        assert!(fresh_id().len() == 12 && fresh_id() != fresh_id());
    }

    #[test]
    fn reordering_follows_the_ids_and_keeps_the_rest_at_the_end() {
        let memory = Memory::with_legacy(Some("g1"), Some("m1"), &["g2"]);
        ensure_initialised(&memory).unwrap();
        let order = |entries: Vec<AiProviderEntry>| entries.into_iter().map(|entry| entry.id).collect::<Vec<_>>();
        let reordered = reorder_entries(&memory, &["gemini".into(), "groq".into()]).unwrap();
        assert_eq!(order(reordered), vec!["gemini", "groq", "groq-extra-1"]);
        assert!(reorder_entries(&memory, &["nope".into()]).is_err());
        assert!(reorder_entries(&memory, &["groq".into(), "groq".into()]).is_err());
        assert_eq!(order(list_entries(&memory).unwrap()), vec!["gemini", "groq", "groq-extra-1"]);
    }

    #[test]
    fn testing_uses_the_stored_key_unless_one_is_typed() {
        let memory = Memory::with_legacy(Some("g1"), None, &[]);
        ensure_initialised(&memory).unwrap();
        assert_eq!(resolve_key(&memory, &input(Some("groq"), "groq", None, None)).unwrap().as_deref(), Some("g1"));
        assert_eq!(resolve_key(&memory, &input(Some("groq"), "groq", None, Some(" typed "))).unwrap().as_deref(), Some("typed"));
        assert_eq!(resolve_key(&memory, &input(None, "groq", None, None)).unwrap(), None);
    }

    #[test]
    fn stored_providers_round_trip_in_camel_case() {
        let stored = StoredProvider { id: "a".into(), provider: "custom".into(), model: Some("m".into()), base_url: Some("http://x".into()) };
        let value = json!([stored]);
        assert_eq!(value[0]["baseUrl"], "http://x");
        let back: Vec<StoredProvider> = serde_json::from_value(value).unwrap();
        assert_eq!(back[0], stored);
        let entry: AiProviderInput = serde_json::from_value(json!({ "provider": "groq", "apiKey": "k" })).unwrap();
        assert!(entry.id.is_none() && entry.model.is_none() && entry.api_key.as_deref() == Some("k"));
    }

    struct Locked<'a> {
        inner: &'a Memory,
        failures: std::cell::Cell<u32>,
    }

    impl Backend for Locked<'_> {
        fn load_list(&self) -> Result<Option<Vec<StoredProvider>>, String> {
            self.inner.load_list()
        }
        fn save_list(&self, list: &[StoredProvider]) -> Result<(), String> {
            self.inner.save_list(list)
        }
        fn key_get(&self, id: &str) -> Result<Option<String>, String> {
            self.inner.key_get(id)
        }
        fn key_set(&self, id: &str, key: &str) -> Result<(), String> {
            self.inner.key_set(id, key)
        }
        fn key_clear(&self, id: &str) -> Result<(), String> {
            self.inner.key_clear(id)
        }
        fn legacy_keys(&self) -> Result<LegacyKeys, String> {
            if self.failures.get() > 0 {
                self.failures.set(self.failures.get() - 1);
                return Err("In dark wake, no UI possible".into());
            }
            self.inner.legacy_keys()
        }
    }

    #[test]
    fn a_keychain_that_cannot_be_read_yet_migrates_nothing_and_the_next_read_gives_the_same_ladder() {
        let memory = Memory::with_legacy(Some("g1"), Some("m1"), &["g2"]);
        let backend = Locked { inner: &memory, failures: std::cell::Cell::new(2) };
        assert!(ensure_initialised(&backend).is_err());
        assert!(ensure_initialised(&backend).is_err());
        assert_eq!(*memory.saves.borrow(), 0);
        assert!(memory.list.borrow().is_none());
        assert_eq!(ensure_initialised(&backend).unwrap().len(), 3);
        assert_eq!(
            env_of(&memory),
            json!([
                { "provider": "groq", "model": null, "apiKey": "g1", "baseUrl": null },
                { "provider": "groq", "model": null, "apiKey": "g2", "baseUrl": null },
                { "provider": "gemini", "model": null, "apiKey": "m1", "baseUrl": null },
            ])
        );
    }

    #[tokio::test]
    async fn the_count_is_read_again_until_the_keychain_answers() {
        let attempts = std::cell::Cell::new(0);
        let count = count_when_readable(
            || {
                attempts.set(attempts.get() + 1);
                let answer = if attempts.get() < 3 { Err("locked".to_string()) } else { Ok(3) };
                async move { answer }
            },
            std::time::Duration::from_millis(1),
            std::time::Duration::from_millis(2),
        )
        .await;
        assert_eq!((count, attempts.get()), (3, 3));
    }

    #[tokio::test]
    async fn the_automation_is_not_switched_off_while_the_providers_are_unknown() {
        use crate::automation::config::AutomationConfig;
        use crate::automation::history::HistoryStore;
        use crate::automation::{AutomationState, SavedDays};
        let state = AutomationState::new(AutomationConfig::default(), HistoryStore::new(std::env::temp_dir()), SavedDays::default());
        assert!(state.ai_configured() && state.status().await.ai_configured);
        state.init_ai_providers(0);
        assert!(!state.ai_configured() && !state.status().await.ai_configured);
        state.set_ai_providers(3).await;
        assert!(state.ai_configured() && state.status().await.ai_configured);
        let unknown = AutomationState::new(AutomationConfig::default(), HistoryStore::new(std::env::temp_dir()), SavedDays::default());
        unknown.set_ai_providers(0).await;
        assert!(!unknown.ai_configured());
    }
}

use crate::automation::agent::retry_twice;

pub struct RustAgent {
    app: tauri::AppHandle,
}

impl RustAgent {
    pub fn new(app: tauri::AppHandle) -> Self {
        Self { app }
    }

    fn keys(&self) -> Result<Vec<(&'static str, String)>, crate::automation::agent::AgentError> {
        crate::automation::agent::provider_env(&self.app)
    }
}

impl crate::automation::agent::AgentRunner for RustAgent {
    fn run_sun(&self, input: crate::automation::agent::SunInput) -> futures_util::future::BoxFuture<'_, Result<crate::automation::agent::SunInfo, crate::automation::agent::AgentError>> {
        Box::pin(async move { tasks::sun::run(&input) })
    }

    fn run_night(&self, input: crate::automation::agent::NightInput) -> futures_util::future::BoxFuture<'_, Result<crate::automation::agent::NightPlan, crate::automation::agent::AgentError>> {
        let keys = self.keys();
        Box::pin(async move {
            let keys = keys?;
            retry_twice("night", || tasks::night::run(&input, &keys)).await
        })
    }

    fn run_day(&self, input: crate::automation::agent::DayInput) -> futures_util::future::BoxFuture<'_, Result<crate::automation::agent::DayDecision, crate::automation::agent::AgentError>> {
        let keys = self.keys();
        Box::pin(async move {
            let keys = keys?;
            retry_twice("day", || tasks::day::run(&input, &keys)).await
        })
    }

    fn run_loads(&self, input: crate::automation::agent::LoadsAiInput) -> futures_util::future::BoxFuture<'_, Result<crate::automation::agent::LoadsDecision, crate::automation::agent::AgentError>> {
        let keys = self.keys();
        Box::pin(async move {
            let keys = keys?;
            retry_twice("loads", || tasks::loads::run(&input, &keys)).await
        })
    }
}
