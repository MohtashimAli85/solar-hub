use std::collections::HashMap;

use tauri::{AppHandle, State};

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use serde::Deserialize;

use super::tariff::{calibrate, BillRates, BillStatement, PROTECTED_LIMIT_UNITS, PROTECTED_MONTHS};
use super::units::{BilledUnits, MeterAssignment, MeterReading, MeterSwitch, PerMeter, Reading, MAX_METERS, per_meter_from};
use super::watchpower::{event_name, WatchPowerEnergy};
use super::{parse_reading_time, switch_time, EnergyConfig, MeterInfo, EnergyState, EnergySummary, MAX_METER_ALERT_UNITS, MAX_STANDBY_W};
use crate::events;

struct Target {
    state: EnergyState,
    sn: Option<String>,
    event: String,
}

async fn target(
    app: &AppHandle,
    state: &EnergyState,
    watchpower: &WatchPowerEnergy,
    sn: Option<String>,
) -> Result<Target, String> {
    match sn {
        None => Ok(Target { state: state.clone(), sn: None, event: events::ENERGY_UPDATED.to_string() }),
        Some(sn) => {
            let state = watchpower.state_for(app, &sn).await?;
            Ok(Target { event: event_name(sn.trim()), sn: Some(sn.trim().to_string()), state })
        }
    }
}

#[tauri::command]
pub async fn get_energy_summary(
    app: AppHandle,
    state: State<'_, EnergyState>,
    watchpower: State<'_, WatchPowerEnergy>,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    match state.summary().await {
        Some(summary) => Ok(summary),
        None => Ok(state.rebuild().await),
    }
}

#[tauri::command]
pub async fn set_bill_reading(
    app: AppHandle,
    state: State<'_, EnergyState>,
    watchpower: State<'_, WatchPowerEnergy>,
    day: u32,
    time: String,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    let time = parse_reading_time(&time).ok_or_else(|| "Use a time like 11:57.".to_string())?;
    let config = EnergyConfig {
        bill_reading_day: day.clamp(1, 28),
        bill_reading_time: time.format("%H:%M").to_string(),
        ..state.config().await
    };
    let summary = save(&app, &target, config).await?;
    state.wake.notify_one();
    Ok(summary)
}

#[tauri::command]
pub async fn set_standby_watts(
    app: AppHandle,
    state: State<'_, EnergyState>,
    watchpower: State<'_, WatchPowerEnergy>,
    watts: f64,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    if !watts.is_finite() {
        return Err("Enter the watts as a number.".into());
    }
    let config = EnergyConfig { standby_w: watts.clamp(0.0, MAX_STANDBY_W), ..state.config().await };
    save(&app, &target, config).await
}

/// Units at which the meter in use raises an alert; `None` turns it off.
#[tauri::command]
pub async fn set_meter_alert(
    app: AppHandle,
    state: State<'_, EnergyState>,
    watchpower: State<'_, WatchPowerEnergy>,
    units: Option<f64>,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    if units.is_some_and(|units| !units.is_finite() || units < 1.0 || units > MAX_METER_ALERT_UNITS) {
        return Err(format!("Enter units from 1 to {MAX_METER_ALERT_UNITS:.0}, or leave it empty for no alert."));
    }
    let config = EnergyConfig { meter_alert_units: units.map(f64::round), ..state.config().await };
    save(&app, &target, config).await
}

pub const MAX_METER_NAME_CHARS: usize = 24;

pub fn clean_meters(meters: Vec<MeterInfo>) -> Result<Vec<MeterInfo>, String> {
    if meters.is_empty() || meters.len() > MAX_METERS {
        return Err(format!("Keep between 1 and {MAX_METERS} meters."));
    }
    let mut cleaned: Vec<MeterInfo> = Vec::new();
    for meter in meters {
        if !(1..=MAX_METERS as u8).contains(&meter.id) {
            return Err(format!("Meter numbers run from 1 to {MAX_METERS}."));
        }
        if cleaned.iter().any(|kept| kept.id == meter.id) {
            return Err("Each meter needs its own number.".into());
        }
        let name = meter.name.map(|name| name.trim().to_string()).filter(|name| !name.is_empty());
        if name.as_ref().is_some_and(|name| name.chars().count() > MAX_METER_NAME_CHARS) {
            return Err(format!("Keep a meter's name to {MAX_METER_NAME_CHARS} characters."));
        }
        cleaned.push(MeterInfo { id: meter.id, name });
    }
    Ok(cleaned)
}

