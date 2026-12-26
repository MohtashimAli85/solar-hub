//! Test harness, built only with `--features e2e`: the real backend with no window, talking to a pretend house on loopback.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::extract::Query;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::battery::BatteryState;
use crate::device_services::PhoneMode;

pub const SIM: &str = "http://127.0.0.1:18790";
const CONTROL: &str = "127.0.0.1:18788";
const IDENTIFIER: &str = "local.solarhub.e2e";
const OUTSIDE: &str = "192.0.2.1:80";

type Answer = Box<dyn FnOnce(Option<bool>) + Send>;

struct Notice {
    title: String,
    body: String,
    buttons: Option<(&'static str, &'static str)>,
    answer: Option<Answer>,
}

static SECRETS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
static NOTICES: Mutex<Vec<Notice>> = Mutex::new(Vec::new());
static BATTERY_CONNECTED: AtomicBool = AtomicBool::new(false);

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn keychain_get(account: &str) -> Result<Option<String>, String> {
    Ok(locked(&SECRETS).as_ref().and_then(|secrets| secrets.get(account).cloned()))
}

pub(crate) fn keychain_set(account: &str, value: &str) -> Result<(), String> {
    locked(&SECRETS).get_or_insert_with(HashMap::new).insert(account.into(), value.into());
    Ok(())
}

pub(crate) fn keychain_clear(account: &str) -> Result<(), String> {
    if let Some(secrets) = locked(&SECRETS).as_mut() {
        secrets.remove(account);
    }
    Ok(())
}

pub(crate) fn notified(title: &str, body: &str) {
    tracing::info!("e2e notification: {title}: {body}");
    locked(&NOTICES).push(Notice { title: title.into(), body: body.into(), buttons: None, answer: None });
}

pub(crate) fn asked(title: &str, body: &str, buttons: (&'static str, &'static str), answer: Answer) {
    tracing::info!("e2e question: {title}: {body}");
    locked(&NOTICES).push(Notice { title: title.into(), body: body.into(), buttons: Some(buttons), answer: Some(answer) });
}

pub(crate) fn battery_connected() -> bool {
    BATTERY_CONNECTED.load(Ordering::SeqCst)
}

fn require_sandbox(owner_home: &Path) {
    let outside: SocketAddr = OUTSIDE.parse().expect("address");
    match TcpStream::connect_timeout(&outside, Duration::from_millis(500)) {
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {}
        other => panic!("refusing to start: the network outside this computer is not blocked ({other:?}); use run.sh"),
    }
    match std::fs::read_dir(owner_home) {
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {}
        _ => panic!("refusing to start: the home folder is readable; use run.sh"),
    }
}

fn require_loopback(what: &str, address: &str) {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or_default();
    let host = authority.rsplit_once(':').map_or(authority, |(host, _)| host);
    let loopback = host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    assert!(loopback, "refusing to start: {what} is {address:?}, not a loopback address");
}

fn stored(data: &Path, name: &str) -> Value {
    std::fs::read(data.join(name)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or(Value::Null)
}

fn require_loopback_setup(data: &Path) {
    require_loopback("the simulator", SIM);
    let automation = stored(data, "automation.json");
    if let Some(host) = automation["config"]["geyser_esp32_host"].as_str().filter(|host| !host.is_empty()) {
        require_loopback("the geyser remote", host);
    }
    for provider in stored(data, "ai.json")["providers"].as_array().into_iter().flatten() {
        require_loopback("an AI provider", provider["baseUrl"].as_str().unwrap_or("(its default server)"));
    }
    for name in ["tuya.json", "watchpower.json"] {
        assert!(!data.join(name).exists(), "refusing to start: {name} holds a cloud account");
    }
}

fn block_proxied_traffic() {
    for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"] {
        std::env::set_var(name, "http://127.0.0.1:1");
    }
    for name in ["NO_PROXY", "no_proxy"] {
        std::env::set_var(name, "127.0.0.1,localhost");
    }
}

fn path_from_env(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("{name} is not set; use run.sh")))
}

