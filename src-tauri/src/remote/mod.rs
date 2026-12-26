pub mod commands;
pub mod discover;
mod routes;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::AppHandle;
use tokio::sync::{watch, Mutex};

use crate::storage::save_remote_config;

pub const DEFAULT_PORT: u16 = 8787;
const MAX_PIN_ATTEMPTS: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(60);
const STOP_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_PHONE_NAME: usize = 40;
const LEGACY_PHONE_NAME: &str = "Phone (paired before names)";

fn default_port() -> u16 {
    DEFAULT_PORT
}

fn new_pin() -> String {
    format!("{:06}", rand::thread_rng().gen_range(0..1_000_000))
}

fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PairedPhone {
    pub token_hash: String,
    pub name: String,
    pub paired_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PhoneInfo {
    pub id: String,
    pub name: String,
    pub paired_at: Option<i64>,
    pub last_seen: Option<i64>,
}

fn phone_id(token_hash: &str) -> String {
    token_hash.chars().take(16).collect()
}

fn clean_phone_name(name: Option<&str>) -> String {
    name.unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_PHONE_NAME)
        .collect::<String>()
        .trim()
        .to_string()
}

fn phone_list(config: &RemoteConfig, last_seen: &HashMap<String, i64>) -> Vec<PhoneInfo> {
    let legacy = config.token_hashes.iter().map(|hash| (hash, LEGACY_PHONE_NAME, None));
    let named = config.phones.iter().map(|phone| (&phone.token_hash, phone.name.as_str(), Some(phone.paired_at)));
    legacy
        .chain(named)
        .map(|(hash, name, paired_at)| PhoneInfo {
            id: phone_id(hash),
            name: name.to_string(),
            paired_at,
            last_seen: last_seen.get(hash).copied(),
        })
        .collect()
}

fn forget_phone(config: &mut RemoteConfig, id: &str) -> Vec<String> {
    let mut removed = Vec::new();
    config.token_hashes.retain(|hash| {
        let keep = phone_id(hash) != id;
        if !keep {
            removed.push(hash.clone());
        }
        keep
    });
    config.phones.retain(|phone| {
        let keep = phone_id(&phone.token_hash) != id;
        if !keep {
            removed.push(phone.token_hash.clone());
        }
        keep
    });
    removed
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "new_pin")]
    pub pin: String,
    #[serde(default)]
    pub token_hashes: Vec<String>,
    #[serde(default)]
    pub phones: Vec<PairedPhone>,
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PORT,
            pin: new_pin(),
            token_hashes: Vec::new(),
            phones: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RemoteStatus {
    pub enabled: bool,
    pub running: bool,
    pub port: u16,
    pub pin: String,
    pub urls: Vec<String>,
    pub paired_devices: usize,
    pub phones: Vec<PhoneInfo>,
    pub error: Option<String>,
}

pub enum PairError {
    WrongPin,
    Locked(u64),
    Save(String),
}

struct Server {
    shutdown: watch::Sender<bool>,
    task: tauri::async_runtime::JoinHandle<()>,
}

struct Inner {
    config: RemoteConfig,
    server: Option<Server>,
    error: Option<String>,
    failed_attempts: u32,
    locked_until: Option<Instant>,
    last_seen: HashMap<String, i64>,
}

#[derive(Clone)]
pub struct RemoteState {
    inner: Arc<Mutex<Inner>>,
}

