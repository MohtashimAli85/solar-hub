//! Lets any number of devices watch the inverter live. The Wi-Fi module only
//! serves one client, so the Solar Hub apps on the home network elect a leader:
//! it alone connects to the module and broadcasts what it reads once a second;
//! everyone else listens. If the leader goes away, another device takes over.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::net::UdpSocket;
use tokio::time::{interval, sleep};

use super::{lan_ip_towards, LiveSnapshot, LocalSettings, Phase, Role, Shared, FRESH_FOR};

// Tests use another port so a running app on the same machine can't interfere.
const SHARE_PORT: u16 = if cfg!(test) { 18898 } else { 8898 };
const APP_TAG: &str = "solar-hub-live";
const VERSION: u32 = 2;
const MAX_SKEW_MS: i64 = 60_000;
/// How long a device listens before taking the lead when it hears nobody (plus a per-device jitter).
const LEAD_AFTER: Duration = Duration::from_secs(5);
/// How long a silent leader is waited for before another device takes over.
const LOSE_AFTER: Duration = Duration::from_secs(6);
/// A leader that has read nothing for this long hands the lead to someone else.
const GIVE_UP_AFTER: Duration = Duration::from_secs(20);
/// Followers stop waiting for a leader that has read nothing for this long.
const PATIENCE: u64 = 15;
/// After giving up, a device stays a follower this long so a healthier one can lead.
const COOLDOWN: Duration = Duration::from_secs(45);
const SUBNET_REFRESH: Duration = Duration::from_secs(30);

/// What a leader says: who it is and, once it has read the inverter, the reading.
#[derive(Debug, Serialize, Deserialize)]
struct Announce {
    id: u64,
    /// Seconds since the leader last had data, so the others can tell a stuck leader from a starting one.
    #[serde(default)]
    silent_secs: u64,
    snapshot: Option<LiveSnapshot>,
}

/// The datagram on the wire. With a household key set, `sig` is an HMAC over the time and body, so
/// other devices on the network can neither forge readings nor replay old ones.
#[derive(Debug, Serialize, Deserialize)]
struct Envelope {
    app: String,
    v: u32,
    ts: i64,
    #[serde(default)]
    sig: String,
    body: String,
}

