pub mod commands;
pub mod jbd_protocol;
pub mod manager;
pub mod power;
pub mod reading;
pub mod retry;
pub mod types;

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use btleplug::platform::{Adapter, Peripheral};
use tokio::sync::{Mutex, Notify};

use chrono::{DateTime, Utc};
use tauri::AppHandle;

use self::jbd_protocol::BasicStatus;
use self::reading::{resolve, BatteryReading, BleInput, InverterInput};
use self::types::BatterySnapshot;
use crate::automation::config::{AutomationConfig, BatterySource};
use crate::inverter::types::InverterSnapshot;

const READING_HEARTBEAT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct InverterFeed {
    pub snapshot: InverterSnapshot,
    pub captured_at: DateTime<Utc>,
    pub online: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct BatteryMeta {
    pub device_id: String,
    pub device_name: String,
}

pub struct BatteryInner {
    pub central: Mutex<Option<Adapter>>,
    pub peripherals: Mutex<Vec<Peripheral>>,
    pub devices: Mutex<Vec<types::DiscoveredDevice>>,
    pub connected: Mutex<Option<Peripheral>>,
    pub meta: Mutex<BatteryMeta>,
    pub latest_basic: Mutex<Option<BasicStatus>>,
    pub latest_cells: Mutex<Vec<f64>>,
    pub latest: Mutex<Option<BatterySnapshot>>,
    pub reconnect_generation: Mutex<u64>,
    pub reconnecting: Mutex<bool>,
    /// Timestamp of the last successfully-parsed BMS frame (or of connect
    /// time, if none yet) — a link can report "connected" while the BMS has
    /// stopped actually talking; this is the app-level liveness signal for
    /// that case, independent of what the OS/BLE stack reports.
    pub last_frame_at: Mutex<Option<Instant>>,
    /// Serializes BLE scans and connects so the manual commands and the
    /// background reconnect loop cannot run two operations at once.
    pub op_lock: Mutex<()>,
    /// Fired whenever the cached adapter is dropped, so the disconnect
    /// watcher knows to re-subscribe to the new adapter's events.
    pub central_changed: Notify,
    pub session_tasks: Mutex<Vec<tauri::async_runtime::JoinHandle<()>>>,
    pub reconnect_kick: Notify,
    pub bluetooth_off_handled: AtomicBool,
    pub turn_on_budget: Mutex<retry::TurnOnBudget>,
    pub inverter_feed: Mutex<Option<InverterFeed>>,
    pub last_emitted: Mutex<Option<(BatteryReading, Instant)>>,
}

impl BatteryInner {
    pub fn new() -> Self {
        Self {
            central: Mutex::new(None),
            peripherals: Mutex::new(Vec::new()),
            devices: Mutex::new(Vec::new()),
            connected: Mutex::new(None),
            meta: Mutex::new(BatteryMeta::default()),
            latest_basic: Mutex::new(None),
            latest_cells: Mutex::new(Vec::new()),
            latest: Mutex::new(None),
            reconnect_generation: Mutex::new(0),
            reconnecting: Mutex::new(false),
            last_frame_at: Mutex::new(None),
            op_lock: Mutex::new(()),
            central_changed: Notify::new(),
            session_tasks: Mutex::new(Vec::new()),
            reconnect_kick: Notify::new(),
            bluetooth_off_handled: AtomicBool::new(false),
            turn_on_budget: Mutex::new(Default::default()),
            inverter_feed: Mutex::new(None),
            last_emitted: Mutex::new(None),
        }
    }
}

#[derive(Clone)]
pub struct BatteryState {
    pub inner: Arc<BatteryInner>,
}

impl BatteryState {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(BatteryInner::new()),
        }
    }

    pub async fn latest_snapshot(&self) -> Option<BatterySnapshot> {
        self.inner.latest.lock().await.clone()
    }

    pub async fn connection_status(&self) -> types::ConnectionStatus {
        let connected_handle = self.inner.connected.lock().await.clone();
        let connected = match connected_handle.as_ref() {
            Some(peripheral) => manager::is_connected(peripheral).await,
            None => false,
        };
        #[cfg(feature = "e2e")]
        let connected = connected || crate::e2e::battery_connected();
        let meta = self.inner.meta.lock().await;
        types::ConnectionStatus {
            connected,
            device_id: if connected { Some(meta.device_id.clone()) } else { None },
            device_name: if connected { Some(meta.device_name.clone()) } else { None },
            reconnecting: *self.inner.reconnecting.lock().await,
        }
    }

    pub async fn record_inverter_snapshot(&self, snapshot: &InverterSnapshot, online: Option<bool>) {
        *self.inner.inverter_feed.lock().await =
            Some(InverterFeed { snapshot: snapshot.clone(), captured_at: Utc::now(), online });
    }

    pub async fn resolve_reading(&self, source: BatterySource, config: &AutomationConfig, now: DateTime<Utc>) -> BatteryReading {
        match source {
            BatterySource::Ble => {
                let snapshot = self.latest_snapshot().await;
                let connection = self.connection_status().await;
                let frame_age = self.inner.last_frame_at.lock().await.map(|at| at.elapsed());
                let input = BleInput {
                    snapshot: snapshot.as_ref(),
                    connected: connection.connected,
                    reconnecting: connection.reconnecting,
                    frame_age,
                };
                resolve(source, Some(&input), None, config, now)
            }
            BatterySource::Inverter => {
                let feed = self.inner.inverter_feed.lock().await.clone();
                let input = feed
                    .as_ref()
                    .map(|feed| InverterInput { snapshot: &feed.snapshot, captured_at: feed.captured_at, online: feed.online });
                resolve(source, None, input.as_ref(), config, now)
            }
            BatterySource::Unset | BatterySource::None => resolve(source, None, None, config, now),
        }
    }

    pub async fn current_reading(&self, app: &AppHandle) -> BatteryReading {
        let household = crate::storage::load_household(app);
        let config = household.apply(AutomationConfig::default());
        self.resolve_reading(config.battery_source, &config, Utc::now()).await
    }

    pub async fn publish_reading(&self, app: &AppHandle) {
        let reading = self.current_reading(app).await;
        self.publish(app, reading).await;
    }

    pub async fn publish(&self, app: &AppHandle, reading: BatteryReading) {
        if self.should_emit(&reading).await {
            crate::events::emit(app, crate::events::BATTERY_READING, reading);
        }
    }

    pub async fn should_emit(&self, reading: &BatteryReading) -> bool {
        let mut last = self.inner.last_emitted.lock().await;
        let unchanged = last
            .as_ref()
            .is_some_and(|(previous, at)| previous.same_as(reading) && at.elapsed() < READING_HEARTBEAT);
        if unchanged {
            return false;
        }
        *last = Some((reading.clone(), Instant::now()));
        true
    }

    pub async fn forget_bms_data(&self) {
        *self.inner.latest.lock().await = None;
        *self.inner.latest_basic.lock().await = None;
        self.inner.latest_cells.lock().await.clear();
        *self.inner.last_frame_at.lock().await = None;
    }
}

#[cfg(test)]
mod tests {
    use super::reading::{Freshness, ReadingKind};
    use super::*;

    fn reading(freshness: Freshness) -> BatteryReading {
        BatteryReading { soc: Some(64.0), ..BatteryReading::empty(ReadingKind::Inverter, freshness) }
    }

    #[tokio::test]
    async fn a_reading_is_sent_when_it_changes_and_when_it_goes_from_live_to_stale() {
        let state = BatteryState::new();
        let live = reading(Freshness::Live);
        assert!(state.should_emit(&live).await, "the first reading");
        assert!(!state.should_emit(&live).await, "the same reading again");
        let later = BatteryReading { captured_at: Some(Utc::now()), ..live.clone() };
        assert!(!state.should_emit(&later).await, "only the capture time moved");
        assert!(state.should_emit(&reading(Freshness::Stale)).await, "live went stale");
        assert!(!state.should_emit(&reading(Freshness::Stale)).await);
    }
}
