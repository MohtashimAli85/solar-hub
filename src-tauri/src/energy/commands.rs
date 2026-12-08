use std::collections::HashMap;

use tauri::{AppHandle, State};

use chrono::NaiveDateTime;

use super::tariff::BillRates;
use super::units::{per_meter_from, BilledUnits, MeterAssignment, MeterReading, MeterSwitch, MAX_METERS};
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
    let rates = BillRates { fpa_per_unit: fpa, qtr_per_unit: qtr, adjustment_per_unit: adjustment };
    let config = EnergyConfig { rates, ..state.config().await };
    save(&app, &target, config).await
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