struct AbortOnDrop(tauri::async_runtime::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut padded = [0u8; BLOCK];
    if key.len() > BLOCK {
        padded[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        padded[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(padded.map(|byte| byte ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(padded.map(|byte| byte ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

fn sign(key: &str, ts: i64, body: &str) -> String {
    if key.is_empty() {
        return String::new();
    }
    hex::encode(hmac_sha256(key.as_bytes(), format!("{ts}.{body}").as_bytes()))
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

fn plausible(snapshot: &LiveSnapshot) -> bool {
    let v = &snapshot.values;
    let numbers = [
        v.grid_v, v.grid_hz, v.output_v, v.output_hz, v.output_va, v.output_w, v.load_percent, v.battery_v,
        v.battery_discharge_a, v.battery_charge_a, v.battery_soc, v.pv_w[0], v.pv_w[1], v.pv_v[0], v.pv_v[1],
    ];
    snapshot.age_secs.is_finite() && numbers.iter().all(|number| number.is_finite() && number.abs() < 100_000.0)
}

fn encode(key: &str, announce: &Announce, now_ms: i64) -> Option<Vec<u8>> {
    let body = serde_json::to_string(announce).ok()?;
    let envelope = Envelope { app: APP_TAG.into(), v: VERSION, ts: now_ms, sig: sign(key, now_ms, &body), body };
    serde_json::to_vec(&envelope).ok()
}

/// The announcement in a datagram, if it is ours, signed with the same household key and recent.
fn decode(key: &str, data: &[u8], now_ms: i64) -> Option<Announce> {
    let envelope: Envelope = serde_json::from_slice(data).ok()?;
    if envelope.app != APP_TAG || envelope.v != VERSION {
        return None;
    }
    if !key.is_empty() && (envelope.ts - now_ms).abs() > MAX_SKEW_MS {
        return None;
    }
    if !same(&envelope.sig, &sign(key, envelope.ts, &envelope.body)) {
        return None;
    }
    let announce: Announce = serde_json::from_str(&envelope.body).ok()?;
    announce.snapshot.as_ref().is_none_or(plausible).then_some(announce)
}

fn is_home_network(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_link_local() || (cfg!(test) && ip.is_loopback()),
        IpAddr::V6(_) => false,
    }
}

fn snapshot_of(state: &Shared) -> Option<LiveSnapshot> {
    let (at, values) = state.live.as_ref()?;
    (at.elapsed() <= FRESH_FOR).then(|| LiveSnapshot {
        values: values.clone(),
        age_secs: at.elapsed().as_secs_f64(),
        pn: state.collector_pn.clone(),
    })
}

pub(super) async fn run(state: Arc<Mutex<Shared>>, settings: LocalSettings) {
    let socket = match UdpSocket::bind(("0.0.0.0", SHARE_PORT)).await {
        Ok(socket) => socket,
        Err(error) => {
            // Without the sharing port this device just reads the module on its own.
            tracing::warn!("live sharing is off, port {SHARE_PORT} is busy: {error}");
            state.lock().unwrap().role = Role::Leader;
            super::run(state, settings).await;
            return;
        }
    };
    let _ = socket.set_broadcast(true);

    let my_id = state.lock().unwrap().my_id;
    let jitter = Duration::from_millis(my_id % 2000);
    let started = Instant::now();
    let mut last_peer: Option<Instant> = None;
    let mut last_data = Instant::now();
    let mut cooldown_until: Option<Instant> = None;
    let mut _leading: Option<AbortOnDrop> = None;
    let mut targets: Vec<SocketAddr> = vec![SocketAddr::new(Ipv4Addr::BROADCAST.into(), SHARE_PORT)];
    let mut targets_at: Option<Instant> = None;
    let mut tick = interval(Duration::from_secs(1));
    let mut buf = vec![0u8; 4096];

    loop {
        tokio::select! {
            received = socket.recv_from(&mut buf) => {
                let Ok((size, from)) = received else {
                    sleep(Duration::from_millis(200)).await;
                    continue;
                };
                let Some(announce) = decode(&settings.share_key, &buf[..size], chrono::Utc::now().timestamp_millis()) else { continue };
                if announce.id == my_id || !is_home_network(from.ip()) {
                    continue;
                }
                let mut shared = state.lock().unwrap();
                if shared.role == Role::Leader {
                    // A leader with data keeps the lead against one without; otherwise the lower id wins.
                    let mine_works = snapshot_of(&shared).is_some();
                    let theirs_works = announce.snapshot.is_some();
                    let yields = match (mine_works, theirs_works) {
                        (true, false) => false,
                        (false, true) => true,
                        _ => announce.id < my_id,
                    };
                    if !yields {
                        continue;
                    }
                    _leading = None;
                    shared.role = Role::Follower;
                    shared.live = None;
                    shared.phase = Phase::Connecting;
                }
                if announce.snapshot.is_some() || announce.silent_secs <= PATIENCE {
                    last_peer = Some(Instant::now());
                }
                match announce.snapshot {
                    Some(snapshot) => {
                        let age = Duration::from_secs_f64(snapshot.age_secs.clamp(0.0, 60.0));
                        let at = Instant::now().checked_sub(age).unwrap_or_else(Instant::now);
                        shared.collector_pn = snapshot.pn;
                        shared.found_ip = None;
                        shared.publish(snapshot.values, at);
                    }
                    None => {
                        shared.phase = Phase::Connecting;
                        shared.error = Some("Another device is connecting to the inverter".into());
                    }
                }
            }
            _ = tick.tick() => {
                let role = state.lock().unwrap().role;
                if role == Role::Follower {
                    let silent = last_peer.map_or(started.elapsed() > LEAD_AFTER + jitter, |at| at.elapsed() > LOSE_AFTER + jitter);
                    let resting = cooldown_until.is_some_and(|until| Instant::now() < until);
                    if silent && !resting {
                        {
                            let mut shared = state.lock().unwrap();
                            shared.role = Role::Leader;
                            shared.phase = Phase::Connecting;
                            shared.error = None;
                            shared.live = None;
                        }
                        last_peer = None;
                        last_data = Instant::now();
                        _leading = Some(AbortOnDrop(tauri::async_runtime::spawn(super::run(state.clone(), settings.clone()))));
                    }
                    continue;
                }
                let has_data = snapshot_of(&state.lock().unwrap()).is_some();
                if has_data {
                    last_data = Instant::now();
                } else if last_data.elapsed() > GIVE_UP_AFTER {
                    _leading = None;
                    cooldown_until = Some(Instant::now() + COOLDOWN + jitter);
                    let mut shared = state.lock().unwrap();
                    shared.role = Role::Follower;
                    shared.phase = Phase::Retrying;
                    shared.live = None;
                    continue;
                }
                if targets_at.is_none_or(|at| at.elapsed() > SUBNET_REFRESH) {
                    targets_at = Some(Instant::now());
                    if let Ok(me) = lan_ip_towards(Ipv4Addr::new(8, 8, 8, 8)).await {
                        let [a, b, c, _] = me.octets();
                        targets = vec![
                            SocketAddr::new(Ipv4Addr::BROADCAST.into(), SHARE_PORT),
                            SocketAddr::new(Ipv4Addr::new(a, b, c, 255).into(), SHARE_PORT),
                        ];
                    }
                }
                let announce = Announce { id: my_id, silent_secs: last_data.elapsed().as_secs(), snapshot: snapshot_of(&state.lock().unwrap()) };
                if let Some(bytes) = encode(&settings.share_key, &announce, chrono::Utc::now().timestamp_millis()) {
                    for target in &targets {
                        let _ = socket.send_to(&bytes, target).await;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn announce(id: u64) -> Announce {
        Announce { id, silent_secs: 0, snapshot: None }
    }

    #[test]
    fn only_our_own_announcements_are_understood() {
        let now = 1_000_000;
        assert!(decode("", &encode("", &announce(7), now).unwrap(), now).is_some());
        assert!(decode("", b"junk", now).is_none());
        let other_app = br#"{"app":"other","v":2,"ts":1,"sig":"","body":"{\"id\":1,\"snapshot\":null}"}"#;
        assert!(decode("", other_app, now).is_none());
    }

    #[test]
    fn a_household_key_keeps_strangers_and_replays_out() {
        let now = 1_000_000;
        let signed = encode("home key", &announce(7), now).unwrap();
        assert!(decode("home key", &signed, now + 1_000).is_some());
        assert!(decode("wrong key", &signed, now).is_none());
        assert!(decode("home key", &encode("", &announce(7), now).unwrap(), now).is_none());
        assert!(decode("home key", &signed, now + 2 * MAX_SKEW_MS).is_none());
        assert!(decode("", &signed, now).is_none());
    }

    #[test]
    fn absurd_readings_are_ignored() {
        let mut values = super::super::parse_gs("2433,501,2433,501,0437,0372,007,015,000,000,000,000,000,034,000,000,0355,0000,3767,0000,0,2,0,1,1,2,1,0").unwrap();
        values.output_w = 1e12;
        let bad = Announce { id: 1, silent_secs: 0, snapshot: Some(LiveSnapshot { values, age_secs: 0.0, pn: None }) };
        assert!(decode("", &encode("", &bad, 0).unwrap(), 0).is_none());
    }

    #[tokio::test]
    async fn a_follower_shows_what_the_leader_broadcasts() {
        let link = super::super::LocalLink::new();
        link.configure(LocalSettings { enabled: true, dongle_ip: "192.0.2.1".into(), share_key: String::new() });
        sleep(Duration::from_millis(300)).await;
        let values = super::super::parse_gs("2433,501,2433,501,0437,0372,007,015,000,000,000,000,000,034,000,000,0355,0000,3767,0000,0,2,0,1,1,2,1,0").unwrap();
        let announce = Announce {
            id: 0,
            silent_secs: 0,
            snapshot: Some(LiveSnapshot { values, age_secs: 0.5, pn: Some("W1".into()) }),
        };
        let sender = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        sender.send_to(&encode("", &announce, 0).unwrap(), ("127.0.0.1", SHARE_PORT)).await.unwrap();
        sleep(Duration::from_millis(300)).await;
        let status = link.status();
        assert_eq!((status.role, status.phase), ("follower", "live"));
        assert_eq!(status.collector_pn.as_deref(), Some("W1"));
        assert_eq!(link.fresh().unwrap().0.output_w, 372.0);
    }

    #[test]
    fn only_home_networks_are_trusted() {
        assert!(is_home_network("192.168.100.20".parse().unwrap()));
        assert!(is_home_network("10.0.0.5".parse().unwrap()));
        assert!(!is_home_network("8.8.8.8".parse().unwrap()));
    }
}
