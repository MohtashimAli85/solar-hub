use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use super::watchpower::WatchPowerReading;
use crate::storage::{load_watchpower_solar, save_watchpower_solar};

const KEEP_DAYS: i64 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SolarPoint {
    pub at: NaiveDateTime,
    pub watts: f64,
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
    let watts = reading.pv_w.filter(|watts| watts.is_finite())?;
    let moment = reading.data_time.as_deref().unwrap_or(&reading.read_at);
    let at = DateTime::parse_from_rfc3339(moment).ok()?.with_timezone(&Local).naive_local();
    Some(SolarPoint { at, watts })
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

    pub fn today(&self, app: &AppHandle, sn: &str) -> Vec<SolarPoint> {
        let memory = self.memory(app);
        points_on(&memory.record, sn, Local::now().date_naive())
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
        SolarPoint { at: at(d, hour, minute), watts }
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
            working_mode: None,
            output_priority: None,
            output_mode: None,
            charger_priority: None,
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
        assert_eq!(point.watts, 1200.0);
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
    fn points_older_than_seven_days_are_dropped() {
        let dates = |record: &SolarRecord| record["A1"].iter().map(|point| point.at.date()).collect::<Vec<_>>();
        let mut record = SolarRecord::new();
        add_point(&mut record, "A1", point(1, 12, 0, 500.0), day(1));
        add_point(&mut record, "A1", point(2, 12, 0, 600.0), day(2));
        add_point(&mut record, "A1", point(9, 12, 0, 700.0), day(9));
        assert_eq!(dates(&record), vec![day(2), day(9)]);
        add_point(&mut record, "A1", point(10, 12, 0, 800.0), day(10));
        assert_eq!(dates(&record), vec![day(9), day(10)]);
        prune(&mut record, day(17));
        assert_eq!(dates(&record), vec![day(10)]);
        prune(&mut record, day(18));
        assert!(record.is_empty());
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
}
