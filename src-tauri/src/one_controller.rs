//! The geyser remote only toggles, so two apps automating it undo each other.
//! Whoever is really acting says so on the home network, and a lower one stays
//! out: the production desktop, then the dev desktop, then a phone.

use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Manager as _};
use tauri_plugin_store::StoreExt as _;

use crate::automation::config::AutomationConfig;
use crate::automation::AutomationState;
use crate::geyser::GeyserRemote;
use crate::notifications::{Importance, Notifier};
use crate::remote::discover::{self, Beacon, Computer, Net, Role};

pub const RUNNING_ON_COMPUTER: &str =
    "Solar Hub on your computer is running the automation, so this phone leaves it alone. Pair this phone with it instead.";
pub const COMPUTER_SILENT: &str = "Solar Hub on your computer doesn't say whether its automation is on, so this phone leaves it alone. Update it there, or pair this phone with it.";
pub const MAIN_APP_RUNNING: &str = "The main Solar Hub is running the automation, so Solar Hub Dev leaves it alone.";
pub const OTHER_PHONE: &str = "Solar Hub on another phone is running the automation, so this phone leaves it alone.";
pub const AWAY: &str =
    "Solar Hub can't tell that this device is at home, so it leaves the automation to the one there.";
pub const NOBODY: &str =
    "Nobody is running the automation: Solar Hub can't tell that this device is at home. To run it from here, switch automation off and on again.";

const STORE: &str = "controller.json";
const BEACON_EVERY: Duration = Duration::from_secs(20);
const BEACON_SOON: Duration = Duration::from_secs(4);
const TICK: Duration = Duration::from_secs(2);
const SILENT_AFTER: Duration = Duration::from_secs(5 * 60);
const LONG_SILENT: Duration = Duration::from_secs(2 * 60 * 60);
const NOBODY_AFTER: Duration = Duration::from_secs(30 * 60);
/// Longer than two beacons, so a forged "off" is overruled by the real one.
const OFF_AFTER: Duration = Duration::from_secs(60);
const OFF_BEACONS: u8 = 3;
const SCAN_EVERY: Duration = Duration::from_secs(5 * 60);
const NO_WIFI_RETRY: Duration = Duration::from_secs(60);
/// A computer can miss one scan on a weak Wi-Fi.
const CLEAR_SCANS_TO_RESUME: u32 = 3;
const PROBE_EVERY: Duration = Duration::from_secs(30);
const PROBE_LASTS: Duration = Duration::from_secs(2 * 60);
const SOCKET_RETRY: Duration = Duration::from_secs(60);
const ASLEEP_GAP_SECS: i64 = 60;
const PRIMARY_WAIT: Duration = Duration::from_secs(25);
const LISTEN_WAIT: Duration = Duration::from_secs(45);
const SWITCHED_ON_WAIT: Duration = Duration::from_secs(3);

static GATE: Mutex<Option<Gate>> = Mutex::new(None);
static HEARD: Mutex<Option<&'static str>> = Mutex::new(None);
static TAKE_OVER: AtomicBool = AtomicBool::new(false);

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Hold {
    #[default]
    Clear,
    Checking,
    Held(&'static str),
}

pub fn controller_among(computers: Option<&[Computer]>) -> Option<Option<&'static str>> {
    let computers = computers?;
    Some(if computers.iter().any(|computer| computer.automation == Some(true)) {
        Some(RUNNING_ON_COMPUTER)
    } else if computers.iter().any(|computer| computer.automation.is_none()) {
        Some(COMPUTER_SILENT)
    } else {
        None
    })
}

fn computer_ip(base: &str) -> Option<Ipv4Addr> {
    base.strip_prefix("http://")?.split(':').next()?.parse().ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    Local,
    Remote(Ipv4Addr),
}

#[derive(Debug, Clone, Copy)]
struct Here {
    network: Option<Net>,
    remote: Option<bool>,
}

impl Here {
    fn at(&self, network: Net) -> bool {
        self.network == Some(network) && self.remote != Some(false)
    }
}

/// Where each kind of higher app was last heard. Away from there this one
/// can't know whether it is running, so it stays held.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Seen {
    production: Option<Net>,
    dev: Option<Net>,
    phone: Option<Net>,
}

impl Seen {
    fn of(&mut self, role: Role) -> &mut Option<Net> {
        match role {
            Role::Production => &mut self.production,
            Role::Dev => &mut self.dev,
            Role::Phone => &mut self.phone,
        }
    }

    fn networks(&self) -> impl Iterator<Item = Net> {
        [self.production, self.dev, self.phone].into_iter().flatten()
    }
}

struct Peer {
    role: Role,
    id: u64,
    origin: Origin,
    network: Net,
    quiet_since: Option<Instant>,
    unheard_since: Option<Instant>,
    fresh: bool,
    off: bool,
}

struct Scanned {
    reason: &'static str,
    network: Net,
    computers: Vec<Ipv4Addr>,
    clear_scans: u32,
    unseen_since: Option<Instant>,
}

