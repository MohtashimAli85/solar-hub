use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use super::watchpower::WatchPowerReading;
use crate::storage::{load_watchpower_solar, save_watchpower_solar};

const KEEP_DAYS: i64 = 40;
const NEAR_DUPLICATE_MINUTES: i64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SolarPoint {
    pub at: NaiveDateTime,
    #[serde(default, alias = "watts")]
    pub pv_w: Option<f64>,
    #[serde(default)]
    pub load_w: Option<f64>,
    #[serde(default)]
    pub grid_on: Option<bool>,
    #[serde(default)]
    pub discharge_w: Option<f64>,
}

pub type SolarRecord = HashMap<String, Vec<SolarPoint>>;

#[derive(Default)]
struct Memory {
    loaded: bool,
    record: SolarRecord,
}

#[derive(Clone, Default)]
pub struct WatchPowerHistory {
    memory: Arc<Mutex<Memory>>,
}

fn point_from_reading(reading: &WatchPowerReading) -> Option<SolarPoint> {
    let finite = |value: Option<f64>| value.filter(|value| value.is_finite());
    let pv_w = finite(reading.pv_w).map(|watts| watts.max(0.0));
    let load_w = finite(reading.load_w).map(|watts| watts.max(0.0));
    if pv_w.is_none() && load_w.is_none() {
        return None;
    }
    let discharge_w = if reading.battery_detected {
        finite(reading.battery_discharge_a)
            .zip(finite(reading.battery_v))
            .map(|(amps, volts)| (amps * volts).max(0.0))
    } else {
        Some(0.0)
    };
    let moment = reading.data_time.as_deref().unwrap_or(&reading.read_at);
    let at = DateTime::parse_from_rfc3339(moment).ok()?.with_timezone(&Local).naive_local();
    Some(SolarPoint { at, pv_w, load_w, grid_on: reading.grid_on, discharge_w })
}

fn add_point(record: &mut SolarRecord, sn: &str, point: SolarPoint, today: NaiveDate) -> bool {
    let points = record.entry(sn.to_string()).or_default();
    if points.iter().any(|existing| existing.at == point.at) {
        return false;
    }
    points.push(point);
    points.sort_by_key(|point| point.at);
    prune(record, today);
    true
}

fn merge_points(record: &mut SolarRecord, sn: &str, incoming: &[SolarPoint], today: NaiveDate) -> bool {
    let near = Duration::minutes(NEAR_DUPLICATE_MINUTES);
    let mut candidates: Vec<SolarPoint> =
        incoming.iter().filter(|point| point.pv_w.is_some() || point.load_w.is_some()).copied().collect();
    candidates.sort_by_key(|point| point.at);
    let points = record.entry(sn.to_string()).or_default();
    points.sort_by_key(|point| point.at);
    let mut fresh: Vec<SolarPoint> = Vec::new();
    for point in candidates {
        let index = points.partition_point(|existing| existing.at < point.at - near);
        let near_existing = points.get(index).is_some_and(|existing| existing.at <= point.at + near);
        let near_fresh = fresh.last().is_some_and(|last| point.at - last.at <= near);
        if !near_existing && !near_fresh {
            fresh.push(point);
        }
    }
    if fresh.is_empty() {
        if points.is_empty() {
            record.remove(sn);
        }
        return false;
    }
    points.extend(fresh);
    points.sort_by_key(|point| point.at);
    prune(record, today);
    true
}

fn prune(record: &mut SolarRecord, today: NaiveDate) {
    let oldest = today - Duration::days(KEEP_DAYS);
    for points in record.values_mut() {
        points.retain(|point| point.at.date() >= oldest);
    }
    record.retain(|_, points| !points.is_empty());
}

fn points_on(record: &SolarRecord, sn: &str, day: NaiveDate) -> Vec<SolarPoint> {
    let mut points: Vec<SolarPoint> = record
        .get(sn)
        .map(|points| points.iter().filter(|point| point.at.date() == day).copied().collect())
        .unwrap_or_default();
    points.sort_by_key(|point| point.at);
    points
}