impl RemoteState {
    pub fn new(config: RemoteConfig) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                config,
                server: None,
                error: None,
                failed_attempts: 0,
                locked_until: None,
                last_seen: HashMap::new(),
            })),
        }
    }

    pub async fn enabled(&self) -> bool {
        self.inner.lock().await.config.enabled
    }

    pub async fn status(&self) -> RemoteStatus {
        let inner = self.inner.lock().await;
        let running = inner.server.is_some();
        let urls = if running {
            local_ip_address::local_ip()
                .map(|ip| vec![format!("http://{ip}:{}", inner.config.port)])
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        RemoteStatus {
            enabled: inner.config.enabled,
            running,
            port: inner.config.port,
            pin: inner.config.pin.clone(),
            urls,
            paired_devices: inner.config.token_hashes.len() + inner.config.phones.len(),
            phones: phone_list(&inner.config, &inner.last_seen),
            error: inner.error.clone(),
        }
    }

    pub async fn start(&self, app: &AppHandle) {
        self.stop().await;
        let port = self.inner.lock().await.config.port;
        let host = if cfg!(feature = "e2e") { "127.0.0.1" } else { "0.0.0.0" };
        let listener = match tokio::net::TcpListener::bind((host, port)).await {
            Ok(listener) => listener,
            Err(error) => {
                tracing::warn!("phone access could not listen on port {port}: {error}");
                self.inner.lock().await.error = Some(format!("Could not open port {port}: {error}"));
                return;
            }
        };
        let (shutdown, shutdown_rx) = watch::channel(false);
        let router = routes::router(routes::Ctx {
            app: app.clone(),
            remote: self.clone(),
            shutdown: shutdown_rx.clone(),
        });
        let mut stop_signal = shutdown_rx;
        let task = tauri::async_runtime::spawn(async move {
            let result = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = stop_signal.wait_for(|stop| *stop).await;
                })
                .await;
            if let Err(error) = result {
                tracing::warn!("phone access server stopped: {error}");
            }
        });
        tracing::info!("phone access listening on port {port}");
        let mut inner = self.inner.lock().await;
        inner.error = None;
        inner.server = Some(Server { shutdown, task });
    }

    pub async fn stop(&self) {
        let server = self.inner.lock().await.server.take();
        if let Some(server) = server {
            let _ = server.shutdown.send(true);
            if tokio::time::timeout(STOP_TIMEOUT, server.task).await.is_err() {
                tracing::warn!("phone access server did not stop in time");
            }
        }
    }

    pub async fn set_enabled(&self, app: &AppHandle, enabled: bool) -> Result<RemoteStatus, String> {
        let config = {
            let mut inner = self.inner.lock().await;
            inner.config.enabled = enabled;
            inner.config.clone()
        };
        save_remote_config(app, &config)?;
        if enabled {
            self.start(app).await;
        } else {
            self.stop().await;
            self.inner.lock().await.error = None;
        }
        Ok(self.status().await)
    }

    pub async fn regenerate_pin(&self, app: &AppHandle) -> Result<RemoteStatus, String> {
        let (config, running) = {
            let mut inner = self.inner.lock().await;
            inner.config.pin = new_pin();
            inner.config.token_hashes.clear();
            inner.config.phones.clear();
            inner.last_seen.clear();
            inner.failed_attempts = 0;
            inner.locked_until = None;
            (inner.config.clone(), inner.server.is_some())
        };
        save_remote_config(app, &config)?;
        if running {
            self.start(app).await;
        }
        Ok(self.status().await)
    }

    pub async fn remove_phone(&self, app: &AppHandle, id: &str) -> Result<RemoteStatus, String> {
        let config = {
            let mut inner = self.inner.lock().await;
            let removed = forget_phone(&mut inner.config, id);
            for hash in removed {
                inner.last_seen.remove(&hash);
            }
            inner.config.clone()
        };
        save_remote_config(app, &config)?;
        Ok(self.status().await)
    }

    pub async fn pair(&self, app: &AppHandle, pin: &str, name: Option<&str>) -> Result<String, PairError> {
        let config = {
            let mut inner = self.inner.lock().await;
            let now = Instant::now();
            if let Some(until) = inner.locked_until {
                if until > now {
                    return Err(PairError::Locked((until - now).as_secs().max(1)));
                }
                inner.locked_until = None;
                inner.failed_attempts = 0;
            }
            if pin != inner.config.pin {
                inner.failed_attempts += 1;
                if inner.failed_attempts >= MAX_PIN_ATTEMPTS {
                    inner.locked_until = Some(now + LOCKOUT);
                }
                return Err(PairError::WrongPin);
            }
            inner.failed_attempts = 0;
            let token = hex::encode(rand::thread_rng().gen::<[u8; 32]>());
            let mut name = clean_phone_name(name);
            if name.is_empty() {
                name = format!("Phone {}", inner.config.token_hashes.len() + inner.config.phones.len() + 1);
            }
            inner.config.phones.push(PairedPhone {
                token_hash: hash_token(&token),
                name,
                paired_at: chrono::Utc::now().timestamp(),
            });
            (inner.config.clone(), token)
        };
        save_remote_config(app, &config.0).map_err(PairError::Save)?;
        Ok(config.1)
    }

    pub async fn is_authorized(&self, token: Option<&str>) -> bool {
        let Some(token) = token.filter(|token| !token.is_empty()) else {
            return false;
        };
        let hash = hash_token(token);
        let mut inner = self.inner.lock().await;
        let known = inner.config.token_hashes.contains(&hash)
            || inner.config.phones.iter().any(|phone| phone.token_hash == hash);
        if known {
            inner.last_seen.insert(hash, chrono::Utc::now().timestamp());
        }
        known
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> RemoteConfig {
        RemoteConfig {
            token_hashes: vec!["aaaaaaaaaaaaaaaaaaaa".into()],
            phones: vec![PairedPhone { token_hash: "bbbbbbbbbbbbbbbbbbbb".into(), name: "Pixel 8".into(), paired_at: 10 }],
            ..RemoteConfig::default()
        }
    }

    #[test]
    fn old_configs_without_phones_still_load() {
        let old: RemoteConfig = serde_json::from_str(r#"{"enabled":true,"token_hashes":["x"]}"#).unwrap();
        assert!(old.phones.is_empty());
        assert_eq!(old.token_hashes, vec!["x".to_string()]);
    }

    #[test]
    fn old_tokens_are_listed_with_a_plain_name() {
        let list = phone_list(&config(), &HashMap::new());
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, LEGACY_PHONE_NAME);
        assert_eq!(list[0].paired_at, None);
        assert_eq!(list[1].name, "Pixel 8");
        assert_eq!(list[1].paired_at, Some(10));
    }

    #[test]
    fn removing_a_phone_revokes_only_that_token() {
        let mut config = config();
        let id = phone_id("bbbbbbbbbbbbbbbbbbbb");
        assert_eq!(forget_phone(&mut config, &id), vec!["bbbbbbbbbbbbbbbbbbbb".to_string()]);
        assert!(config.phones.is_empty());
        assert_eq!(config.token_hashes.len(), 1);
        assert!(forget_phone(&mut config, &id).is_empty());
        assert_eq!(forget_phone(&mut config, &phone_id("aaaaaaaaaaaaaaaaaaaa")).len(), 1);
        assert!(config.token_hashes.is_empty());
    }

    #[test]
    fn phone_names_are_cleaned() {
        assert_eq!(clean_phone_name(Some("  Pixel\n 8 ")), "Pixel 8");
        assert_eq!(clean_phone_name(None), "");
        assert_eq!(clean_phone_name(Some(&"x".repeat(100))).chars().count(), MAX_PHONE_NAME);
    }
}
