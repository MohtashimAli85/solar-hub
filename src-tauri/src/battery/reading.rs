use chrono::{DateTime, Duration, Utc};
use serde::Serialize;

use super::types::BatterySnapshot;
use crate::automation::config::{AutomationConfig, BatterySource};
use crate::inverter::types::InverterSnapshot;

pub const BLE_LIVE_WITHIN_SECS: i64 = 20;
pub const INVERTER_STALE_AFTER_SECS: i64 = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadingKind {
    Ble,
    Inverter,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    Live,
    Stale,
    Connecting,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BmsDetail {
    pub cycles: u16,
    pub production_date: String,
    pub balance_status: u16,
    pub protection_status: u16,
    pub fet_status: u8,
    pub temperatures: Vec<f64>,
    pub cell_voltages: Vec<f64>,
    pub time_to_15_hours: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BatteryReading {
    pub kind: ReadingKind,
    pub soc: Option<f64>,
    pub volts: Option<f64>,
    /// Signed: positive while charging.
    pub current_a: Option<f64>,
    pub remaining_ah: Option<f64>,
    pub rated_ah: Option<f64>,
    pub captured_at: Option<DateTime<Utc>>,
    pub freshness: Freshness,
    pub has_current: bool,
    pub fast_sampling: bool,
    #[serde(skip)]
    pub detail: Option<BmsDetail>,
}

impl BatteryReading {
    pub fn empty(kind: ReadingKind, freshness: Freshness) -> Self {
        Self {
            kind,
            soc: None,
            volts: None,
            current_a: None,
            remaining_ah: None,
            rated_ah: None,
            captured_at: None,
            freshness,
            has_current: false,
            fast_sampling: false,
            detail: None,
        }
    }

    pub fn is_live(&self) -> bool {
        self.freshness == Freshness::Live
    }

    pub fn same_as(&self, other: &BatteryReading) -> bool {
        let mut left = self.clone();
        left.captured_at = other.captured_at;
        left == *other
    }
}

pub struct BleInput<'a> {
    pub snapshot: Option<&'a BatterySnapshot>,
    pub connected: bool,
    pub reconnecting: bool,
    pub frame_age: Option<std::time::Duration>,
}

pub struct InverterInput<'a> {
    pub snapshot: &'a InverterSnapshot,
    pub captured_at: DateTime<Utc>,
    pub online: Option<bool>,
}

pub fn resolve(
    source: BatterySource,
    ble: Option<&BleInput>,
    inverter: Option<&InverterInput>,
    config: &AutomationConfig,
    now: DateTime<Utc>,
) -> BatteryReading {
    match source {
        BatterySource::Ble => from_ble(ble, config, now),
        BatterySource::Inverter => from_inverter(inverter, config, now),
        BatterySource::Unset | BatterySource::None => BatteryReading::empty(ReadingKind::None, Freshness::Unavailable),
    }
}

fn from_ble(ble: Option<&BleInput>, config: &AutomationConfig, now: DateTime<Utc>) -> BatteryReading {
    let Some(ble) = ble else {
        return BatteryReading::empty(ReadingKind::Ble, Freshness::Unavailable);
    };
    let Some(bms) = ble.snapshot else {
        let freshness = if ble.connected || ble.reconnecting { Freshness::Connecting } else { Freshness::Unavailable };
        return BatteryReading::empty(ReadingKind::Ble, freshness);
    };
    let frame_age = ble.frame_age.and_then(|age| Duration::from_std(age).ok());
    let live = ble.connected && frame_age.is_some_and(|age| age <= Duration::seconds(BLE_LIVE_WITHIN_SECS));
    let freshness = if live {
        Freshness::Live
    } else if !ble.connected && ble.reconnecting {
        Freshness::Connecting
    } else {
        Freshness::Stale
    };
    let soc = f64::from(bms.soc);
    let rated_ah = if bms.rated_capacity > 0.0 { bms.rated_capacity } else { config.capacity_ah };
    let remaining_ah = if bms.rated_capacity > 0.0 { bms.remaining_capacity } else { soc * rated_ah / 100.0 };
    BatteryReading {
        kind: ReadingKind::Ble,
        soc: Some(soc),
        volts: Some(bms.voltage).filter(|volts| *volts > 0.0),
        current_a: Some(bms.current),
        remaining_ah: Some(remaining_ah),
        rated_ah: Some(rated_ah),
        captured_at: frame_age.map(|age| now - age),
        freshness,
        has_current: true,
        fast_sampling: true,
        detail: Some(BmsDetail {
            cycles: bms.cycles,
            production_date: bms.production_date.clone(),
            balance_status: bms.balance_status,
            protection_status: bms.protection_status,
            fet_status: bms.fet_status,
            temperatures: bms.temperatures.clone(),
            cell_voltages: bms.cell_voltages.clone(),
            time_to_15_hours: bms.time_to_15_hours,
        }),
    }
}

