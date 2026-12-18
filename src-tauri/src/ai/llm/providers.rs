use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub provider: String,
    pub model: Option<String>,
    pub api_key: Option<String>,
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rung {
    pub provider: String,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub timeout_ms: Option<u64>,
    pub keys: Vec<Option<String>>,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub provider: String,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub timeout_ms: Option<u64>,
    pub api_key: Option<String>,
    pub key_index: usize,
    pub slot: String,
}

#[derive(Debug, Clone)]
struct RungDef {
    model: Option<&'static str>,
    slot: usize,
    timeout_ms: Option<u64>,
    loads: bool,
    loads_slot: Option<usize>,
}

fn default_rungs(provider: &str) -> Vec<RungDef> {
    match provider {
        "groq" => vec![
            RungDef { model: Some("openai/gpt-oss-120b"), slot: 0, timeout_ms: Some(20_000), loads: true, loads_slot: Some(0) },
            RungDef { model: Some("openai/gpt-oss-20b"), slot: 4, timeout_ms: None, loads: true, loads_slot: Some(5) },
        ],
        "gemini" => vec![
            RungDef { model: Some("gemini-3.8-flash"), slot: 1, timeout_ms: None, loads: true, loads_slot: Some(1) },
            RungDef { model: Some("gemini-3.5-flash-lite"), slot: 2, timeout_ms: None, loads: false, loads_slot: None },
            RungDef { model: Some("gemini-3.1-flash-lite"), slot: 3, timeout_ms: None, loads: false, loads_slot: None },
            RungDef { model: Some("gemini-3.7-flash"), slot: 5, timeout_ms: None, loads: true, loads_slot: Some(2) },
            RungDef { model: Some("gemini-3.6-flash"), slot: 6, timeout_ms: None, loads: true, loads_slot: Some(3) },
            RungDef { model: Some("gemini-3.5-flash"), slot: 7, timeout_ms: None, loads: true, loads_slot: Some(4) },
            RungDef { model: Some("gemma-4-26b-a4b-it"), slot: 8, timeout_ms: None, loads: false, loads_slot: None },
        ],
        "openai" => vec![
            RungDef { model: Some("gpt-5.4-mini"), slot: 0, timeout_ms: Some(20_000), loads: false, loads_slot: None },
            RungDef { model: Some("gpt-5.4-nano"), slot: 4, timeout_ms: Some(20_000), loads: false, loads_slot: None },
        ],
        "anthropic" => vec![
            RungDef { model: Some("claude-sonnet-5-5"), slot: 0, timeout_ms: Some(20_000), loads: false, loads_slot: None },
            RungDef { model: Some("claude-haiku-5-5"), slot: 4, timeout_ms: None, loads: false, loads_slot: None },
        ],
        "mistral" => vec![
            RungDef { model: Some("mistral-small-latest"), slot: 0, timeout_ms: None, loads: false, loads_slot: None },
            RungDef { model: Some("mistral-medium-latest"), slot: 4, timeout_ms: None, loads: false, loads_slot: None },
        ],
        "deepseek" => vec![
            RungDef { model: Some("deepseek-v4-flash"), slot: 0, timeout_ms: Some(20_000), loads: false, loads_slot: None },
            RungDef { model: Some("deepseek-v4-pro"), slot: 4, timeout_ms: Some(30_000), loads: false, loads_slot: None },
        ],
        "xai" => vec![
            RungDef { model: Some("grok-4-1-fast-non-reasoning"), slot: 0, timeout_ms: None, loads: false, loads_slot: None },
            RungDef { model: Some("grok-4-1-fast-reasoning"), slot: 4, timeout_ms: Some(20_000), loads: false, loads_slot: None },
        ],
        "openrouter" => vec![
            RungDef { model: Some("openai/gpt-5.4-mini"), slot: 0, timeout_ms: Some(20_000), loads: false, loads_slot: None },
            RungDef { model: Some("google/gemini-3.5-flash"), slot: 4, timeout_ms: None, loads: false, loads_slot: None },
        ],
        "ollama" => vec![RungDef { model: None, slot: 0, timeout_ms: Some(30_000), loads: false, loads_slot: None }],
        "lmstudio" => vec![RungDef { model: None, slot: 0, timeout_ms: Some(30_000), loads: false, loads_slot: None }],
        "custom" => vec![RungDef { model: None, slot: 0, timeout_ms: Some(20_000), loads: false, loads_slot: None }],
        _ => vec![],
    }
}

