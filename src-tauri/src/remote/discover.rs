use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::Duration;

use futures_util::StreamExt as _;
use tokio::net::UdpSocket as BeaconSocket;

pub const AUTOMATION_HEADER: &str = "x-solar-hub-automation";

#[derive(Debug, Clone, PartialEq)]
pub struct Computer {
    pub base: String,
    /// `None` when it doesn't say, as an older Solar Hub doesn't.
    pub automation: Option<bool>,
}

pub fn own_ip() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.168.0.1:9").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if ip.is_private() => Some(ip),
        _ => None,
    }
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_millis(700))
        .timeout(Duration::from_millis(2000))
        .build()
        .map_err(|error| error.to_string())
}

async fn probe(client: &reqwest::Client, base: &str) -> Option<Computer> {
    let response = client.get(format!("{base}/api/session")).send().await.ok()?;
    let automation = response
        .headers()
        .get(AUTOMATION_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(|value| value == "on");
    let found = match response.status().as_u16() {
        200 => true,
        401 => response.text().await.is_ok_and(|body| body.contains("not paired")),
        _ => false,
    };
    found.then(|| Computer { base: base.to_string(), automation })
}

fn subnet(ip: Ipv4Addr) -> Vec<String> {
    let [a, b, c, own] = ip.octets();
    (1..=254u8)
        .filter(|host| *host != own)
        .map(|host| format!("http://{a}.{b}.{c}.{host}:{}", super::DEFAULT_PORT))
        .collect()
}

pub type Net = [u8; 3];

pub const BEACON_PORT: u16 = 8897;
const BEACON_MARKER: &[u8; 12] = b"SOLARHUB-CTL";
const BEACON_VERSION: u8 = 1;
const BEACON_LEN: usize = 23;

/// Ordered by priority: the higher one runs the automation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Phone,
    Dev,
    Production,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Beacon {
    pub role: Role,
    pub on: bool,
    pub id: u64,
}

impl Beacon {
    pub fn encode(self) -> [u8; BEACON_LEN] {
        let mut out = [0u8; BEACON_LEN];
        out[..12].copy_from_slice(BEACON_MARKER);
        out[12] = BEACON_VERSION;
        out[13] = match self.role {
            Role::Phone => 1,
            Role::Dev => 2,
            Role::Production => 3,
        };
        out[14] = u8::from(self.on);
        out[15..].copy_from_slice(&self.id.to_be_bytes());
        out
    }

    pub fn decode(data: &[u8]) -> Option<Self> {
        let data: &[u8; BEACON_LEN] = data.try_into().ok()?;
        if &data[..12] != BEACON_MARKER || data[12] != BEACON_VERSION {
            return None;
        }
        let role = match data[13] {
            1 => Role::Phone,
            2 => Role::Dev,
            3 => Role::Production,
            _ => return None,
        };
        let on = match data[14] {
            0 => false,
            1 => true,
            _ => return None,
        };
        Some(Self { role, on, id: u64::from_be_bytes(data[15..].try_into().ok()?) })
    }
}

pub fn network_of(ip: Ipv4Addr) -> Net {
    let [a, b, c, _] = ip.octets();
    [a, b, c]
}

pub async fn beacon_socket(port: u16) -> std::io::Result<BeaconSocket> {
    let socket = BeaconSocket::bind(("0.0.0.0", port)).await?;
    socket.set_broadcast(true)?;
    Ok(socket)
}

pub fn beacon_targets(own: Option<Ipv4Addr>, loopback: bool) -> Vec<SocketAddr> {
    let at = |ip: Ipv4Addr| SocketAddr::new(ip.into(), BEACON_PORT);
    let mut targets = vec![at(Ipv4Addr::BROADCAST)];
    if let Some(ip) = own {
        let [a, b, c] = network_of(ip);
        targets.push(at(Ipv4Addr::new(a, b, c, 255)));
    }
    if loopback {
        targets.push(at(Ipv4Addr::LOCALHOST));
    }
    targets
}

pub async fn send_beacon(socket: &BeaconSocket, beacon: Beacon, targets: &[SocketAddr]) -> std::io::Result<()> {
    let bytes = beacon.encode();
    let mut failed = None;
    for target in targets {
        if let Err(error) = socket.send_to(&bytes, target).await {
            failed = Some(error);
        }
    }
    failed.map_or(Ok(()), Err)
}

pub async fn receive_beacon(socket: &BeaconSocket) -> std::io::Result<(Beacon, Ipv4Addr)> {
    let mut buffer = [0u8; 64];
    loop {
        let (size, from) = socket.recv_from(&mut buffer).await?;
        let IpAddr::V4(ip) = from.ip() else { continue };
        if !is_home_source(ip) {
            continue;
        }
        if let Some(beacon) = Beacon::decode(&buffer[..size]) {
            return Ok((beacon, ip));
        }
    }
}

fn is_home_source(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local() || ip.is_loopback()
}

/// The first Solar Hub computer answering, trying `preferred` before the scan.
pub async fn first(preferred: Option<String>) -> Result<Option<Computer>, String> {
    let client = client()?;
    if let Some(base) = preferred.filter(|base| !base.is_empty()) {
        if let Some(found) = probe(&client, &base).await {
            return Ok(Some(found));
        }
    }
    let Some(ip) = own_ip() else {
        return Ok(None);
    };
    let mut probes = futures_util::stream::iter(subnet(ip))
        .map(|base| {
            let client = client.clone();
            async move { probe(&client, &base).await }
        })
        .buffer_unordered(64);
    while let Some(result) = probes.next().await {
        if result.is_some() {
            return Ok(result);
        }
    }
    Ok(None)
}

/// Every Solar Hub computer on this Wi-Fi; `None` when not on a Wi-Fi.
pub async fn all() -> Option<Vec<Computer>> {
    let client = client().ok()?;
    let ip = own_ip()?;
    let found = futures_util::stream::iter(subnet(ip))
        .map(|base| {
            let client = client.clone();
            async move { probe(&client, &base).await }
        })
        .buffer_unordered(64)
        .filter_map(|result| async move { result })
        .collect()
        .await;
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_well_formed_beacon_is_read() {
        let beacon = Beacon { role: Role::Production, on: true, id: 42 };
        let good = beacon.encode();
        assert_eq!(Beacon::decode(&good), Some(beacon));
        assert_eq!(Beacon::decode(&good[..good.len() - 1]), None);
        assert_eq!(Beacon::decode(&[good.as_slice(), &[0]].concat()), None);
        assert_eq!(Beacon::decode(&[]), None);
        for (at, value) in [(0, b'X'), (12, 0), (12, 2), (13, 0), (13, 9), (14, 2)] {
            let mut bad = good;
            bad[at] = value;
            assert_eq!(Beacon::decode(&bad), None, "byte {at} = {value}");
        }
        assert!(is_home_source("192.168.1.4".parse().unwrap()));
        assert!(is_home_source("127.0.0.1".parse().unwrap()));
        assert!(!is_home_source("8.8.8.8".parse().unwrap()));
    }

    #[tokio::test]
    async fn a_beacon_crosses_the_loopback() {
        let listener = beacon_socket(0).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let sender = beacon_socket(0).await.unwrap();
        let target = [SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port)];
        sender.send_to(b"junk", target[0]).await.unwrap();
        sender.send_to(&[0u8; 500], target[0]).await.unwrap();
        let beacon = Beacon { role: Role::Dev, on: false, id: 7 };
        send_beacon(&sender, beacon, &target).await.unwrap();
        let (heard, from) = tokio::time::timeout(Duration::from_secs(5), receive_beacon(&listener)).await.unwrap().unwrap();
        assert_eq!(heard, beacon);
        assert!(from.is_loopback());
    }
}