#[tauri::command]
pub async fn set_meters(
    app: AppHandle,
    state: State<'_, EnergyState>,
    watchpower: State<'_, WatchPowerEnergy>,
    meters: Vec<MeterInfo>,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    let config = EnergyConfig { meters: clean_meters(meters)?, ..state.config().await };
    let summary = save(&app, &target, config).await?;
    state.wake.notify_one();
    Ok(summary)
}

pub fn check_values(values: &HashMap<u8, f64>, ids: &[u8], message: &str) -> Result<(), String> {
    if values.len() != ids.len() || ids.iter().any(|id| !values.contains_key(id)) {
        return Err("Give a value for each of your meters.".into());
    }
    if values.values().any(|value| !value.is_finite() || *value < 0.0) {
        return Err(message.into());
    }
    Ok(())
}

async fn save(app: &AppHandle, target: &Target, config: EnergyConfig) -> Result<EnergySummary, String> {
    match &target.sn {
        Some(sn) => crate::storage::save_watchpower_energy_config(app, sn, &config)?,
        None => crate::storage::save_energy_config(app, &config)?,
    }
    target.state.set_config(config).await;
    let summary = target.state.rebuild().await;
    events::emit(app, &target.event, summary.clone());
    Ok(summary)
}

async fn check_meter(state: &EnergyState, meter: u8) -> Result<(), String> {
    let ids = state.config().await.meter_ids();
    if ids.contains(&meter) {
        return Ok(());
    }
    let names: Vec<String> = ids.iter().map(|id| format!("meter {id}")).collect();
    Err(match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("Pick {} or {last}.", rest.join(", ")),
        _ => "Pick your meter.".into(),
    })
}

#[tauri::command]
pub async fn set_active_meter(
    app: AppHandle,
    state: State<'_, EnergyState>,
    watchpower: State<'_, WatchPowerEnergy>,
    meter: u8,
    at: Option<String>,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    check_meter(state, meter).await?;
    let last = state.records.meter_switches().last().map(|switch| switch.at);
    let when = switch_time(state.now().await, last, at.as_deref())?;
    state
        .records
        .append_switch(MeterSwitch { at: when, meter })
        .map_err(|error| format!("Couldn't save the meter change: {error}"))?;
    let summary = state.rebuild().await;
    events::emit(&app, &target.event, summary.clone());
    Ok(summary)
}

fn parse_moment(text: &str) -> Result<NaiveDateTime, String> {
    NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%dT%H:%M")
        .or_else(|_| NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%dT%H:%M:%S"))
        .map_err(|_| "Pick a date and a time.".to_string())
}

#[tauri::command]
pub async fn assign_meter_range(
    app: AppHandle,
    state: State<'_, EnergyState>,
    watchpower: State<'_, WatchPowerEnergy>,
    from: String,
    to: String,
    meter: u8,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    check_meter(state, meter).await?;
    let (from, to) = (parse_moment(&from)?, parse_moment(&to)?);
    if from >= to {
        return Err("The start has to be before the end.".into());
    }
    if to > state.now().await {
        return Err("The end hasn't come yet.".into());
    }
    state.records.add_assignment(MeterAssignment { from, to, meter })?;
    let summary = state.rebuild().await;
    events::emit(&app, &target.event, summary.clone());
    Ok(summary)
}

#[tauri::command]
pub async fn remove_meter_assignment(
    app: AppHandle,
    state: State<'_, EnergyState>,
    watchpower: State<'_, WatchPowerEnergy>,
    from: String,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    state.records.remove_assignment(parse_moment(&from)?)?;
    let summary = state.rebuild().await;
    events::emit(&app, &target.event, summary.clone());
    Ok(summary)
}

/// Readings this close to the bill start are the bill's opening reading, so a
/// new one replaces them.
const OPENING_WINDOW_DAYS: i64 = 4;

/// Saves what every meter showed around the reading that opened this bill
/// (at `base_at`, the bill start when not given) and at `at` (now when not
/// given).
#[tauri::command]
pub async fn save_meter_readings(
    app: AppHandle,
    state: State<'_, EnergyState>,
    watchpower: State<'_, WatchPowerEnergy>,
    base_at: Option<String>,
    base: HashMap<u8, f64>,
    at: Option<String>,
    values: HashMap<u8, f64>,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    let ids = state.config().await.meter_ids();
    check_values(&base, &ids, "Enter each reading as a number.")?;
    check_values(&values, &ids, "Enter each reading as a number.")?;
    if ids.iter().any(|id| values[id] < base[id]) {
        return Err("A meter can't read less now than on the last bill.".into());
    }
    let now = state.now().await;
    let reading = state.config().await.reading();
    let (start, previous_start) = (reading.period_start(now), reading.previous_period_start(now));
    let base_at = match base_at.as_deref().map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => parse_moment(text)?,
        None => start,
    };
    let at = match at.as_deref().map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => parse_moment(text)?,
        None => now,
    };
    if base_at < previous_start || base_at >= now {
        return Err("Pick when the photo was taken: not in the future, and not before the previous bill.".into());
    }
    if at <= base_at || at > now {
        return Err("The latest reading has to be after the photo, and not in the future.".into());
    }
    for old in state.records.meter_readings() {
        if old.at != base_at && (old.at - start).num_days().abs() <= OPENING_WINDOW_DAYS {
            state.records.remove_reading(old.at)?;
        }
    }
    let registers = |values: &HashMap<u8, f64>| per_meter_from(&values.iter().map(|(id, value)| (*id, *value)).collect::<Vec<_>>());
    state.records.add_reading(MeterReading { at: base_at, registers: registers(&base) })?;
    state.records.add_reading(MeterReading { at, registers: registers(&values) })?;
    state.wake.notify_one();
    let summary = state.rebuild().await;
    events::emit(&app, &target.event, summary.clone());
    Ok(summary)
}