const PROVIDER_IDS: &[&str] = &[
    "groq", "gemini", "openai", "anthropic", "mistral", "deepseek", "xai", "openrouter", "ollama", "lmstudio", "custom",
];

fn base_url_default(provider: &str) -> Option<&'static str> {
    match provider {
        "openrouter" => Some("https://openrouter.ai/api/v1"),
        "ollama" => Some("http://localhost:11434/v1"),
        "lmstudio" => Some("http://localhost:1234/v1"),
        _ => None,
    }
}

fn keyless(provider: &str) -> bool {
    matches!(provider, "ollama" | "lmstudio" | "custom")
}

fn filtered_by_loads(provider: &str) -> bool {
    matches!(provider, "groq" | "gemini")
}

fn clean(value: Option<&str>) -> Option<String> {
    let text = value?.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

pub fn normalize_entry(raw: &serde_json::Value) -> Option<Entry> {
    let obj = raw.as_object()?;
    let provider = clean(obj.get("provider").and_then(serde_json::Value::as_str))?.to_lowercase();
    if !PROVIDER_IDS.contains(&provider.as_str()) {
        return None;
    }
    let base = clean(obj.get("baseUrl").and_then(serde_json::Value::as_str))
        .or_else(|| base_url_default(&provider).map(str::to_string))
        .map(|value| value.trim_end_matches('/').to_string());
    if provider == "custom" && base.is_none() {
        return None;
    }
    Some(Entry {
        provider,
        model: clean(obj.get("model").and_then(serde_json::Value::as_str)),
        api_key: clean(obj.get("apiKey").and_then(serde_json::Value::as_str)),
        base_url: base,
    })
}

pub fn entries_from_env(env: &HashMap<String, String>) -> Result<Vec<serde_json::Value>, String> {
    let raw = clean(env.get("SOLAR_HUB_AI_PROVIDERS").map(String::as_str));
    if let Some(raw) = raw {
        let parsed: serde_json::Value =
            serde_json::from_str(&raw).map_err(|_| "SOLAR_HUB_AI_PROVIDERS is not valid JSON".to_string())?;
        let list = parsed
            .as_array()
            .ok_or_else(|| "SOLAR_HUB_AI_PROVIDERS must be a JSON array".to_string())?;
        if !list.is_empty() {
            return Ok(list.clone());
        }
    }
    let extra = env
        .get("GROQ_EXTRA_API_KEYS")
        .map(String::as_str)
        .unwrap_or("")
        .split('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();
    let mut out = vec![
        serde_json::json!({"provider": "groq", "model": null, "apiKey": env.get("GROQ_API_KEY").cloned(), "baseUrl": null}),
        serde_json::json!({"provider": "gemini", "model": null, "apiKey": env.get("GEMINI_API_KEY").cloned(), "baseUrl": null}),
    ];
    for key in extra {
        out.push(serde_json::json!({"provider": "groq", "model": null, "apiKey": key, "baseUrl": null}));
    }
    Ok(out)
}

fn hash(text: &str) -> String {
    let mut value: u32 = 5381;
    for ch in text.chars() {
        value = ((value << 5).wrapping_add(value)).wrapping_add(ch as u32);
    }
    format!("{value:x}")
}

#[derive(Debug)]
struct Group {
    entry: Entry,
    position: usize,
    keys: Vec<Option<String>>,
}

pub fn build_ladder(entries: &[serde_json::Value], strong_only: bool) -> Vec<Rung> {
    let mut groups: HashMap<String, Group> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for (position, raw) in entries.iter().enumerate() {
        let Some(entry) = normalize_entry(raw) else { continue };
        let identity = serde_json::to_string(&[
            entry.provider.clone(),
            entry.model.clone().unwrap_or_default(),
            entry.base_url.clone().unwrap_or_default(),
        ])
        .unwrap_or_else(|_| format!("{}|{}|{}", entry.provider, entry.model.clone().unwrap_or_default(), entry.base_url.clone().unwrap_or_default()));
        if !groups.contains_key(&identity) {
            order.push(identity.clone());
            groups.insert(
                identity.clone(),
                Group { entry: entry.clone(), position, keys: Vec::new() },
            );
        }
        let group = groups.get_mut(&identity).unwrap();
        if let Some(key) = entry.api_key.clone() {
            group.keys.push(Some(key));
        } else if keyless(&entry.provider) {
            group.keys.push(None);
        }
    }

    #[derive(Debug)]
    struct Ranked {
        rung: Rung,
        order: usize,
        position: usize,
        index: usize,
    }

    let mut ranked: Vec<Ranked> = Vec::new();
    for identity in &order {
        let Some(group) = groups.get(identity) else { continue };
        let mut seen: HashSet<Option<String>> = HashSet::new();
        let mut keys = Vec::new();
        for key in &group.keys {
            if seen.insert(key.clone()) {
                keys.push(key.clone());
            }
        }
        if keys.is_empty() {
            continue;
        }
        let is_default_builtin = group.entry.model.is_none()
            && (group.entry.base_url.is_none()
                || base_url_default(&group.entry.provider) == group.entry.base_url.as_deref());
        let id = if is_default_builtin {
            group.entry.provider.clone()
        } else {
            format!("{}#{}", group.entry.provider, hash(&format!("{}|{}", group.entry.model.clone().unwrap_or_default(), group.entry.base_url.clone().unwrap_or_default())))
        };
        let base = Rung {
            provider: group.entry.provider.clone(),
            base_url: group.entry.base_url.clone(),
            keys: keys.clone(),
            id: id.clone(),
            model: None,
            timeout_ms: None,
        };
        if let Some(model) = &group.entry.model {
            ranked.push(Ranked {
                rung: Rung { model: Some(model.clone()), ..base },
                order: 0,
                position: group.position,
                index: 0,
            });
            continue;
        }
        let defs = default_rungs(&group.entry.provider);
        for (index, def) in defs.iter().enumerate() {
            if strong_only && filtered_by_loads(&group.entry.provider) && !def.loads {
                continue;
            }
            let order_slot = if strong_only && filtered_by_loads(&group.entry.provider) {
                def.loads_slot.unwrap_or(def.slot)
            } else {
                def.slot
            };
            ranked.push(Ranked {
                rung: Rung {
                    model: def.model.map(str::to_string),
                    timeout_ms: def.timeout_ms,
                    ..base.clone()
                },
                order: order_slot,
                position: group.position,
                index,
            });
        }
    }

    ranked.sort_by(|a, b| {
        a.order
            .cmp(&b.order)
            .then(a.position.cmp(&b.position))
            .then(a.index.cmp(&b.index))
    });
    ranked.into_iter().map(|r| r.rung).collect()
}

pub fn expand_keys(rung: &Rung, turn: u64) -> Vec<Target> {
    let keys: Vec<Target> = rung
        .keys
        .iter()
        .enumerate()
        .map(|(key_index, api_key)| Target {
            provider: rung.provider.clone(),
            model: rung.model.clone(),
            base_url: rung.base_url.clone(),
            timeout_ms: rung.timeout_ms,
            api_key: api_key.clone(),
            key_index,
            slot: format!("{}:{key_index}", rung.id),
        })
        .collect();
    if keys.is_empty() {
        return keys;
    }
    let start = (turn as usize) % keys.len();
    let mut out = Vec::with_capacity(keys.len());
    out.extend_from_slice(&keys[start..]);
    out.extend_from_slice(&keys[..start]);
    out
}

pub fn base_url(target: &Target) -> String {
    target
        .base_url
        .clone()
        .or_else(|| base_url_default(&target.provider).map(str::to_string))
        .unwrap_or_else(|| match target.provider.as_str() {
            "openai" => "https://api.openai.com/v1".to_string(),
            "groq" => "https://api.groq.com/openai/v1".to_string(),
            "mistral" => "https://api.mistral.ai/v1".to_string(),
            "deepseek" => "https://api.deepseek.com".to_string(),
            "xai" => "https://api.x.ai/v1".to_string(),
            "openrouter" => "https://openrouter.ai/api/v1".to_string(),
            "ollama" => "http://localhost:11434/v1".to_string(),
            "lmstudio" => "http://localhost:1234/v1".to_string(),
            "anthropic" => "https://api.anthropic.com/v1".to_string(),
            "gemini" => "https://generativelanguage.googleapis.com/v1beta".to_string(),
            _ => "https://api.openai.com/v1".to_string(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn groq(api_key: Option<&str>, extra: serde_json::Value) -> serde_json::Value {
        let mut obj = json!({"provider": "groq", "model": null, "apiKey": api_key, "baseUrl": null});
        if let (Some(map), Some(extra_map)) = (obj.as_object_mut(), extra.as_object()) {
            for (k, v) in extra_map {
                map.insert(k.clone(), v.clone());
            }
        }
        obj
    }
    fn gemini(api_key: Option<&str>, extra: serde_json::Value) -> serde_json::Value {
        let mut obj = json!({"provider": "gemini", "model": null, "apiKey": api_key, "baseUrl": null});
        if let (Some(map), Some(extra_map)) = (obj.as_object_mut(), extra.as_object()) {
            for (k, v) in extra_map {
                map.insert(k.clone(), v.clone());
            }
        }
        obj
    }
    fn names(ladder: &[Rung]) -> Vec<String> {
        ladder.iter().map(|r| r.model.clone().unwrap_or_default()).collect()
    }

    const OWNER_ORDER: &[&str] = &[
        "openai/gpt-oss-120b",
        "gemini-3.8-flash",
        "gemini-3.5-flash-lite",
        "gemini-3.1-flash-lite",
        "openai/gpt-oss-20b",
        "gemini-3.7-flash",
        "gemini-3.6-flash",
        "gemini-3.5-flash",
        "gemma-4-26b-a4b-it",
    ];

    #[test]
    fn groq_then_gemini_reproduces_the_original_ladder() {
        let ladder = build_ladder(&[groq(Some("g1"), json!({})), gemini(Some("m1"), json!({}))], false);
        assert_eq!(names(&ladder), OWNER_ORDER);
        assert_eq!(ladder[0].timeout_ms, Some(20_000));
        assert_eq!(
            ladder.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec!["groq", "gemini", "gemini", "gemini", "groq", "gemini", "gemini", "gemini", "gemini"]
        );
    }

    #[test]
    fn swapping_the_entries_swaps_who_goes_first_at_a_shared_slot() {
        let openai = json!({"provider": "openai", "model": null, "apiKey": "k", "baseUrl": null});
        let a = build_ladder(&[groq(Some("g1"), json!({})), openai.clone()], false);
        let b = build_ladder(&[openai, groq(Some("g1"), json!({}))], false);
        assert_eq!(names(&a)[0..2].to_vec(), vec!["openai/gpt-oss-120b", "gpt-5.4-mini"]);
        assert_eq!(names(&b)[0..2].to_vec(), vec!["gpt-5.4-mini", "openai/gpt-oss-120b"]);
    }

    #[test]
    fn an_explicit_model_is_a_single_rung_at_slot_zero() {
        let ladder = build_ladder(&[gemini(Some("m1"), json!({})), groq(Some("g1"), json!({"model":"llama-3.3-70b-versatile"}))], false);
        assert_eq!(names(&ladder)[0..2].to_vec(), vec!["llama-3.3-70b-versatile", "gemini-3.8-flash"]);
        assert_eq!(ladder.iter().filter(|r| r.model.as_deref() == Some("llama-3.3-70b-versatile")).count(), 1);
        assert_eq!(ladder.len(), 1 + 7);
        assert_ne!(ladder[1].id, "groq");
    }

    #[test]
    fn extra_keys_of_the_same_provider_join_one_group_in_list_order() {
        let ladder = build_ladder(&[groq(Some("a"), json!({})), gemini(Some("m"), json!({})), groq(Some("b"), json!({})), groq(Some("c"), json!({})), groq(Some("a"), json!({}))], false);
        assert_eq!(names(&ladder), OWNER_ORDER);
        assert_eq!(ladder[0].keys, vec![Some("a".to_string()), Some("b".to_string()), Some("c".to_string())]);
        assert_eq!(ladder[4].keys, vec![Some("a".to_string()), Some("b".to_string()), Some("c".to_string())]);
        assert_eq!(ladder[1].keys, vec![Some("m".to_string())]);
    }

    #[test]
    fn keys_rotate_by_turn_and_keep_the_old_cooling_slot_ids() {
        let ladder = build_ladder(&[groq(Some("a"), json!({})), groq(Some("b"), json!({})), groq(Some("c"), json!({}))], false);
        let rung = &ladder[0];
        let slots0: Vec<String> = expand_keys(rung, 0).into_iter().map(|t| t.slot).collect();
        let keys1: Vec<Option<String>> = expand_keys(rung, 1).into_iter().map(|t| t.api_key).collect();
        let slots4: Vec<String> = expand_keys(rung, 4).into_iter().map(|t| t.slot).collect();
        assert_eq!(slots0, vec!["groq:0", "groq:1", "groq:2"]);
        assert_eq!(keys1, vec![Some("b".to_string()), Some("c".to_string()), Some("a".to_string())]);
        assert_eq!(slots4, vec!["groq:1", "groq:2", "groq:0"]);
    }

    #[test]
    fn providers_that_need_a_key_are_skipped_without_one() {
        assert!(build_ladder(&[groq(None, json!({})), gemini(Some(""), json!({}))], false).is_empty());
        let ladder = build_ladder(&[groq(None, json!({})), gemini(Some("m"), json!({}))], false);
        assert_eq!(names(&ladder)[0], "gemini-3.8-flash");
        assert!(build_ladder(&[json!({"provider":"openai","model":null,"apiKey":null,"baseUrl":null})], false).is_empty());
    }

    #[test]
    fn ollama_and_lmstudio_need_no_key_and_use_their_default_addresses() {
        let ladder = build_ladder(&[json!({"provider":"ollama","model":null,"apiKey":null,"baseUrl":null})], false);
        let ollama = &ladder[0];
        assert_eq!(ollama.base_url.as_deref(), Some("http://localhost:11434/v1"));
        assert_eq!(ollama.keys, vec![None]);
        assert_eq!(ollama.model, None);
        let ladder = build_ladder(&[json!({"provider":"lmstudio","model":"qwen","apiKey":null,"baseUrl":"http://localhost:1234/v1/"})], false);
        let lm = &ladder[0];
        assert_eq!(lm.base_url.as_deref(), Some("http://localhost:1234/v1"));
        assert_eq!(lm.model.as_deref(), Some("qwen"));
    }

    #[test]
    fn custom_needs_a_base_url_and_unknown_providers_are_ignored() {
        assert!(build_ladder(&[json!({"provider":"custom","model":"m","apiKey":"k","baseUrl":null})], false).is_empty());
        assert_eq!(build_ladder(&[json!({"provider":"custom","model":"m","apiKey":null,"baseUrl":"http://x/v1"})], false).len(), 1);
        assert!(build_ladder(&[json!({"provider":"nope","model":null,"apiKey":"k","baseUrl":null})], false).is_empty());
    }

    #[test]
    fn new_providers_use_slots_zero_and_four() {
        let ladder = build_ladder(&[groq(Some("g1"), json!({})), gemini(Some("m1"), json!({})), json!({"provider":"openai","model":null,"apiKey":"k","baseUrl":null})], false);
        assert_eq!(ladder[0].provider, "groq");
        assert_eq!(ladder[1].provider, "openai");
        let idx = ladder.iter().position(|r| r.provider == "openai" && r.model.as_deref() == Some("gpt-5.4-nano")).unwrap();
        assert_eq!(idx, 6);
    }

    #[test]
    fn loads_only_keeps_the_strong_groq_and_gemini_rungs_in_their_own_order() {
        let ladder = build_ladder(&[groq(Some("g1"), json!({})), gemini(Some("m1"), json!({})), json!({"provider":"anthropic","model":null,"apiKey":"k","baseUrl":null})], true);
        assert_eq!(names(&ladder), vec![
            "openai/gpt-oss-120b",
            "claude-sonnet-5-5",
            "gemini-3.8-flash",
            "gemini-3.7-flash",
            "gemini-3.6-flash",
            "gemini-3.5-flash",
            "claude-haiku-5-5",
            "openai/gpt-oss-20b",
        ]);
        let groq_gemini = build_ladder(&[groq(Some("g1"), json!({})), gemini(Some("m1"), json!({}))], true);
        assert_eq!(names(&groq_gemini), vec![
            "openai/gpt-oss-120b",
            "gemini-3.8-flash",
            "gemini-3.7-flash",
            "gemini-3.6-flash",
            "gemini-3.5-flash",
            "openai/gpt-oss-20b",
        ]);
        let explicit = build_ladder(&[gemini(Some("m"), json!({"model":"gemini-3.1-flash-lite"}))], true);
        assert_eq!(names(&explicit), vec!["gemini-3.1-flash-lite"]);
    }

    fn env(map: &[(&str, &str)]) -> HashMap<String, String> {
        map.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn without_solar_hub_ai_providers_the_old_variables_give_groq_gemini_and_the_extra_groq_keys() {
        let entries = entries_from_env(&env(&[("GROQ_API_KEY", "a"), ("GEMINI_API_KEY", "m"), ("GROQ_EXTRA_API_KEYS", "b\n c \n\n")])).unwrap();
        let ladder = build_ladder(&entries, false);
        assert_eq!(names(&ladder), OWNER_ORDER);
        assert_eq!(ladder[0].keys, vec![Some("a".to_string()), Some("b".to_string()), Some("c".to_string())]);
        assert_eq!(ladder[1].keys, vec![Some("m".to_string())]);
    }

    #[test]
    fn an_empty_or_missing_variable_falls_back_a_set_one_wins() {
        assert!(build_ladder(&entries_from_env(&HashMap::new()).unwrap(), false).is_empty());
        let entries = entries_from_env(&env(&[("SOLAR_HUB_AI_PROVIDERS", "[]"), ("GEMINI_API_KEY", "m")])).unwrap();
        let ladder = build_ladder(&entries, false);
        assert_eq!(names(&ladder)[0], "gemini-3.8-flash");
        let set = r#"[{"provider":"mistral","model":null,"apiKey":"k","baseUrl":null}]"#;
        let entries = entries_from_env(&env(&[("SOLAR_HUB_AI_PROVIDERS", set), ("GROQ_API_KEY", "a")])).unwrap();
        let ladder = build_ladder(&entries, false);
        assert_eq!(names(&ladder), vec!["mistral-small-latest", "mistral-medium-latest"]);
        let err = entries_from_env(&env(&[("SOLAR_HUB_AI_PROVIDERS", "{")])).unwrap_err();
        assert!(err.contains("not valid JSON"));
        let err = entries_from_env(&env(&[("SOLAR_HUB_AI_PROVIDERS", "{}")])).unwrap_err();
        assert!(err.contains("JSON array"));
    }
}