pub const INVERTER_CHARGE_CURRENT_FIELD: &str = "batteryChargeCurrent";
pub const INVERTER_DISCHARGE_CURRENT_FIELD: &str = "batteryDischargeCurrent";

fn inverter_current(snapshot: &InverterSnapshot) -> Option<f64> {
    let charge = snapshot.field(&[INVERTER_CHARGE_CURRENT_FIELD])?;
    let discharge = snapshot.field(&[INVERTER_DISCHARGE_CURRENT_FIELD])?;
    Some(charge - discharge)
}

fn from_inverter(inverter: Option<&InverterInput>, config: &AutomationConfig, now: DateTime<Utc>) -> BatteryReading {
    let Some(input) = inverter else {
        return BatteryReading::empty(ReadingKind::Inverter, Freshness::Unavailable);
    };
    let snapshot = input.snapshot;
    let soc = snapshot.field(&["batterySOC"]).filter(|soc| (0.0..=100.0).contains(soc));
    let volts = snapshot
        .field(&["batteryVoltage"])
        .or_else(|| snapshot.field(&["battery_voltage"]))
        .filter(|volts| *volts > 0.0);
    if soc.is_none() && volts.is_none() {
        return BatteryReading::empty(ReadingKind::Inverter, Freshness::Unavailable);
    }
    let current_a = inverter_current(snapshot);
    let stale = input.online == Some(false) || now - input.captured_at > Duration::seconds(INVERTER_STALE_AFTER_SECS);
    let rated_ah = config.capacity_ah.is_finite().then_some(config.capacity_ah).filter(|ah| *ah > 0.0);
    BatteryReading {
        kind: ReadingKind::Inverter,
        soc,
        volts,
        current_a,
        remaining_ah: soc.zip(rated_ah).map(|(soc, rated)| soc * rated / 100.0),
        rated_ah,
        captured_at: Some(input.captured_at),
        freshness: if stale { Freshness::Stale } else { Freshness::Live },
        has_current: current_a.is_some(),
        fast_sampling: false,
        detail: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration as StdDuration;

    fn now() -> DateTime<Utc> {
        "2026-12-06T10:00:00Z".parse().unwrap()
    }

    fn config(capacity_ah: f64) -> AutomationConfig {
        AutomationConfig { capacity_ah, ..AutomationConfig::default() }
    }

    fn bms(soc: u8, current: f64, remaining: f64, rated: f64) -> BatterySnapshot {
        let mut bms = BatterySnapshot::new("id".into(), "BMS".into());
        bms.soc = soc;
        bms.current = current;
        bms.remaining_capacity = remaining;
        bms.rated_capacity = rated;
        bms.voltage = 26.4;
        bms.cycles = 12;
        bms
    }

    fn inverter(fields: &[(&str, &str)]) -> InverterSnapshot {
        let fields = fields.iter().map(|(name, value)| ((*name).to_string(), json!({ "value": value }))).collect();
        InverterSnapshot {
            device_id: "test".into(),
            fields,
            groups: vec![],
            firing_alarms: vec![],
            settings: None,
            pv_panel_flow: None,
            grid_flow: None,
            load_flow: None,
            energy_flow_stale: false,
            grid: None,
        }
    }

    fn ble_input(snapshot: Option<&BatterySnapshot>, connected: bool, reconnecting: bool, age_secs: u64) -> BleInput<'_> {
        BleInput { snapshot, connected, reconnecting, frame_age: snapshot.map(|_| StdDuration::from_secs(age_secs)) }
    }

    #[test]
    fn bluetooth_reads_everything_from_the_bms() {
        let snapshot = bms(77, -18.5, 77.0, 100.0);
        let reading = resolve(BatterySource::Ble, Some(&ble_input(Some(&snapshot), true, false, 2)), None, &config(50.0), now());
        assert_eq!(reading.kind, ReadingKind::Ble);
        assert_eq!(reading.soc, Some(77.0));
        assert_eq!(reading.volts, Some(26.4));
        assert_eq!(reading.current_a, Some(-18.5));
        assert_eq!((reading.remaining_ah, reading.rated_ah), (Some(77.0), Some(100.0)));
        assert!(reading.has_current && reading.fast_sampling);
        assert_eq!(reading.freshness, Freshness::Live);
        assert_eq!(reading.captured_at, Some(now() - Duration::seconds(2)));
        assert_eq!(reading.detail.unwrap().cycles, 12);
    }

    #[test]
    fn bluetooth_freshness_follows_the_last_frame() {
        let snapshot = bms(77, 0.0, 77.0, 100.0);
        let freshness = |connected, reconnecting, age| {
            resolve(BatterySource::Ble, Some(&ble_input(Some(&snapshot), connected, reconnecting, age)), None, &config(100.0), now()).freshness
        };
        assert_eq!(freshness(true, false, 19), Freshness::Live);
        assert_eq!(freshness(true, false, 40), Freshness::Stale);
        assert_eq!(freshness(false, true, 40), Freshness::Connecting);
        assert_eq!(freshness(false, false, 40), Freshness::Stale);
        let nothing = |connected, reconnecting| {
            resolve(BatterySource::Ble, Some(&ble_input(None, connected, reconnecting, 0)), None, &config(100.0), now())
        };
        assert_eq!(nothing(false, true).freshness, Freshness::Connecting);
        assert_eq!(nothing(true, false).freshness, Freshness::Connecting);
        let gone = nothing(false, false);
        assert_eq!((gone.freshness, gone.soc, gone.kind), (Freshness::Unavailable, None, ReadingKind::Ble));
        assert_eq!(resolve(BatterySource::Ble, None, None, &config(100.0), now()).freshness, Freshness::Unavailable);
    }

    #[test]
    fn the_bms_rating_wins_over_the_users_capacity() {
        let rated = bms(50, 0.0, 49.0, 98.0);
        let unrated = bms(50, 0.0, 0.0, 0.0);
        let with_rating = resolve(BatterySource::Ble, Some(&ble_input(Some(&rated), true, false, 1)), None, &config(120.0), now());
        let without = resolve(BatterySource::Ble, Some(&ble_input(Some(&unrated), true, false, 1)), None, &config(120.0), now());
        assert_eq!((with_rating.rated_ah, with_rating.remaining_ah), (Some(98.0), Some(49.0)));
        assert_eq!((without.rated_ah, without.remaining_ah), (Some(120.0), Some(60.0)));
    }

    #[test]
    fn the_inverter_gives_percent_and_volts_but_no_current_by_default() {
        let snapshot = inverter(&[("batterySOC", "64"), ("batteryVoltage", "25.9"), ("batteryDischargeCurrent", "20")]);
        let input = InverterInput { snapshot: &snapshot, captured_at: now() - Duration::seconds(30), online: None };
        let reading = resolve(BatterySource::Inverter, None, Some(&input), &config(100.0), now());
        assert_eq!(reading.kind, ReadingKind::Inverter);
        assert_eq!((reading.soc, reading.volts), (Some(64.0), Some(25.9)));
        assert_eq!(reading.current_a, None);
        assert!(!reading.has_current && !reading.fast_sampling);
        assert_eq!(reading.freshness, Freshness::Live);
        assert_eq!(reading.remaining_ah, Some(64.0));
    }

    #[test]
    fn the_inverters_current_is_used_only_when_it_reports_both_directions() {
        let snapshot = inverter(&[
            ("batterySOC", "64"),
            ("batteryVoltage", "25.9"),
            ("batteryChargeCurrent", "12.5"),
            ("batteryDischargeCurrent", "0"),
        ]);
        let input = InverterInput { snapshot: &snapshot, captured_at: now(), online: Some(true) };
        let reading = resolve(BatterySource::Inverter, None, Some(&input), &config(100.0), now());
        assert_eq!((reading.current_a, reading.has_current), (Some(12.5), true));
        let discharging = inverter(&[
            ("batterySOC", "64"),
            ("batteryChargeCurrent", "0"),
            ("batteryDischargeCurrent", "8"),
        ]);
        let input = InverterInput { snapshot: &discharging, captured_at: now(), online: None };
        assert_eq!(resolve(BatterySource::Inverter, None, Some(&input), &config(100.0), now()).current_a, Some(-8.0));
    }

    #[test]
    fn the_inverter_capacity_field_is_never_taken_as_amp_hours() {
        let snapshot = inverter(&[("batterySOC", "50"), ("batteryCapacity", "80")]);
        let input = InverterInput { snapshot: &snapshot, captured_at: now(), online: None };
        let reading = resolve(BatterySource::Inverter, None, Some(&input), &config(200.0), now());
        assert_eq!((reading.rated_ah, reading.remaining_ah), (Some(200.0), Some(100.0)));
    }

    #[test]
    fn an_inverter_reading_goes_stale_after_ten_minutes_or_when_offline() {
        let snapshot = inverter(&[("batterySOC", "64")]);
        let at = |age: i64, online| {
            let input = InverterInput { snapshot: &snapshot, captured_at: now() - Duration::seconds(age), online };
            resolve(BatterySource::Inverter, None, Some(&input), &config(100.0), now()).freshness
        };
        assert_eq!(at(599, None), Freshness::Live);
        assert_eq!(at(601, None), Freshness::Stale);
        assert_eq!(at(5, Some(false)), Freshness::Stale);
        assert_eq!(at(5, Some(true)), Freshness::Live);
    }

    #[test]
    fn an_inverter_without_battery_fields_or_a_snapshot_is_unavailable() {
        let snapshot = inverter(&[("pvInputPower", "100")]);
        let input = InverterInput { snapshot: &snapshot, captured_at: now(), online: None };
        let reading = resolve(BatterySource::Inverter, None, Some(&input), &config(100.0), now());
        assert_eq!((reading.freshness, reading.soc), (Freshness::Unavailable, None));
        assert_eq!(resolve(BatterySource::Inverter, None, None, &config(100.0), now()).freshness, Freshness::Unavailable);
    }

    #[test]
    fn no_source_or_an_unset_one_gives_an_empty_reading() {
        let snapshot = bms(80, 1.0, 80.0, 100.0);
        let ble = ble_input(Some(&snapshot), true, false, 1);
        let inverter_snapshot = inverter(&[("batterySOC", "64")]);
        let feed = InverterInput { snapshot: &inverter_snapshot, captured_at: now(), online: None };
        for source in [BatterySource::None, BatterySource::Unset] {
            let reading = resolve(source, Some(&ble), Some(&feed), &config(100.0), now());
            assert_eq!(reading, BatteryReading::empty(ReadingKind::None, Freshness::Unavailable));
        }
    }

    #[test]
    fn the_reading_json_has_exactly_the_contract_keys() {
        let snapshot = bms(77, -2.0, 77.0, 100.0);
        let reading = resolve(BatterySource::Ble, Some(&ble_input(Some(&snapshot), true, false, 0)), None, &config(100.0), now());
        let json = serde_json::to_value(&reading).unwrap();
        let mut keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "captured_at", "current_a", "fast_sampling", "freshness", "has_current", "kind", "rated_ah",
                "remaining_ah", "soc", "volts"
            ]
        );
        assert_eq!(json["kind"], "ble");
        assert_eq!(json["freshness"], "live");
        assert_eq!(json["captured_at"], "2026-12-06T10:00:00Z");
        let empty = serde_json::to_value(BatteryReading::empty(ReadingKind::None, Freshness::Unavailable)).unwrap();
        assert_eq!(empty["kind"], "none");
        assert_eq!(empty["freshness"], "unavailable");
        assert!(empty["soc"].is_null() && empty["captured_at"].is_null());
        for name in ["stale", "connecting"] {
            let freshness = if name == "stale" { Freshness::Stale } else { Freshness::Connecting };
            assert_eq!(serde_json::to_value(freshness).unwrap(), name);
        }
        assert_eq!(serde_json::to_value(ReadingKind::Inverter).unwrap(), "inverter");
    }

    #[test]
    fn a_newer_capture_time_alone_is_not_a_change() {
        let snapshot = bms(77, -2.0, 77.0, 100.0);
        let first = resolve(BatterySource::Ble, Some(&ble_input(Some(&snapshot), true, false, 5)), None, &config(100.0), now());
        let second = resolve(BatterySource::Ble, Some(&ble_input(Some(&snapshot), true, false, 1)), None, &config(100.0), now());
        assert!(first.same_as(&second));
        let moved = bms(76, -2.0, 76.0, 100.0);
        let third = resolve(BatterySource::Ble, Some(&ble_input(Some(&moved), true, false, 1)), None, &config(100.0), now());
        assert!(!first.same_as(&third));
    }
}