/// Saves the units a bill charged each meter: the bill opened at `start`, or
/// the last bill when not given.
#[tauri::command]
pub async fn save_last_bill_units(
    app: AppHandle,
    state: State<'_, EnergyState>,
    watchpower: State<'_, WatchPowerEnergy>,
    start: Option<String>,
    values: HashMap<u8, f64>,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    check_values(&values, &state.config().await.meter_ids(), "Enter each meter's units as a number.")?;
    let now = state.now().await;
    let start = match start.as_deref().map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => parse_moment(text)?,
        None => state.config().await.reading().previous_period_start(now),
    };
    let units = per_meter_from(&values.iter().map(|(id, value)| (*id, *value)).collect::<Vec<_>>());
    state.records.set_billed_units(BilledUnits { start, units })?;
    let summary = state.rebuild().await;
    events::emit(&app, &target.event, summary.clone());
    Ok(summary)
}

/// One printed bill, as typed in. Everything but the readings is optional:
/// more of it gives better forecasts, none of it blocks the setup.
#[derive(Debug, Clone, Deserialize)]
pub struct BillEntry {
    /// The meter's number; one that isn't set up yet is added (with `name`).
    pub meter: u8,
    #[serde(default)]
    pub name: Option<String>,
    /// The bill's reading date, `YYYY-MM-DD`.
    pub reading_date: String,
    pub previous_reading: f64,
    pub present_reading: f64,
    /// Units billed; the difference of the readings when not given.
    #[serde(default)]
    pub units: Option<f64>,
    /// Grand total, without arrears.
    #[serde(default)]
    pub total: Option<f64>,
    /// Fuel adjustment (FPA or FFCA) in rupees, and the units it was charged on.
    #[serde(default)]
    pub fpa: Option<f64>,
    #[serde(default)]
    pub fpa_units: Option<f64>,
    /// Units of the months before this bill, oldest first (the bill's history table).
    #[serde(default)]
    pub history: Vec<f64>,
}

/// Starts of the bill periods ending at `end`, newest first: the bill's own
/// period, then the ones before it.
fn periods_back(reading: Reading, end: NaiveDateTime, count: usize) -> Vec<NaiveDateTime> {
    let mut starts = Vec::with_capacity(count);
    let mut edge = end;
    for _ in 0..count {
        edge = reading.period_start(edge - Duration::seconds(1));
        starts.push(edge);
    }
    starts
}

/// Whether the meter was still on protected rates for the bill: no month over
/// the limit in the bill and the months before it (those known).
fn protected_for(units: f64, history: &[f64]) -> bool {
    let known = history.len().min(PROTECTED_MONTHS - 1);
    units <= PROTECTED_LIMIT_UNITS && history[history.len() - known..].iter().all(|month| *month <= PROTECTED_LIMIT_UNITS)
}

fn reading_with(existing: &[MeterReading], at: NaiveDateTime, meter: u8, value: f64) -> MeterReading {
    let mut registers = existing.iter().find(|reading| reading.at == at).map_or([0.0; MAX_METERS], |reading| reading.registers);
    registers[usize::from(meter) - 1] = value;
    MeterReading { at, registers }
}

