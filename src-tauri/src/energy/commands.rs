use tauri::{AppHandle, State};

use chrono::NaiveDateTime;

use super::tariff::BillRates;
use super::units::{BilledUnits, MeterAssignment, MeterReading, MeterSwitch};
use super::watchpower::{event_name, WatchPowerEnergy};
use super::{parse_reading_time, switch_time, EnergyConfig, EnergyState, EnergySummary, MAX_STANDBY_W};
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

/// Saves what both meters showed around the reading that opened this bill
/// (at `base_at`, the bill start when not given) and at `at` (now when not
/// given).
#[tauri::command]
pub async fn save_meter_readings(
    app: AppHandle,
    state: State<'_, EnergyState>,
    watchpower: State<'_, WatchPowerEnergy>,
    base_at: Option<String>,
    base1: f64,
    base2: f64,
    at: Option<String>,
    meter1: f64,
    meter2: f64,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    if [base1, base2, meter1, meter2].iter().any(|value| !value.is_finite() || *value < 0.0) {
        return Err("Enter each reading as a number.".into());
    }
    if meter1 < base1 || meter2 < base2 {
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
    state.records.add_reading(MeterReading::pair(base_at, base1, base2))?;
    state.records.add_reading(MeterReading::pair(at, meter1, meter2))?;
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
    meter1: f64,
    meter2: f64,
    sn: Option<String>,
) -> Result<EnergySummary, String> {
    let target = target(&app, &state, &watchpower, sn).await?;
    let state = &target.state;
    if [meter1, meter2].iter().any(|value| !value.is_finite() || *value < 0.0) {
        return Err("Enter each meter's units as a number.".into());
    }
    let now = state.now().await;
    let start = match start.as_deref().map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => parse_moment(text)?,
        None => state.config().await.reading().previous_period_start(now),
    };
    state.records.set_billed_units(BilledUnits::pair(start, meter1, meter2))?;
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