struct Watch {
    role: Role,
    id: u64,
    peers: Vec<Peer>,
    scanned: Option<Scanned>,
    seen: Seen,
    stayed: Option<Net>,
    unsure_since: Option<Instant>,
    told: bool,
}

impl Watch {
    fn new(role: Role, id: u64, seen: Seen) -> Self {
        Self { role, id, peers: Vec::new(), scanned: None, seen, stayed: None, unsure_since: None, told: false }
    }

    fn outranked_by(&self, beacon: Beacon) -> bool {
        beacon.id != self.id
            && (beacon.role > self.role || (beacon.role == self.role && self.role != Role::Production && beacon.id < self.id))
    }

    fn heard(&mut self, beacon: Beacon, origin: Origin, here: Here, now: Instant) {
        if !self.outranked_by(beacon) {
            return;
        }
        let network = match (here.network, origin) {
            (Some(network), _) => network,
            (None, Origin::Remote(ip)) => discover::network_of(ip),
            (None, Origin::Local) => [127, 0, 0],
        };
        let index = self.peers.iter().position(|peer| peer.role == beacon.role && peer.origin == origin);
        let peer = Peer {
            role: beacon.role,
            id: beacon.id,
            origin,
            network,
            quiet_since: Some(now),
            unheard_since: Some(now),
            fresh: true,
            off: !beacon.on,
        };
        if beacon.on {
            if origin != Origin::Local {
                *self.seen.of(beacon.role) = Some(network);
                self.stayed = here.network;
            }
            match index {
                Some(index) => self.peers[index] = peer,
                None => self.peers.push(peer),
            }
            return;
        }
        match index {
            Some(index) if self.peers[index].id == beacon.id && !self.peers[index].off => self.peers[index] = peer,
            Some(_) => {}
            None if self.seen.of(beacon.role).is_some_and(|home| here.network == Some(home)) => self.peers.push(peer),
            None => {}
        }
    }

    fn scanned(&mut self, computers: Option<&[Computer]>, here: Here) {
        let (Some(seen), Some(network)) = (controller_among(computers), here.network) else { return };
        let Some(reason) = seen else {
            if let Some(scanned) = &mut self.scanned {
                scanned.clear_scans = if here.at(scanned.network) { scanned.clear_scans + 1 } else { 0 };
                if scanned.clear_scans >= CLEAR_SCANS_TO_RESUME {
                    self.scanned = None;
                }
            }
            return;
        };
        let found = computers
            .unwrap_or_default()
            .iter()
            .filter(|computer| computer.automation != Some(false))
            .filter_map(|computer| computer_ip(&computer.base))
            .collect();
        self.seen.production = Some(network);
        self.stayed = Some(network);
        self.scanned = Some(Scanned { reason, network, computers: found, clear_scans: 0, unseen_since: None });
    }

    fn tick(&mut self, here: Here, now: Instant) {
        if self.stayed != here.network {
            self.stayed = None;
        }
        if here.remote == Some(true) {
            self.stayed = here.network;
        }
        let stayed = self.stayed;
        let long_gone = |since: Instant, network: Net| stayed == Some(network) && now.saturating_duration_since(since) >= LONG_SILENT;
        if let Some(scanned) = &mut self.scanned {
            let since = *scanned.unseen_since.get_or_insert(now);
            if !here.at(scanned.network) && long_gone(since, scanned.network) {
                self.scanned = None;
            }
        }
        let mut gone = Vec::new();
        self.peers.retain_mut(|peer| {
            let unheard = *peer.unheard_since.get_or_insert(now);
            peer.fresh = now.saturating_duration_since(unheard) < SILENT_AFTER;
            let here_too = match (peer.origin, peer.off) {
                (Origin::Local, _) => true,
                (_, true) => here.network == Some(peer.network),
                (_, false) => here.at(peer.network),
            };
            if !here_too {
                peer.quiet_since = None;
                return peer.off || !long_gone(unheard, peer.network);
            }
            let since = *peer.quiet_since.get_or_insert(now);
            let limit = if peer.off { OFF_AFTER } else { SILENT_AFTER };
            let keep = now.saturating_duration_since(since) < limit;
            if !keep && peer.off {
                gone.push((peer.role, peer.origin));
            }
            keep
        });
        for (role, origin) in gone {
            if !self.peers.iter().any(|peer| peer.role == role) {
                *self.seen.of(role) = None;
            }
            let Origin::Remote(ip) = origin else { continue };
            if let Some(scanned) = &mut self.scanned {
                scanned.computers.retain(|computer| *computer != ip);
                if scanned.computers.is_empty() {
                    self.scanned = None;
                }
            }
        }
    }

    fn woke(&mut self) {
        for peer in &mut self.peers {
            peer.quiet_since = None;
            peer.unheard_since = None;
        }
        if let Some(scanned) = &mut self.scanned {
            scanned.unseen_since = None;
        }
    }