fn billed_with(existing: &[BilledUnits], start: NaiveDateTime, meter: u8, units: f64) -> BilledUnits {
    let mut all: PerMeter = existing.iter().find(|bill| bill.start.date() == start.date()).map_or([0.0; MAX_METERS], |bill| bill.units);
    all[usize::from(meter) - 1] = units;
    BilledUnits { start, units: all }
}

/// Sets a meter up from its printed bill in one go: the meter itself, the
/// reading day, the readings on both ends of the bill (so tracking starts at
/// the bill's present reading), the units of this and the earlier months, and
/// the rates tuned to the bill's charges.
#[tauri::command]
pub async fn onboard_bill(
    app: AppHandle,
    state: State<'_, EnergyState>,
    watchpower: State<'_, WatchPowerEnergy>,
    entry: BillEntry,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    let numbers = [entry.previous_reading, entry.present_reading];
    let optional = [entry.units, entry.total, entry.fpa, entry.fpa_units];
    if numbers.iter().chain(entry.history.iter()).chain(optional.iter().flatten()).any(|value| !value.is_finite() || *value < 0.0) {
        return Err("Enter the readings, units and charges as plain numbers.".into());
    }
    if entry.present_reading < entry.previous_reading {
        return Err("The present reading can't be lower than the previous one.".into());
    }
    if !(1..=MAX_METERS as u8).contains(&entry.meter) {
        return Err(format!("Meter numbers run from 1 to {MAX_METERS}."));
    }
    let date = NaiveDate::parse_from_str(entry.reading_date.trim(), "%Y-%m-%d").map_err(|_| "Pick the bill's reading date.".to_string())?;
    let now = state.now().await;
    if date > now.date() {
        return Err("The reading date hasn't come yet.".into());
    }

    let mut config = state.config().await;
    let name = entry.name.as_deref().map(str::trim).filter(|name| !name.is_empty()).map(str::to_string);
    match config.meters.iter_mut().find(|meter| meter.id == entry.meter) {
        Some(meter) => {
            if name.is_some() {
                meter.name = name;
            }
        }
        None => config.meters.push(MeterInfo { id: entry.meter, name }),
    }
    config.meters = clean_meters(config.meters)?;
    config.bill_reading_day = date.day().clamp(1, 28);
    let reading = config.reading();
    let end = reading.period_start(date.and_hms_opt(23, 59, 59).unwrap_or_default());

    let units = entry.units.unwrap_or_else(|| (entry.present_reading - entry.previous_reading).round()).round();
    let starts = periods_back(reading, end, entry.history.len() + 1);
    let start = starts[0];

    let readings = state.records.meter_readings();
    let current_start = reading.period_start(now);
    if end == current_start {
        for old in readings.iter().filter(|old| old.at != end && (old.at - end).num_days().abs() <= OPENING_WINDOW_DAYS) {
            state.records.remove_reading(old.at)?;
        }
    }
    state.records.add_reading(reading_with(&readings, start, entry.meter, entry.previous_reading))?;
    state.records.add_reading(reading_with(&readings, end, entry.meter, entry.present_reading))?;

    let billed = state.records.billed_units();
    let months = std::iter::once(units).chain(entry.history.iter().rev().copied());
    let bills: Vec<BilledUnits> = starts.iter().zip(months).map(|(start, units)| billed_with(&billed, *start, entry.meter, units)).collect();
    state.records.set_many_billed_units(bills)?;

    if let Some(total) = entry.total.filter(|total| *total > 0.0) {
        let statement = BillStatement {
            meter: entry.meter,
            reading_date: end.date(),
            units,
            protected: protected_for(units, &entry.history),
            total,
            fpa: entry.fpa.unwrap_or(0.0),
            fpa_units: entry.fpa_units.unwrap_or(0.0),
        };
        config.statements.retain(|old| (old.reading_date, old.meter) != (statement.reading_date, statement.meter));
        config.statements.push(statement);
        config.statements.sort_by_key(|old| old.reading_date);
        let skip = config.statements.len().saturating_sub(MAX_STATEMENTS);
        config.statements.drain(..skip);
        config.rates = calibrate(&config.statements, &config.rates);
    }

    let summary = save(&app, &target, config).await?;
    state.wake.notify_one();
    Ok(summary)
}

const MAX_STATEMENTS: usize = 8;

