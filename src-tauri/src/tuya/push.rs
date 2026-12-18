//! Tuya Message Service (Pulsar) listener. It only wakes the guard: each
//! message is decrypted, and if it mentions a guarded sensor or its motor the
//! runner re-checks the real state through the API straight away.

use std::sync::atomic::Ordering;
use std::time::Duration;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::StreamExt;
use md5::{Digest, Md5};
use pulsar::{Authentication, ConsumerOptions, DeserializeMessage, Payload, Pulsar, SubType, TokioExecutor};
use serde_json::Value;

use tauri::{AppHandle, Emitter};

use super::TuyaState;

const RETRY_MIN: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(300);

fn server_for(region: &str) -> Option<&'static str> {
    match region {
        "eu" => Some("pulsar+ssl://mqe.tuyaeu.com:7285/"),
        "india" => Some("pulsar+ssl://mqe.tuyain.com:7285/"),
        "us" => Some("pulsar+ssl://mqe.tuyaus.com:7285/"),
        "cn" => Some("pulsar+ssl://mqe.tuyacn.com:7285/"),
        _ => None,
    }
}

fn md5_hex(text: &str) -> String {
    hex::encode(Md5::digest(text.as_bytes()))
}

fn password(access_id: &str, access_key: &str) -> String {
    md5_hex(&format!("{access_id}{}", md5_hex(access_key)))[8..24].to_string()
}

fn decrypt(access_key: &str, encoded: &str, gcm: bool) -> Option<String> {
    if !gcm || access_key.len() < 24 {
        return None;
    }
    let raw = STANDARD.decode(encoded).ok()?;
    if raw.len() < 28 {
        return None;
    }
    let cipher = Aes128Gcm::new_from_slice(access_key[8..24].as_bytes()).ok()?;
    // Nonce first, then ciphertext followed by the 16-byte tag, which is the layout aes-gcm expects.
    let plain = cipher.decrypt(Nonce::from_slice(&raw[..12]), &raw[12..]).ok()?;
    String::from_utf8(plain).ok()
}

struct Raw {
    data: Vec<u8>,
    gcm: bool,
}

impl DeserializeMessage for Raw {
    type Output = Raw;
    fn deserialize_message(payload: &Payload) -> Raw {
        let gcm = payload.metadata.properties.iter().any(|p| p.key == "em" && p.value == "aes_gcm");
        Raw { data: payload.data.clone(), gcm }
    }
}

pub fn spawn(state: TuyaState, app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut delay = RETRY_MIN;
        loop {
            let started = std::time::Instant::now();
            if let Err(error) = listen(&state, &app).await {
                state.push_up.store(false, Ordering::Relaxed);
                state.log("push", format!("live updates unavailable: {error}")).await;
            }
            if started.elapsed() > Duration::from_secs(120) {
                delay = RETRY_MIN;
            }
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(RETRY_MAX);
        }
    });
}

async fn listen(state: &TuyaState, app: &AppHandle) -> Result<(), String> {
    // Wait until there is something to listen for and credentials to use.
    let (region, access_id, access_key) = loop {
        let config = state.config.lock().await.clone();
        let key = state.secret.lock().await.clone();
        if !config.access_id.is_empty() && !key.is_empty() && !config.devices.is_empty() {
            break (config.region, config.access_id, key);
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    };
    let server = server_for(&region).ok_or("this data center has no known message server")?;
    let auth = Authentication {
        name: "auth1".into(),
        data: format!(r#"{{"username":"{access_id}","password":"{}"}}"#, password(&access_id, &access_key)).into_bytes(),
    };
    let client = Pulsar::builder(server, TokioExecutor).with_auth(auth).build().await.map_err(|e| e.to_string())?;
    let mut consumer = client
        .consumer()
        .with_topic(format!("{access_id}/out/event"))
        .with_subscription(format!("{access_id}-sub"))
        .with_subscription_type(SubType::Failover)
        .with_options(ConsumerOptions::default())
        .build::<Raw>()
        .await
        .map_err(|e| e.to_string())?;
    state.push_up.store(true, Ordering::Relaxed);
    state.log("push", "live updates connected").await;

    while let Some(message) = consumer.next().await {
        let message = message.map_err(|e| e.to_string())?;
        let raw = message.deserialize();
        consumer.ack(&message).await.map_err(|e| e.to_string())?;
        let json = serde_json::from_slice::<Value>(&raw.data).ok();
        let text = json
            .as_ref()
            .and_then(|v| v.get("data").and_then(Value::as_str))
            .and_then(|data| decrypt(&access_key, data, raw.gcm))
            .unwrap_or_default();
        // How long the message took to reach us, to tell live delivery from a backlog.
        let lag = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("ts").and_then(Value::as_i64))
            .map(|ts| format!("{:.1}s after the event", (chrono::Utc::now().timestamp_millis() - ts) as f64 / 1000.0))
            .unwrap_or_else(|| "no timestamp".into());
        let shown: String = text.chars().take(300).collect();
        state.log("push", format!("message ({lag}): {shown}")).await;

        let config = state.config.lock().await.clone();
        if config.devices.iter().any(|device| text.contains(&device.id)) {
            let _ = app.emit("tuya://changed", ());
        }
        let relevant = config.devices.iter().filter(|d| d.tank_sensor.is_some()).any(|motor| {
            text.contains(&motor.id) || motor.tank_sensor.as_deref().is_some_and(|sensor| text.contains(sensor))
        });
        if relevant {
            state.wake.notify_one();
        }
    }
    Err("connection closed".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes_gcm::aead::AeadCore;

    #[test]
    fn gcm_round_trip() {
        let key = "abcdefgh0123456789ABCDEFghij";
        let cipher = Aes128Gcm::new_from_slice(key[8..24].as_bytes()).unwrap();
        let nonce = Aes128Gcm::generate_nonce(&mut aes_gcm::aead::OsRng);
        let mut raw = nonce.to_vec();
        raw.extend(cipher.encrypt(&nonce, b"{\"devId\":\"x\"}".as_ref()).unwrap());
        assert_eq!(decrypt(key, &STANDARD.encode(raw), true).as_deref(), Some("{\"devId\":\"x\"}"));
    }

    #[test]
    fn password_is_sixteen_chars() {
        assert_eq!(password("id", "key").len(), 16);
    }
}