    fn nobody(&mut self, here: Here, now: Instant) -> bool {
        let Some(network) = here.network else {
            self.unsure_since = None;
            return false;
        };
        let known = self.seen.networks().chain(self.peers.iter().map(|peer| peer.network)).any(|known| known == network)
            || self.scanned.as_ref().is_some_and(|scanned| scanned.network == network);
        let heard = self.peers.iter().any(|peer| peer.fresh && !peer.off);
        if !known || heard || here.at(network) || self.stayed == Some(network) {
            self.unsure_since = None;
            self.told &= !heard && !here.at(network);
            return false;
        }
        let since = *self.unsure_since.get_or_insert(now);
        let due = !self.told && now.saturating_duration_since(since) >= NOBODY_AFTER;
        self.told |= due;
        due
    }

    fn take_over(&mut self) {
        self.peers.clear();
        self.scanned = None;
        self.seen = Seen::default();
        self.stayed = None;
        self.unsure_since = None;
        self.told = false;
    }

    fn reason_for(&self, role: Role) -> &'static str {
        match (role, self.role) {
            (Role::Phone, _) => OTHER_PHONE,
            (_, Role::Phone) => RUNNING_ON_COMPUTER,
            _ => MAIN_APP_RUNNING,
        }
    }

    fn peer_reason(&self) -> Option<&'static str> {
        let highest = self.peers.iter().filter(|peer| !peer.off && peer.fresh).map(|peer| peer.role).max();
        highest.map(|role| self.reason_for(role))
    }

    fn hold(&self, here: Here, listening: bool) -> Hold {
        if self.role == Role::Production {
            return Hold::Clear;
        }
        let peer = self.peers.iter().map(|peer| peer.role).max().map(|role| self.reason_for(role));
        if let Some(reason) = peer.or(self.scanned.as_ref().map(|scanned| scanned.reason)) {
            return Hold::Held(reason);
        }
        let home = |network: Net| here.at(network) || (here.network == Some(network) && self.stayed == Some(network));
        if self.seen.networks().next().is_some() && !self.seen.networks().any(home) {
            return Hold::Held(AWAY);
        }
        if listening {
            Hold::Checking
        } else {
            Hold::Clear
        }
    }

    fn needs_remote(&self, now: Instant) -> bool {
        if self.role == Role::Production {
            return false;
        }
        let mut remote = self.peers.iter().filter(|peer| peer.origin != Origin::Local).peekable();
        if remote.peek().is_none() {
            return self.seen.networks().next().is_some();
        }
        remote.any(|peer| peer.quiet_since.is_none_or(|since| now.saturating_duration_since(since) >= PROBE_EVERY))
    }
}

struct Gate {
    start: Duration,
    wake: Duration,
    switched_on: Duration,
    until: Option<DateTime<Utc>>,
    last_beat: Option<DateTime<Utc>>,
    wanted: Option<bool>,
    wakes: u32,
}

impl Gate {
    fn new(role: Role, now: DateTime<Utc>) -> Self {
        let (start, switched_on) = match role {
            Role::Production => (PRIMARY_WAIT, PRIMARY_WAIT),
            _ => (LISTEN_WAIT, SWITCHED_ON_WAIT),
        };
        let mut gate = Self { start, wake: start, switched_on, until: None, last_beat: Some(now), wanted: None, wakes: 0 };
        gate.hold_for(gate.start, now);
        gate
    }

    fn hold_for(&mut self, wait: Duration, now: DateTime<Utc>) {
        let until = now + chrono::Duration::from_std(wait).unwrap_or_default();
        self.until = self.until.max(Some(until));
    }

    fn beat(&mut self, now: DateTime<Utc>) {
        if self.last_beat.is_some_and(|last| (now - last).num_seconds() > ASLEEP_GAP_SECS) {
            self.wakes += 1;
            self.until = None;
            self.hold_for(self.wake, now);
        }
        self.last_beat = Some(now);
    }

    fn want(&mut self, wants: bool, now: DateTime<Utc>) {
        if wants && self.wanted == Some(false) {
            self.hold_for(self.switched_on, now);
        }
        self.wanted = Some(wants);
    }

    fn wait(&self, now: DateTime<Utc>) -> Duration {
        let left = self.until.and_then(|until| (until - now).to_std().ok()).unwrap_or_default();
        left.min(self.start.max(self.wake))
    }
}

#[derive(Default)]
struct Announcer {
    announced: bool,
    offs_left: u8,
    sent_at: Option<Instant>,
}

impl Announcer {
    fn due(&mut self, wants: bool, held: bool, every: Duration, now: Instant) -> Option<bool> {
        if held {
            (self.announced, self.offs_left, self.sent_at) = (false, 0, None);
            return None;
        }
        if wants {
            self.offs_left = 0;
            if self.sent_at.is_some_and(|at| now.saturating_duration_since(at) < every) {
                return None;
            }
            (self.announced, self.sent_at) = (true, Some(now));
            return Some(true);
        }
        if self.announced {
            (self.announced, self.offs_left, self.sent_at) = (false, OFF_BEACONS, None);
        }
        (self.offs_left > 0).then(|| {
            self.offs_left -= 1;
            false
        })
    }
}