pub fn run() {
    let root = path_from_env("SOLAR_E2E_ROOT");
    let owner_home = path_from_env("SOLAR_E2E_OWNER_HOME");
    assert!(root.starts_with("/private/tmp"), "the harness data must be a throwaway folder under /private/tmp");
    std::env::set_var("HOME", &root);
    block_proxied_traffic();
    require_sandbox(&owner_home);
    let data = root.join("Library/Application Support").join(IDENTIFIER);
    require_loopback_setup(&data);
    *locked(&SECRETS) = serde_json::from_value(stored(&root, "secrets.json")).ok();

    let mut context = tauri::generate_context!(test = true);
    let config = context.config_mut();
    config.identifier = IDENTIFIER.into();
    config.app.windows.clear();
    config.build.frontend_dist = Some(tauri::utils::config::FrontendDist::Directory(root.join("ui")));

    tauri::Builder::default()
        .plugin(tauri_plugin_store::Builder::default().build())
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Prohibited);
            let handle = crate::start_logging(app);
            let paths = handle.path();
            let data_dir = paths.app_data_dir()?;
            let documents = paths.document_dir()?;
            for dir in [&data_dir, &documents, &paths.app_log_dir()?] {
                assert!(dir.starts_with(&root), "refusing to start: {} is outside the throwaway folder", dir.display());
            }
            crate::ai::llm::set_key_state_dir(data_dir);
            crate::start_core(app, &handle, documents.join("Solar Hub E2E"), PhoneMode::Standalone);
            let remote = crate::remote::RemoteState::new(crate::storage::load_remote_config(&handle).unwrap_or_default());
            app.manage(remote.clone());
            let remote_app = handle.clone();
            tauri::async_runtime::spawn(async move { remote.start(&remote_app).await });
            tauri::async_runtime::spawn(feed_battery(handle.clone()));
            tauri::async_runtime::spawn(control(handle.clone()));
            Ok(())
        })
        .build(context)
        .expect("could not build the harness app")
        .run(|_, event| {
            if let tauri::RunEvent::Exit = event {
                tracing::info!("e2e: the app quit");
            }
        });
}

async fn feed_battery(app: AppHandle) {
    let client = reqwest::Client::new();
    let state = app.state::<BatteryState>().inner().clone();
    loop {
        let reply = match client.get(format!("{SIM}/battery")).send().await {
            Ok(response) => response.json::<Value>().await.ok(),
            Err(_) => None,
        };
        let connected = reply.as_ref().is_some_and(|reply| reply["connected"].as_bool() == Some(true));
        BATTERY_CONNECTED.store(connected, Ordering::SeqCst);
        if let Some(reply) = reply.filter(|_| connected) {
            {
                let mut meta = state.inner.meta.lock().await;
                meta.device_id = "sim-bms".into();
                meta.device_name = "Sim BMS".into();
            }
            for frame in reply["frames"].as_array().into_iter().flatten() {
                if let Some(bytes) = frame.as_str().and_then(|text| hex::decode(text).ok()) {
                    crate::battery::manager::e2e_frame(&state, &app, &bytes).await;
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn control(app: AppHandle) {
    let router = Router::new()
        .route("/isolation", get({
            let app = app.clone();
            move || async move {
                Json(json!({
                    "data": app.path().app_data_dir().ok(),
                    "logs": app.path().app_log_dir().ok(),
                    "documents": app.path().document_dir().ok(),
                    "now": chrono::Local::now().to_rfc3339(),
                }))
            }
        }))
        .route("/notices", get(|| async {
            let list: Vec<Value> = locked(&NOTICES)
                .iter()
                .map(|notice| {
                    json!({"title": notice.title, "body": notice.body, "buttons": notice.buttons, "waiting": notice.answer.is_some()})
                })
                .collect();
            Json(list)
        }))
        .route("/answer", post(|Query(query): Query<HashMap<String, String>>| async move {
            let index: usize = query.get("index").and_then(|index| index.parse().ok()).unwrap_or_default();
            let answer = locked(&NOTICES).get_mut(index).and_then(|notice| notice.answer.take());
            let answered = answer.is_some();
            if let Some(answer) = answer {
                answer(query.get("yes").map(|yes| yes == "true"));
            }
            Json(json!({"answered": answered}))
        }))
        .route("/quit", post({
            let app = app.clone();
            move || async move {
                let asked = app.clone();
                let held = tokio::task::spawn_blocking(move || crate::quit::hold(&asked)).await.unwrap_or_default();
                let prompt = app.state::<crate::quit::QuitGate>().current();
                if let Some(prompt) = &prompt {
                    crate::quit::quit_dialog_shown(app.state(), prompt.id);
                }
                Json(json!({"held": held, "prompt": prompt}))
            }
        }))
        .route("/quit/stay", post({
            let app = app.clone();
            move || async move { crate::quit::stay_open(app.state()) }
        }))
        .route("/quit/anyway", post({
            let app = app.clone();
            move || async move { crate::quit::quit_anyway(app.clone()) }
        }))
        .route("/quit/make-safe", post({
            let app = app.clone();
            move || async move {
                Json(crate::quit::make_safe_and_quit(app.clone(), app.state(), app.state(), app.state()).await)
            }
        }));
    match tokio::net::TcpListener::bind(CONTROL).await {
        Ok(listener) => {
            if let Err(error) = axum::serve(listener, router).await {
                tracing::warn!("e2e control server stopped: {error}");
            }
        }
        Err(error) => tracing::warn!("e2e control server could not listen: {error}"),
    }
}