#[tauri::command]
pub async fn set_bill_rates(
    app: AppHandle,
    state: State<'_, EnergyState>,
    watchpower: State<'_, WatchPowerEnergy>,
    fpa: f64,
    qtr: f64,
    adjustment: f64,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    if [fpa, qtr, adjustment].iter().any(|value| !value.is_finite()) {
        return Err("Enter each rate as a number.".into());
    }
    let current = state.config().await;
    let rates = BillRates { fpa_per_unit: fpa, qtr_per_unit: qtr, adjustment_per_unit: adjustment, ..current.rates };
    save(&app, &target, EnergyConfig { rates, ..current }).await
}

#[tauri::command]
pub async fn remove_meter_reading(
    app: AppHandle,
    state: State<'_, EnergyState>,
    watchpower: State<'_, WatchPowerEnergy>,
    at: String,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    state.records.remove_reading(parse_moment(&at)?)?;
    let summary = state.rebuild().await;
    events::emit(&app, &target.event, summary.clone());
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meter(id: u8, name: Option<&str>) -> MeterInfo {
        MeterInfo { id, name: name.map(str::to_string) }
    }

    #[test]
    fn bill_periods_run_back_from_the_reading_date() {
        let reading = Reading { day: 13, time: chrono::NaiveTime::from_hms_opt(11, 57, 0).unwrap() };
        let end = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap().and_hms_opt(11, 57, 0).unwrap();
        let starts: Vec<String> = periods_back(reading, end, 3).iter().map(|start| start.format("%Y-%m-%d").to_string()).collect();
        assert_eq!(starts, ["2026-11-13", "2026-10-13", "2026-09-13"]);
    }

    #[test]
    fn one_month_over_200_in_the_last_six_keeps_the_meter_unprotected() {
        let history = [28.0, 88.0, 67.0, 78.0, 108.0, 168.0, 184.0, 176.0, 215.0, 91.0, 209.0, 61.0];
        assert!(!protected_for(41.0, &history));
        assert!(protected_for(41.0, &history[..5]));
        assert!(protected_for(41.0, &[]));
        assert!(!protected_for(250.0, &[]));
        assert!(protected_for(41.0, &[300.0, 50.0, 50.0, 50.0, 50.0, 50.0]));
    }

    #[test]
    fn meters_are_validated_and_names_trimmed() {
        let cleaned = clean_meters(vec![meter(1, Some("  Upstairs ")), meter(3, Some("   ")), meter(4, None)]).unwrap();
        assert_eq!(cleaned, vec![meter(1, Some("Upstairs")), meter(3, None), meter(4, None)]);
        assert!(clean_meters(Vec::new()).is_err());
        assert!(clean_meters((1..=5).map(|id| meter(id, None)).collect()).is_err());
        assert!(clean_meters(vec![meter(1, None), meter(1, None)]).is_err());
        assert!(clean_meters(vec![meter(0, None)]).is_err());
        assert!(clean_meters(vec![meter(5, None)]).is_err());
        assert!(clean_meters(vec![meter(1, Some(&"x".repeat(25)))]).is_err());
        assert!(clean_meters(vec![meter(1, Some(&"x".repeat(24)))]).is_ok());
    }

    #[test]
    fn per_meter_values_must_match_the_configured_meters() {
        let ids = [1, 2, 3];
        let good: HashMap<u8, f64> = [(1, 10.0), (2, 0.0), (3, 5.5)].into();
        assert!(check_values(&good, &ids, "bad").is_ok());
        let missing: HashMap<u8, f64> = [(1, 10.0), (2, 0.0)].into();
        assert!(check_values(&missing, &ids, "bad").is_err());
        let foreign: HashMap<u8, f64> = [(1, 10.0), (2, 0.0), (4, 5.5)].into();
        assert!(check_values(&foreign, &ids, "bad").is_err());
        let extra: HashMap<u8, f64> = [(1, 1.0), (2, 1.0), (3, 1.0), (4, 1.0)].into();
        assert!(check_values(&extra, &ids, "bad").is_err());
        let negative: HashMap<u8, f64> = [(1, 10.0), (2, -1.0), (3, 5.5)].into();
        assert_eq!(check_values(&negative, &ids, "bad"), Err("bad".to_string()));
        let nan: HashMap<u8, f64> = [(1, f64::NAN), (2, 0.0), (3, 5.5)].into();
        assert!(check_values(&nan, &ids, "bad").is_err());
    }
}