#[derive(Default)]
struct Link {
    socket: Option<tokio::net::UdpSocket>,
    tried_at: Option<Instant>,
    open_failed: bool,
    send_failed: bool,
}

impl Link {
    async fn open(&mut self, role: Role) {
        if self.socket.is_some() || self.tried_at.is_some_and(|at| at.elapsed() < SOCKET_RETRY) {
            return;
        }
        self.tried_at = Some(Instant::now());
        let port = if role == Role::Production { 0 } else { discover::BEACON_PORT };
        match discover::beacon_socket(port).await {
            Ok(socket) => self.socket = Some(socket),
            Err(error) if !self.open_failed => {
                self.open_failed = true;
                tracing::warn!("one controller: can't open the beacon socket: {error}");
            }
            Err(_) => {}
        }
    }

    async fn send(&mut self, beacon: Beacon) {
        let Some(socket) = &self.socket else { return };
        let targets = discover::beacon_targets(discover::own_ip(), beacon.role != Role::Phone);
        if let Err(error) = discover::send_beacon(socket, beacon, &targets).await {
            if !self.send_failed {
                self.send_failed = true;
                tracing::warn!("one controller: the beacon didn't go out, is the local network allowed? {error}");
            }
        }
    }

    async fn receive(&self, role: Role) -> Option<(Beacon, Ipv4Addr)> {
        match &self.socket {
            Some(socket) if role != Role::Production => match discover::receive_beacon(socket).await {
                Ok(heard) => Some(heard),
                Err(_) => {
                    tokio::time::sleep(TICK).await;
                    None
                }
            },
            _ => std::future::pending().await,
        }
    }
}

#[derive(Default)]
struct Landmark {
    answered: Option<(Instant, Net)>,
    tried_at: Option<Instant>,
}

impl Landmark {
    async fn check(&mut self, host: &str, network: Option<Net>, needed: bool) -> Option<bool> {
        if host.is_empty() {
            return None;
        }
        if let Some(network) = network.filter(|_| needed) {
            if self.tried_at.is_none_or(|at| at.elapsed() >= PROBE_EVERY) {
                self.tried_at = Some(Instant::now());
                if GeyserRemote::quick(host).status().await.is_ok() {
                    self.answered = Some((Instant::now(), network));
                }
            }
        }
        Some(self.answered.is_some_and(|(at, on)| Some(on) == network && at.elapsed() < PROBE_LASTS))
    }
}

fn role_of(app: &AppHandle) -> Role {
    if cfg!(target_os = "android") {
        Role::Phone
    } else if cfg!(debug_assertions) || app.config().identifier.ends_with(".dev") {
        Role::Dev
    } else {
        Role::Production
    }
}