fn points_between(record: &SolarRecord, sn: &str, from: NaiveDateTime, until: NaiveDateTime) -> Vec<SolarPoint> {
    let mut points: Vec<SolarPoint> = record
        .get(sn)
        .map(|points| points.iter().filter(|point| point.at >= from && point.at < until).copied().collect())
        .unwrap_or_default();
    points.sort_by_key(|point| point.at);
    points
}

impl WatchPowerHistory {
    pub fn new() -> Self {
        Self::default()
    }

    fn memory(&self, app: &AppHandle) -> MutexGuard<'_, Memory> {
        let mut memory = self.memory.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !memory.loaded {
            memory.record = load_watchpower_solar(app);
            memory.loaded = true;
        }
        memory
    }

    pub fn record(&self, app: &AppHandle, sn: &str, reading: &WatchPowerReading) {
        let Some(point) = point_from_reading(reading) else {
            return;
        };
        let mut memory = self.memory(app);
        if !add_point(&mut memory.record, sn, point, Local::now().date_naive()) {
            return;
        }
        if let Err(error) = save_watchpower_solar(app, &memory.record) {
            tracing::warn!("couldn't save the WatchPower solar record: {error}");
        }
    }

    pub fn merge(&self, app: &AppHandle, sn: &str, points: &[SolarPoint]) {
        let mut memory = self.memory(app);
        if !merge_points(&mut memory.record, sn, points, Local::now().date_naive()) {
            return;
        }
        if let Err(error) = save_watchpower_solar(app, &memory.record) {
            tracing::warn!("couldn't save the WatchPower solar record: {error}");
        }
    }

    pub fn today(&self, app: &AppHandle, sn: &str) -> Vec<SolarPoint> {
        let memory = self.memory(app);
        points_on(&memory.record, sn, Local::now().date_naive())
    }

    pub fn between(&self, app: &AppHandle, sn: &str, from: NaiveDateTime, until: NaiveDateTime) -> Vec<SolarPoint> {
        let memory = self.memory(app);
        points_between(&memory.record, sn, from, until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inverter::watchpower::WatchPowerDevice;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
    }

    fn at(d: u32, hour: u32, minute: u32) -> NaiveDateTime {
        day(d).and_hms_opt(hour, minute, 0).unwrap()
    }

    fn point(d: u32, hour: u32, minute: u32, watts: f64) -> SolarPoint {
        SolarPoint { at: at(d, hour, minute), pv_w: Some(watts), load_w: None, grid_on: None, discharge_w: None }
    }

    fn reading(pv_w: Option<f64>, data_time: Option<&str>, read_at: &str) -> WatchPowerReading {
        let device = WatchPowerDevice {
            pn: "W0001".to_string(),
            sn: "A1".to_string(),
            devcode: 2452,
            devaddr: 1,
            alias: "Inverter".to_string(),
            status: 0,
            status_name: String::new(),
            energy_today_kwh: None,
            energy_total_kwh: None,
        };
        WatchPowerReading {
            device,
            read_at: read_at.to_string(),
            data_time: data_time.map(str::to_string),
            data_age_minutes: None,
            stale: false,
            live: false,
            live_age_secs: None,
            live_alert: None,
            alerts: Vec::new(),
            cloud_status_note: None,
            working_mode: None,
            output_priority: None,
            output_mode: None,
            charger_priority: None,
            battery_type: None,
            pv_w,
            pv_strings: vec![],
            load_w: None,
            load_percent: None,
            output_v: None,
            output_hz: None,
            grid_v: None,
            grid_hz: None,
            grid_on: None,
            battery_detected: false,
            battery_soc: None,
            battery_v: None,
            battery_charge_a: None,
            battery_discharge_a: None,
            rated_power_w: None,
            battery_rated_v: None,
            groups: vec![],
        }
    }

    #[test]
    fn a_reading_becomes_a_point_at_the_logger_time() {
        let local = Local::now().to_rfc3339();
        let logged = (Local::now() - Duration::minutes(7)).to_rfc3339();
        let point = point_from_reading(&reading(Some(1200.0), Some(&logged), &local)).unwrap();
        let expected = DateTime::parse_from_rfc3339(&logged).unwrap().with_timezone(&Local).naive_local();
        assert_eq!(point.at, expected);
        assert_eq!(point.pv_w, Some(1200.0));
    }

    #[test]
    fn read_time_is_used_only_when_the_logger_time_is_missing() {
        let now = Local::now().to_rfc3339();
        let point = point_from_reading(&reading(Some(300.0), None, &now)).unwrap();
        let expected = DateTime::parse_from_rfc3339(&now).unwrap().with_timezone(&Local).naive_local();
        assert_eq!(point.at, expected);
    }

    #[test]
    fn readings_without_solar_or_with_a_bad_time_are_skipped() {
        let now = Local::now().to_rfc3339();
        assert!(point_from_reading(&reading(None, Some(&now), &now)).is_none());
        assert!(point_from_reading(&reading(Some(f64::NAN), Some(&now), &now)).is_none());
        assert!(point_from_reading(&reading(Some(10.0), Some("not a time"), &now)).is_none());
    }

    #[test]
    fn the_same_time_is_never_recorded_twice() {
        let mut record = SolarRecord::new();
        assert!(add_point(&mut record, "A1", point(3, 10, 0, 900.0), day(3)));
        assert!(!add_point(&mut record, "A1", point(3, 10, 0, 950.0), day(3)));
        assert!(add_point(&mut record, "B2", point(3, 10, 0, 100.0), day(3)));
        assert_eq!(record["A1"], vec![point(3, 10, 0, 900.0)]);
        assert_eq!(record["B2"].len(), 1);
    }

    #[test]
    fn points_older_than_forty_days_are_dropped() {
        let first = |record: &SolarRecord| record["A1"][0].at.date();
        let mut record = SolarRecord::new();
        add_point(&mut record, "A1", point(1, 12, 0, 500.0), day(1));
        add_point(&mut record, "A1", point(20, 12, 0, 600.0), day(20));
        assert_eq!(record["A1"].len(), 2);
        prune(&mut record, day(1) + Duration::days(40));
        assert_eq!(first(&record), day(1));
        prune(&mut record, day(1) + Duration::days(41));
        assert_eq!(first(&record), day(20));
        prune(&mut record, day(20) + Duration::days(41));
        assert!(record.is_empty());
    }

    #[test]
    fn old_points_with_only_watts_still_load() {
        let old = r#"{"A1":[{"at":"2026-12-03T10:00:00","watts":900.0}]}"#;
        let record: SolarRecord = serde_json::from_str(old).unwrap();
        assert_eq!(record["A1"], vec![point(3, 10, 0, 900.0)]);
        let saved = serde_json::to_string(&record).unwrap();
        assert_eq!(serde_json::from_str::<SolarRecord>(&saved).unwrap(), record);
    }

    #[test]
    fn a_reading_keeps_load_grid_and_battery_discharge() {
        let now = Local::now().to_rfc3339();
        let mut full = reading(Some(500.0), Some(&now), &now);
        full.load_w = Some(800.0);
        full.grid_on = Some(true);
        full.battery_detected = true;
        full.battery_v = Some(50.0);
        full.battery_discharge_a = Some(4.0);
        let point = point_from_reading(&full).unwrap();
        assert_eq!((point.pv_w, point.load_w, point.grid_on, point.discharge_w), (Some(500.0), Some(800.0), Some(true), Some(200.0)));
        full.battery_detected = false;
        assert_eq!(point_from_reading(&full).unwrap().discharge_w, Some(0.0));
        full.battery_detected = true;
        full.battery_v = None;
        assert_eq!(point_from_reading(&full).unwrap().discharge_w, None);
        let mut night = reading(None, Some(&now), &now);
        night.load_w = Some(300.0);
        assert_eq!(point_from_reading(&night).unwrap().pv_w, None);
    }

    #[test]
    fn a_range_is_from_inclusive_until_exclusive_and_sorted() {
        let mut record = SolarRecord::new();
        for (d, h) in [(3, 12), (2, 23), (3, 0), (4, 0), (3, 23)] {
            add_point(&mut record, "A1", point(d, h, 0, 1.0), day(4));
        }
        add_point(&mut record, "B2", point(3, 5, 0, 1.0), day(4));
        let got = points_between(&record, "A1", at(3, 0, 0), at(4, 0, 0));
        assert_eq!(got.iter().map(|p| p.at).collect::<Vec<_>>(), vec![at(3, 0, 0), at(3, 12, 0), at(3, 23, 0)]);
        assert!(points_between(&record, "C3", at(3, 0, 0), at(4, 0, 0)).is_empty());
    }

    #[test]
    fn today_has_only_that_day_sorted_by_time() {
        let mut record = SolarRecord::new();
        add_point(&mut record, "A1", point(3, 12, 0, 2000.0), day(3));
        add_point(&mut record, "A1", point(2, 12, 0, 1800.0), day(3));
        add_point(&mut record, "A1", point(3, 9, 30, 800.0), day(3));
        add_point(&mut record, "B2", point(3, 11, 0, 50.0), day(3));
        assert_eq!(points_on(&record, "A1", day(3)), vec![point(3, 9, 30, 800.0), point(3, 12, 0, 2000.0)]);
        assert!(points_on(&record, "C3", day(3)).is_empty());
    }

    #[test]
    fn a_cloud_day_is_added_in_one_batch_and_stays_sorted() {
        let mut record = SolarRecord::new();
        add_point(&mut record, "A1", point(3, 9, 0, 100.0), day(3));
        let cloud = [point(3, 12, 0, 300.0), point(3, 8, 0, 50.0), point(3, 10, 30, 200.0)];
        assert!(merge_points(&mut record, "A1", &cloud, day(3)));
        let times: Vec<_> = record["A1"].iter().map(|p| p.at).collect();
        assert_eq!(times, vec![at(3, 8, 0), at(3, 9, 0), at(3, 10, 30), at(3, 12, 0)]);
    }

    #[test]
    fn a_cloud_point_within_a_minute_of_a_recorded_one_is_skipped() {
        let mut record = SolarRecord::new();
        let live = SolarPoint { at: day(3).and_hms_opt(10, 0, 30).unwrap(), ..point(3, 10, 0, 900.0) };
        add_point(&mut record, "A1", live, day(3));
        let cloud = [point(3, 10, 0, 910.0), point(3, 10, 1, 905.0), point(3, 10, 5, 920.0)];
        assert!(merge_points(&mut record, "A1", &cloud, day(3)));
        let times: Vec<_> = record["A1"].iter().map(|p| p.at).collect();
        assert_eq!(times, vec![live.at, at(3, 10, 5)]);
        assert_eq!(record["A1"][0].pv_w, Some(900.0));
        assert!(!merge_points(&mut record, "A1", &cloud, day(3)));
        assert_eq!(record["A1"].len(), 2);
    }

    #[test]
    fn near_duplicates_inside_one_batch_and_empty_points_are_skipped() {
        let mut record = SolarRecord::new();
        let empty = SolarPoint { pv_w: None, ..point(3, 11, 0, 0.0) };
        let cloud = [point(3, 10, 0, 1.0), point(3, 10, 0, 2.0), empty];
        assert!(merge_points(&mut record, "A1", &cloud, day(3)));
        assert_eq!(record["A1"], vec![point(3, 10, 0, 1.0)]);
        assert!(!merge_points(&mut record, "B2", &[empty], day(3)));
        assert!(!record.contains_key("B2"));
    }

    #[test]
    fn merged_points_older_than_forty_days_are_pruned() {
        let mut record = SolarRecord::new();
        let cloud = [point(1, 12, 0, 500.0), point(20, 12, 0, 600.0)];
        assert!(merge_points(&mut record, "A1", &cloud, day(1) + Duration::days(41)));
        assert_eq!(record["A1"], vec![point(20, 12, 0, 600.0)]);
    }
}