fn load_seen(app: &AppHandle) -> Seen {
    app.store(STORE)
        .ok()
        .and_then(|store| store.get("seen"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

fn save_seen(app: &AppHandle, seen: &Seen) {
    let saved = app.store(STORE).and_then(|store| {
        store.set("seen", json!(seen));
        store.save()
    });
    if let Err(error) = saved {
        tracing::warn!("one controller: could not remember where the other app was: {error}");
    }
}

fn acts(config: &AutomationConfig) -> bool {
    config.enabled && !config.dry_run
}

pub(crate) async fn wants(state: &AutomationState) -> bool {
    let config = state.saved_config().await;
    acts(&config) && state.ai_configured() && !state.mirroring_mac.load(Ordering::SeqCst)
}

fn set_hold(state: &AutomationState, next: Hold) -> bool {
    let changed = state.controller.send_if_modified(|hold| {
        let changed = *hold != next;
        *hold = next;
        changed
    });
    if changed {
        state.wake.notify_one();
    }
    changed
}

pub fn release(state: &AutomationState) {
    *locked(&GATE) = None;
    *locked(&HEARD) = None;
    set_hold(state, Hold::Clear);
}

async fn family_is_waiting(state: &AutomationState) -> bool {
    state.geyser_request.lock().await.is_some()
        || state.loads_answer.lock().await.is_some()
        || !state.loads_edits.lock().await.is_empty()
        || !state.load_namings.lock().await.is_empty()
        || state.geyser_resume.load(Ordering::SeqCst)
}

/// Waits until automatic actions may start. `false` when the family asked for
/// something first: handle that, and act on nothing else yet.
pub async fn settled(state: &AutomationState) -> bool {
    loop {
        let wants = wants(state).await;
        let wait = locked(&GATE).as_mut().map_or(Duration::ZERO, |gate| {
            let now = Utc::now();
            gate.beat(now);
            gate.want(wants, now);
            gate.wait(now)
        });
        if !wants || wait.is_zero() {
            return true;
        }
        if family_is_waiting(state).await {
            return false;
        }
        tokio::time::sleep(wait.min(Duration::from_millis(500))).await;
    }
}

/// Refuses switching automation on here while another app has it on. Only a
/// phone on its own is held back. Switching it on with nothing found is the
/// owner's say that this phone takes over.
pub async fn check_turning_on(state: &AutomationState, next: &AutomationConfig) -> Result<(), String> {
    if !cfg!(target_os = "android") || state.mirroring_mac.load(Ordering::SeqCst) {
        return Ok(());
    }
    if !acts(next) || acts(&state.saved_config().await) {
        return Ok(());
    }
    if let Some(reason) = *locked(&HEARD) {
        return Err(reason.to_string());
    }
    let computers = discover::all().await;
    match controller_among(computers.as_deref()).flatten() {
        Some(reason) => Err(reason.to_string()),
        None => {
            TAKE_OVER.store(true, Ordering::SeqCst);
            set_hold(state, Hold::Clear);
            Ok(())
        }
    }
}

pub fn spawn(app: AppHandle, state: AutomationState) -> JoinHandle<()> {
    if cfg!(feature = "e2e") {
        return tauri::async_runtime::spawn(async {});
    }
    let role = role_of(&app);
    *locked(&GATE) = Some(Gate::new(role, Utc::now()));
    if role != Role::Production {
        set_hold(&state, Hold::Checking);
    }
    tauri::async_runtime::spawn(run(app, state, role))
}

async fn run(app: AppHandle, state: AutomationState, role: Role) {
    let id = rand::random::<u64>();
    let mut saved = if role == Role::Production { Seen::default() } else { load_seen(&app) };
    let mut watch = Watch::new(role, id, saved.clone());
    let mut link = Link::default();
    let mut landmark = Landmark::default();
    let mut announcer = Announcer::default();
    let mut scan_at: Option<Instant> = None;
    let mut wakes = 0;
    let mut heard: Option<(Beacon, Ipv4Addr)> = None;
    loop {
        link.open(role).await;
        let host = state.saved_config().await.geyser_esp32_host;
        let wants = wants(&state).await;
        let (waiting, woken) = locked(&GATE).as_mut().map_or((false, wakes), |gate| {
            let now = Utc::now();
            gate.beat(now);
            gate.want(wants, now);
            (!gate.wait(now).is_zero(), gate.wakes)
        });
        if woken != wakes {
            wakes = woken;
            watch.woke();
            landmark = Landmark::default();
            announcer.sent_at = None;
            state.loads_touched();
        }
        if TAKE_OVER.swap(false, Ordering::SeqCst) {
            watch.take_over();
        }

        let own = discover::own_ip();
        let network = own.map(discover::network_of);
        let remote = landmark.check(&host, network, watch.needs_remote(Instant::now())).await;
        let here = Here { network, remote };
        if let Some((beacon, from)) = heard.take() {
            let local = from.is_loopback() || Some(from) == own;
            watch.heard(beacon, if local { Origin::Local } else { Origin::Remote(from) }, here, Instant::now());
        }
        if role != Role::Phone || !wants {
            scan_at = None;
        } else if scan_at.is_none_or(|at| Instant::now() >= at) {
            let computers = discover::all().await;
            watch.scanned(computers.as_deref(), here);
            let wait = if computers.is_some() { SCAN_EVERY } else { NO_WIFI_RETRY };
            scan_at = Some(Instant::now() + wait);
        }
        watch.tick(here, Instant::now());
        if role != Role::Production && watch.seen != saved {
            saved = watch.seen.clone();
            save_seen(&app, &saved);
        }

        *locked(&HEARD) = watch.peer_reason();
        let next = if wants { watch.hold(here, waiting) } else { Hold::Clear };
        let current = state.controller.borrow().clone();
        if next != current {
            tracing::info!("one controller: {current:?} -> {next:?}");
            let held = matches!(next, Hold::Held(_));
            set_hold(&state, next.clone());
            if held {
                state.loads_touched();
            }
            crate::events::emit(&app, crate::events::AUTOMATION_STATUS, state.status().await);
        }

        if wants && matches!(next, Hold::Held(_)) && watch.nobody(here, Instant::now()) {
            state.notify_event(NOBODY.to_string()).await;
            app.state::<Notifier>().send(Importance::Action, "Automation", NOBODY);
        }

        let every = if waiting { BEACON_SOON } else { BEACON_EVERY };
        if let Some(on) = announcer.due(wants, matches!(next, Hold::Held(_)), every, Instant::now()) {
            link.send(Beacon { role, on, id }).await;
        }

        heard = tokio::select! {
            heard = link.receive(role) => heard,
            _ = tokio::time::sleep(TICK) => None,
            _ = state.controller_check.notified() => None,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: Net = [192, 168, 1];
    const PHONE_ID: u64 = 50;

    fn home() -> Here {
        Here { network: Some(HOME), remote: None }
    }

    fn on(network: Option<Net>) -> Here {
        Here { network, remote: None }
    }

    fn mac() -> Origin {
        Origin::Remote(Ipv4Addr::new(192, 168, 1, 2))
    }

    fn beacon(role: Role, on: bool, id: u64) -> Beacon {
        Beacon { role, on, id }
    }

    fn phone() -> Watch {
        Watch::new(Role::Phone, PHONE_ID, Seen::default())
    }

    fn secs(start: Instant, secs: u64) -> Instant {
        start + Duration::from_secs(secs)
    }

    /// Ticks every few seconds, as the loop does.
    fn pass(watch: &mut Watch, here: Here, start: Instant, from: u64, to: u64) {
        for second in (from..=to).step_by(2) {
            watch.tick(here, secs(start, second));
        }
    }

    fn computer(automation: Option<bool>) -> Computer {
        Computer { base: "http://192.168.1.2:8787".into(), automation }
    }

    #[test]
    fn the_higher_app_holds_the_lower_and_never_the_other_way() {
        let now = Instant::now();
        let cases = [
            (Role::Phone, Role::Production, 99, Some(RUNNING_ON_COMPUTER)),
            (Role::Phone, Role::Dev, 99, Some(RUNNING_ON_COMPUTER)),
            (Role::Dev, Role::Production, 99, Some(MAIN_APP_RUNNING)),
            (Role::Dev, Role::Phone, 1, None),
            (Role::Production, Role::Production, 1, None),
            (Role::Production, Role::Dev, 1, None),
            (Role::Production, Role::Phone, 1, None),
            (Role::Phone, Role::Phone, 1, Some(OTHER_PHONE)),
            (Role::Phone, Role::Phone, 99, None),
            (Role::Phone, Role::Phone, PHONE_ID, None),
        ];
        for (me, other, id, reason) in cases {
            let mut watch = Watch::new(me, PHONE_ID, Seen::default());
            watch.heard(beacon(other, true, id), mac(), home(), now);
            let expected = reason.map_or(Hold::Clear, Hold::Held);
            assert_eq!(watch.hold(home(), false), expected, "{me:?} hearing {other:?} {id}");
        }
    }

    #[test]
    fn silence_at_home_releases_after_five_minutes() {
        let start = Instant::now();
        let mut watch = phone();
        watch.heard(beacon(Role::Production, true, 1), mac(), home(), start);
        pass(&mut watch, home(), start, 0, 298);
        assert_eq!(watch.hold(home(), false), Hold::Held(RUNNING_ON_COMPUTER));
        watch.heard(beacon(Role::Production, true, 1), mac(), home(), secs(start, 298));
        pass(&mut watch, home(), start, 300, 596);
        assert_eq!(watch.hold(home(), false), Hold::Held(RUNNING_ON_COMPUTER));
        pass(&mut watch, home(), start, 598, 600);
        assert_eq!(watch.hold(home(), false), Hold::Clear);
    }

    #[test]
    fn silence_elsewhere_or_offline_never_releases() {
        let start = Instant::now();
        for here in [on(Some([10, 20, 30])), on(Some([192, 168, 0])), on(None), Here { network: Some(HOME), remote: Some(false) }] {
            let mut watch = phone();
            watch.heard(beacon(Role::Production, true, 1), mac(), home(), start);
            pass(&mut watch, here, start, 0, 3600);
            assert!(matches!(watch.hold(here, false), Hold::Held(_)), "{here:?}");
            pass(&mut watch, home(), start, 3602, 3890);
            assert!(matches!(watch.hold(home(), false), Hold::Held(_)), "the five minutes start over at home");
            pass(&mut watch, home(), start, 3892, 3904);
            assert_eq!(watch.hold(home(), false), Hold::Clear);
        }
    }

    #[test]
    fn after_the_computer_goes_quiet_leaving_home_holds_again() {
        let start = Instant::now();
        let mut watch = phone();
        watch.heard(beacon(Role::Production, true, 1), mac(), home(), start);
        pass(&mut watch, home(), start, 0, 302);
        assert_eq!(watch.hold(home(), false), Hold::Clear);
        assert_eq!(watch.hold(on(Some([10, 0, 0])), false), Hold::Held(AWAY));
        assert_eq!(watch.hold(on(None), false), Hold::Held(AWAY));

        let restarted = Watch::new(Role::Phone, 3, watch.seen.clone());
        assert_eq!(restarted.hold(on(Some([10, 0, 0])), false), Hold::Held(AWAY));
        assert!(restarted.needs_remote(start));

        watch.take_over();
        assert_eq!(watch.hold(on(Some([10, 0, 0])), false), Hold::Clear);
    }

    #[test]
    fn a_final_off_releases_after_a_minute_and_forgets_the_computer() {
        let start = Instant::now();
        let mut watch = phone();
        watch.heard(beacon(Role::Production, true, 1), mac(), home(), start);
        watch.heard(beacon(Role::Production, false, 1), mac(), home(), secs(start, 10));
        watch.heard(beacon(Role::Production, false, 1), mac(), home(), secs(start, 30));
        pass(&mut watch, home(), start, 10, 68);
        assert_eq!(watch.hold(home(), false), Hold::Held(RUNNING_ON_COMPUTER));
        assert_eq!(watch.peer_reason(), None);
        pass(&mut watch, home(), start, 70, 72);
        assert_eq!(watch.hold(home(), false), Hold::Clear);
        assert_eq!(watch.hold(on(Some([10, 0, 0])), false), Hold::Clear);
    }

    #[test]
    fn a_forged_off_is_overruled_and_strangers_cannot_release() {
        let start = Instant::now();
        let mut watch = phone();
        watch.heard(beacon(Role::Production, true, 1), mac(), home(), start);
        watch.heard(beacon(Role::Production, false, 2), mac(), home(), secs(start, 5));
        watch.heard(beacon(Role::Production, false, 1), Origin::Remote(Ipv4Addr::new(192, 168, 1, 9)), home(), secs(start, 5));
        watch.heard(beacon(Role::Production, false, 1), mac(), home(), secs(start, 10));
        watch.heard(beacon(Role::Production, true, 1), mac(), home(), secs(start, 30));
        pass(&mut watch, home(), start, 30, 120);
        assert_eq!(watch.hold(home(), false), Hold::Held(RUNNING_ON_COMPUTER));

        let mut away = Watch::new(Role::Phone, 3, watch.seen.clone());
        let cafe = on(Some([10, 0, 0]));
        away.heard(beacon(Role::Production, false, 1), mac(), cafe, start);
        pass(&mut away, cafe, start, 0, 120);
        assert_eq!(away.hold(cafe, false), Hold::Held(AWAY));
    }

    #[test]
    fn the_same_computer_is_heard_without_a_network() {
        let start = Instant::now();
        let mut watch = Watch::new(Role::Dev, PHONE_ID, Seen::default());
        watch.heard(beacon(Role::Production, true, 1), Origin::Local, on(None), start);
        assert_eq!(watch.hold(on(None), false), Hold::Held(MAIN_APP_RUNNING));
        pass(&mut watch, on(None), start, 0, 302);
        assert_eq!(watch.hold(home(), false), Hold::Clear);
    }

    #[test]
    fn a_lower_app_listens_before_it_is_clear() {
        let watch = phone();
        assert_eq!(watch.hold(home(), true), Hold::Checking);
        assert_eq!(watch.hold(home(), false), Hold::Clear);
        let primary = Watch::new(Role::Production, 1, Seen::default());
        assert_eq!(primary.hold(home(), true), Hold::Clear);
    }

    #[test]
    fn the_gate_waits_after_a_start_a_wake_and_switching_on() {
        let start = Utc::now();
        let at = |secs: i64| start + chrono::Duration::seconds(secs);
        let secs = Duration::from_secs;

        let mut primary = Gate::new(Role::Production, start);
        assert_eq!(primary.wait(at(0)), secs(25));
        primary.want(true, at(0));
        for second in (2..=30).step_by(2) {
            primary.beat(at(second));
        }
        assert_eq!(primary.wait(at(30)), Duration::ZERO);
        primary.beat(at(4000));
        assert_eq!((primary.wakes, primary.wait(at(4000))), (1, secs(25)));
        primary.beat(at(4030));
        primary.want(false, at(4030));
        primary.want(true, at(4040));
        assert_eq!(primary.wait(at(4040)), secs(25));

        let lower = Gate::new(Role::Phone, start);
        assert_eq!(lower.wait(at(10)), secs(35));
        assert_eq!(lower.wait(at(-3600)), secs(45));
        assert_eq!(lower.wait(at(45)), Duration::ZERO);
    }

    #[test]
    fn beacons_say_on_while_acting_and_off_once_switched_off() {
        let start = Instant::now();
        let mut announcer = Announcer::default();
        let mut due = |wants, held, second| announcer.due(wants, held, BEACON_EVERY, secs(start, second));
        assert_eq!(due(false, false, 0), None);
        assert_eq!(due(true, false, 2), Some(true));
        assert_eq!(due(true, false, 10), None);
        assert_eq!(due(true, false, 22), Some(true));
        assert_eq!(due(false, false, 24), Some(false));
        assert_eq!(due(false, false, 26), Some(false));
        assert_eq!(due(false, false, 28), Some(false));
        assert_eq!(due(false, false, 30), None);
        assert_eq!(due(true, false, 32), Some(true));
        assert_eq!(due(true, true, 60), None);
        assert_eq!(due(false, false, 62), None);
    }

    #[test]
    fn a_computer_with_automation_on_holds_the_phone_back() {
        assert_eq!(controller_among(None), None);
        assert_eq!(controller_among(Some(&[])), Some(None));
        assert_eq!(controller_among(Some(&[computer(Some(false))])), Some(None));
        assert_eq!(controller_among(Some(&[computer(Some(false)), computer(Some(true))])), Some(Some(RUNNING_ON_COMPUTER)));
        assert_eq!(controller_among(Some(&[computer(None)])), Some(Some(COMPUTER_SILENT)));
    }

    #[test]
    fn a_scanned_computer_is_dropped_only_by_clear_scans_at_home() {
        let mut watch = phone();
        let none: &[Computer] = &[];
        watch.scanned(Some(&[computer(None)]), home());
        assert_eq!(watch.hold(home(), false), Hold::Held(COMPUTER_SILENT));
        for _ in 0..5 {
            watch.scanned(None, on(None));
            watch.scanned(Some(none), on(Some([10, 0, 0])));
        }
        watch.scanned(Some(none), home());
        watch.scanned(Some(none), home());
        assert_eq!(watch.hold(home(), false), Hold::Held(COMPUTER_SILENT));
        watch.scanned(Some(none), home());
        assert_eq!(watch.hold(home(), false), Hold::Clear);
        assert_eq!(watch.hold(on(Some([10, 0, 0])), false), Hold::Held(AWAY));
    }

    #[test]
    fn an_off_beacon_also_drops_the_scan_of_that_computer() {
        let start = Instant::now();
        let mut watch = phone();
        watch.scanned(Some(&[computer(Some(true))]), home());
        watch.heard(beacon(Role::Production, false, 1), mac(), home(), start);
        pass(&mut watch, home(), start, 0, 62);
        assert_eq!(watch.hold(home(), false), Hold::Clear);
    }

    const DEAD_ESP32: Here = Here { network: Some(HOME), remote: Some(false) };
    const HOURS: u64 = 3600;

    #[test]
    fn a_dead_esp32_does_not_hold_a_phone_that_stayed_home_for_good() {
        let start = Instant::now();
        let mut watch = phone();
        watch.heard(beacon(Role::Production, true, 1), mac(), home(), start);
        pass(&mut watch, DEAD_ESP32, start, 0, HOURS);
        assert_eq!(watch.hold(DEAD_ESP32, false), Hold::Held(RUNNING_ON_COMPUTER));
        pass(&mut watch, DEAD_ESP32, start, HOURS + 2, 2 * HOURS + 2);
        assert_eq!(watch.hold(DEAD_ESP32, false), Hold::Clear);
        assert_eq!(watch.hold(on(Some([10, 0, 0])), false), Hold::Held(AWAY));
    }

    #[test]
    fn a_dead_esp32_does_not_keep_a_scanned_computer_for_good() {
        let start = Instant::now();
        let mut watch = phone();
        watch.scanned(Some(&[computer(Some(true))]), home());
        pass(&mut watch, DEAD_ESP32, start, 0, 2 * HOURS + 2);
        assert_eq!(watch.hold(DEAD_ESP32, false), Hold::Clear);
    }

    #[test]
    fn a_computer_gone_quiet_no_longer_refuses_switching_on() {
        let start = Instant::now();
        let mut watch = phone();
        watch.heard(beacon(Role::Production, true, 1), mac(), home(), start);
        pass(&mut watch, DEAD_ESP32, start, 0, 302);
        assert_eq!(watch.peer_reason(), None);
        assert!(matches!(watch.hold(DEAD_ESP32, false), Hold::Held(_)));
    }

    #[tokio::test]
    async fn automation_with_no_ai_provider_does_not_count_as_running() {
        let dir = std::env::temp_dir().join(format!("solar-hub-controller-{}", uuid::Uuid::new_v4()));
        let config = AutomationConfig { enabled: true, dry_run: false, ..AutomationConfig::default() };
        let state = AutomationState::new(config, crate::automation::history::HistoryStore::new(dir.clone()), Default::default());
        state.set_ai_providers(1).await;
        assert!(wants(&state).await);
        state.set_ai_providers(0).await;
        assert!(!wants(&state).await);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_phone_that_cannot_tell_it_is_home_says_once_that_nobody_is_running() {
        let start = Instant::now();
        let seen = Seen { production: Some(HOME), ..Seen::default() };
        let mut watch = Watch::new(Role::Phone, PHONE_ID, seen);
        let mut told = Vec::new();
        for second in (0..=3 * HOURS).step_by(2) {
            watch.tick(DEAD_ESP32, secs(start, second));
            if watch.nobody(DEAD_ESP32, secs(start, second)) {
                told.push(second);
            }
        }
        assert_eq!(told, vec![30 * 60]);
        assert_eq!(watch.hold(DEAD_ESP32, false), Hold::Held(AWAY));
        for here in [on(Some([10, 0, 0])), on(None), home()] {
            let mut elsewhere = Watch::new(Role::Phone, PHONE_ID, watch.seen.clone());
            assert!(!(0..=3600).step_by(2).any(|second| elsewhere.nobody(here, secs(start, second))), "{here:?}");
        }
    }
}
