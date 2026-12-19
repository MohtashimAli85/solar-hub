pub mod commands;
pub mod records;
pub mod runner;
pub mod tariff;
pub mod units;
pub mod watchpower;

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, Notify};

use crate::automation::history::HistoryStore;
use records::EnergyRecords;
use tariff::{expected_bill, savings, BillEstimate, BillRates, BillStatement, PeriodSavings, PeriodUsage};
use units::{
    bill_period, compute_day, counted_since, meter_balance, meters_now, per_meter, split_day, BillPeriod, DayUnits, HourUnits, MeterAssignment,
    BilledUnits, MeterBalance, MeterReading, MetersNow, PerMeter, Reading, UnitPoint, MAX_METERS,
};

const RECENT_DAYS: i64 = 14;
/// How many bill periods back the savings table reaches.
const SAVINGS_PERIODS: usize = 12;

const READING_TIME_FORMAT: &str = "%H:%M";

fn default_reading_day() -> u32 {
    23
}

fn default_reading_time() -> String {
    "11:57".into()
}

/// Fitted between the meter photos on the 23 Sep bills and the readings of
/// 7 Oct: 19.7 units on the meters against 15.6 counted over 310 grid-on hours.
fn default_standby_w() -> f64 {
    14.0
}

fn legacy_meters() -> Vec<MeterInfo> {
    (1..=2).map(|id| MeterInfo { id, name: None }).collect()
}

/// Just under the 200 units a month that keep the protected tariff.
fn default_meter_alert_units() -> Option<f64> {
    Some(190.0)
}

pub const MAX_STANDBY_W: f64 = 100.0;
pub const MAX_METER_ALERT_UNITS: f64 = 5000.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MeterInfo {
    pub id: u8,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EnergyConfig {
    #[serde(default = "default_reading_day")]
    pub bill_reading_day: u32,
    #[serde(default = "default_reading_time")]
    pub bill_reading_time: String,
    #[serde(default = "default_standby_w")]
    pub standby_w: f64,
    #[serde(default)]
    pub rates: BillRates,
    #[serde(default = "legacy_meters")]
    pub meters: Vec<MeterInfo>,
    /// Alert when the meter in use passes this many units in a bill; `None` is off.
    #[serde(default = "default_meter_alert_units")]
    pub meter_alert_units: Option<f64>,
    /// The printed bills entered so far, oldest first, that the rates are tuned to.
    #[serde(default)]
    pub statements: Vec<BillStatement>,
}

impl Default for EnergyConfig {
    fn default() -> Self {
        Self {
            bill_reading_day: default_reading_day(),
            bill_reading_time: default_reading_time(),
            standby_w: default_standby_w(),
            rates: BillRates::default(),
            meters: vec![MeterInfo { id: 1, name: None }],
            meter_alert_units: default_meter_alert_units(),
            statements: Vec::new(),
        }
    }
}

pub fn parse_reading_time(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text.trim(), READING_TIME_FORMAT).ok()
}

impl EnergyConfig {
    pub fn meter_ids(&self) -> Vec<u8> {
        let mut ids: Vec<u8> = Vec::new();
        for meter in &self.meters {
            if (1..=MAX_METERS as u8).contains(&meter.id) && !ids.contains(&meter.id) {
                ids.push(meter.id);
            }
        }
        if ids.is_empty() {
            ids.push(1);
        }
        ids
    }

    pub fn default_meter(&self) -> Option<u8> {
        match self.meter_ids().as_slice() {
            [only] => Some(*only),
            _ => None,
        }
    }

    pub fn reading(&self) -> Reading {
        Reading {
            day: self.bill_reading_day.clamp(1, 28),
            time: parse_reading_time(&self.bill_reading_time).unwrap_or(NaiveTime::MIN),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Backfill {
    pub done: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnergySummary {
    pub configured: bool,
    pub today: Option<DayUnits>,
    pub today_hourly: Vec<HourUnits>,
    pub yesterday: Option<DayUnits>,
    pub recent_days: Vec<DayUnits>,
    pub first_data_date: Option<String>,
    pub bill: Option<BillPeriod>,
    pub previous_bill: Option<BillPeriod>,
    pub balance: Option<MeterBalance>,
    pub meters: Option<MetersNow>,
    pub readings: Vec<MeterReading>,
    pub opening_reading: Option<MeterReading>,
    pub latest_reading: Option<MeterReading>,
    pub previous_billed: Option<BilledUnits>,
    pub bill_rates: BillRates,
    pub expected_bill: Option<BillEstimate>,
    pub savings: Vec<PeriodSavings>,
    pub bill_reading_day: u32,
    pub bill_reading_time: String,
    pub standby_w: f64,
    pub active_meter: Option<u8>,
    pub active_since: Option<NaiveDateTime>,
    pub assignments: Vec<MeterAssignment>,
    pub updated_at: Option<NaiveDateTime>,
    pub error: Option<String>,
    pub backfill: Option<Backfill>,
    pub records_dir: String,
    pub configured_meters: Vec<MeterInfo>,
    pub meter_alert_units: Option<f64>,
}

impl EnergySummary {
    /// Units on a meter this bill, as the dashboard shows them: by the meter
    /// readings when there are some, otherwise as counted.
    pub fn meter_units(&self, id: u8) -> f64 {
        if let Some(meters) = &self.meters {
            return meters.meter(id);
        }
        let Some(bill) = &self.bill else {
            return 0.0;
        };
        let unassigned = if self.configured_meters.len() == 1 { bill.so_far.unassigned_kwh } else { 0.0 };
        bill.so_far.meter(id) + unassigned
    }
}

/// "Meter 1 passed 190 units", for the meter the grid is on.
#[derive(Debug, Clone, PartialEq)]
pub struct MeterAlert {
    pub meter: u8,
    pub limit: f64,
    pub bill_start: NaiveDateTime,
    pub title: String,
    pub body: String,
}

fn alert_label(meters: &[MeterInfo], id: u8) -> String {
    match meters.iter().find(|meter| meter.id == id).and_then(|meter| meter.name.clone()) {
        Some(name) => name,
        None if meters.len() == 1 => "Your meter".into(),
        None => format!("Meter {id}"),
    }
}

fn limit_alert(
    limit: f64,
    meters: &[MeterInfo],
    active: Option<u8>,
    units: impl Fn(u8) -> f64,
    bill_start: NaiveDateTime,
) -> Option<MeterAlert> {
    let single = match meters {
        [only] => Some(only.id),
        _ => None,
    };
    let meter = active.or(single).filter(|id| meters.iter().any(|info| info.id == *id))?;
    let used = units(meter);
    if used < limit {
        return None;
    }
    let label = alert_label(meters, meter);
    let other = meters
        .iter()
        .filter(|info| info.id != meter)
        .map(|info| (info.id, units(info.id)))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let body = match other {
        Some((id, other_used)) if other_used < limit => format!(
            "It's at {used:.0} units this bill. Switch to {}, which is at {other_used:.0}.",
            alert_label(meters, id)
        ),
        Some(_) => format!("It's at {used:.0} units this bill, and every meter has passed {limit:.0}."),
        None => format!("It's at {used:.0} units this bill."),
    };
    Some(MeterAlert { meter, limit, bill_start, title: format!("{label} passed {limit:.0} units"), body })
}

/// The alert for the meter in use once it has passed the alert units.
pub fn meter_limit_alert(summary: &EnergySummary) -> Option<MeterAlert> {
    let limit = summary.meter_alert_units?;
    let bill = summary.bill.as_ref()?;
    limit_alert(limit, &summary.configured_meters, summary.active_meter, |id| summary.meter_units(id), bill.start)
}

struct Live {
    tz: Tz,
    configured: bool,
    today: Option<NaiveDate>,
    today_points: Vec<UnitPoint>,
    updated_at: Option<NaiveDateTime>,
    error: Option<String>,
    backfill: Option<Backfill>,
    reading_days: BTreeMap<NaiveDate, Vec<UnitPoint>>,
}

#[derive(Clone)]
pub struct EnergyState {
    pub records: EnergyRecords,
    pub wake: Arc<Notify>,
    config: Arc<Mutex<EnergyConfig>>,
    live: Arc<Mutex<Live>>,
    summary: Arc<Mutex<Option<EnergySummary>>>,
    switch_alerted: Arc<Mutex<Option<(Option<NaiveDateTime>, u8)>>>,
    limit_alerted: Arc<Mutex<Option<(NaiveDateTime, u8, f64)>>>,
    records_dir: String,
}

pub fn local_now(tz: Tz) -> NaiveDateTime {
    let now = Utc::now().with_timezone(&tz).naive_local();
    now.with_nanosecond(0).unwrap_or(now)
}

/// When a changeover recorded now took place: now, or an earlier time today
/// ("HH:MM"), never before the last recorded change.
pub fn switch_time(now: NaiveDateTime, last: Option<NaiveDateTime>, at: Option<&str>) -> Result<NaiveDateTime, String> {
    let when = match at.map(str::trim).filter(|text| !text.is_empty()) {
        None => now,
        Some(text) => {
            let time = NaiveTime::parse_from_str(text, "%H:%M").map_err(|_| "Use a time like 14:05.".to_string())?;
            let when = now.date().and_time(time);
            if when > now {
                return Err("That time hasn't come yet today.".into());
            }
            when
        }
    };
    match last {
        Some(last) if when < last => Err(format!("The last change was at {}; pick a later time.", last.format("%H:%M"))),
        _ => Ok(when),
    }
}

/// The meter readings a bill is measured from: the one taken nearest its start
/// (back to the previous bill's start, while those days are still loaded) and
/// the newest one after that and after the start.
pub fn bill_readings(
    readings: &[MeterReading],
    start: NaiveDateTime,
    previous_start: NaiveDateTime,
    now: NaiveDateTime,
) -> (Option<MeterReading>, Option<MeterReading>) {
    let base = readings
        .iter()
        .filter(|reading| reading.at >= previous_start && reading.at <= now)
        .min_by_key(|reading| (reading.at - start).num_seconds().abs())
        .copied();
    let latest = readings
        .iter()
        .rev()
        .find(|reading| reading.at > start && reading.at <= now && base.is_none_or(|base| reading.at > base.at))
        .copied();
    (base, latest)
}

impl EnergyState {
    pub fn new(config: EnergyConfig, store: HistoryStore) -> Self {
        let records_dir = store.root().join("energy").display().to_string();
        Self {
            records: EnergyRecords::new(store),
            wake: Arc::new(Notify::new()),
            config: Arc::new(Mutex::new(config)),
            live: Arc::new(Mutex::new(Live {
                tz: crate::computer::time_zone(),
                configured: true,
                today: None,
                today_points: Vec::new(),
                updated_at: None,
                error: None,
                backfill: None,
                reading_days: BTreeMap::new(),
            })),
            summary: Arc::new(Mutex::new(None)),
            switch_alerted: Arc::new(Mutex::new(None)),
            limit_alerted: Arc::new(Mutex::new(None)),
            records_dir,
        }
    }

    pub async fn config(&self) -> EnergyConfig {
        self.config.lock().await.clone()
    }

    pub async fn set_config(&self, config: EnergyConfig) {
        *self.config.lock().await = config;
    }

    pub async fn now(&self) -> NaiveDateTime {
        local_now(self.live.lock().await.tz)
    }

    pub(crate) async fn set_tz(&self, tz: Tz, configured: bool) {
        let mut live = self.live.lock().await;
        live.tz = tz;
        live.configured = configured;
    }

    pub(crate) async fn set_today(&self, day: NaiveDate, points: Vec<UnitPoint>, at: NaiveDateTime) {
        let mut live = self.live.lock().await;
        live.today = Some(day);
        live.today_points = points;
        live.updated_at = Some(at);
    }

    pub(crate) async fn set_error(&self, error: Option<String>) {
        self.live.lock().await.error = error;
    }

    pub(crate) async fn has_reading_day(&self, day: NaiveDate) -> bool {
        self.live.lock().await.reading_days.contains_key(&day)
    }

    pub(crate) async fn set_reading_day_points(&self, day: NaiveDate, points: Vec<UnitPoint>) {
        self.live.lock().await.reading_days.insert(day, points);
    }

    pub(crate) async fn set_backfill(&self, backfill: Option<Backfill>) {
        self.live.lock().await.backfill = backfill;
    }

    /// The meter to move the changeover to, once per stint on a meter, when
    /// the balance advice says the time has come.
    pub(crate) async fn due_switch(&self, summary: &EnergySummary) -> Option<u8> {
        let balance = summary.balance.as_ref()?;
        let (meter, at) = (balance.switch_to?, balance.switch_at?);
        if at > local_now(self.live.lock().await.tz) {
            return None;
        }
        let key = (summary.active_since, meter);
        let mut alerted = self.switch_alerted.lock().await;
        if *alerted == Some(key) {
            return None;
        }
        *alerted = Some(key);
        Some(meter)
    }

    /// The meter-limit alert, once per bill, meter and limit (so a meter still
    /// over the limit after switching back is announced again).
    pub async fn due_meter_alert(&self, summary: &EnergySummary) -> Option<MeterAlert> {
        let alert = meter_limit_alert(summary)?;
        let key = (alert.bill_start, alert.meter, alert.limit);
        let mut alerted = self.limit_alerted.lock().await;
        if *alerted == Some(key) {
            return None;
        }
        *alerted = Some(key);
        Some(alert)
    }

    pub async fn summary(&self) -> Option<EnergySummary> {
        self.summary.lock().await.clone()
    }

    /// Rebuilds the summary from the saved days plus today's cached points; no
    /// network, so meter and reading-day changes show up at once.
    pub async fn rebuild(&self) -> EnergySummary {
        let config = self.config().await;
        let reading = config.reading();
        let meter_ids = config.meter_ids();
        let default_meter = config.default_meter();
        let standby_w = config.standby_w.clamp(0.0, MAX_STANDBY_W);
        let switches = self.records.meter_switches();
        let assignments = self.records.meter_assignments();
        let first_switch = switches.first().map(|switch| switch.at);
        let readings = self.records.meter_readings();
        let live = self.live.lock().await;
        let now = local_now(live.tz);
        let today = now.date();
        let today_report = (live.today == Some(today)).then(|| compute_day(&live.today_points, &switches, default_meter, today, now));
        let current_start = reading.period_start(now);
        let previous_start = reading.previous_period_start(now);
        let splits: BTreeMap<NaiveDate, units::DaySplit> = [previous_start, current_start]
            .into_iter()
            .filter_map(|start| {
                let points = if start.date() == today && live.today == Some(today) {
                    &live.today_points
                } else {
                    live.reading_days.get(&start.date())?
                };
                let day_end = (start.date().and_time(NaiveTime::MIN) + Duration::days(1)).min(now);
                let split = split_day(points, &switches, default_meter, start, now)
                    .with_standby(standby_w, default_meter)
                    .with_assignments(start, day_end, first_switch, &assignments, default_meter);
                Some((start.date(), split))
            })
            .collect();
        let (base_reading, latest_reading) = bill_readings(&readings, current_start, previous_start, now);
        let split_at = |at: NaiveDateTime| {
            let day = at.date();
            let points = if day == today && live.today == Some(today) { &live.today_points } else { live.reading_days.get(&day)? };
            let day_end = (day.and_time(NaiveTime::MIN) + Duration::days(1)).min(now);
            Some(
                split_day(points, &switches, default_meter, at, now)
                    .with_standby(standby_w, default_meter)
                    .with_assignments(at, day_end, first_switch, &assignments, default_meter),
            )
        };
        let base_split = base_reading.and_then(|base| split_at(base.at));
        let latest_split = latest_reading.and_then(|latest| split_at(latest.at));
        let (configured, updated_at, error, backfill) = (live.configured, live.updated_at, live.error.clone(), live.backfill);
        drop(live);

        let active = switches.last().copied();
        let mut period_starts = vec![current_start];
        while period_starts.len() < SAVINGS_PERIODS {
            let earlier = reading.period_start(period_starts[period_starts.len() - 1] - Duration::seconds(1));
            period_starts.push(earlier);
        }
        period_starts.reverse();
        let mut days: Vec<DayUnits> = self
            .records
            .days_between(period_starts[0].date(), today)
            .into_iter()
            .filter(|day| day.date < today)
            .map(|day| {
                let start = day.date.and_time(NaiveTime::MIN);
                day.with_standby(standby_w, default_meter).with_assignments((start, start + Duration::days(1)), first_switch, &assignments, default_meter)
            })
            .collect();
        let (today_units, today_hourly) = match today_report {
            Some((units, hourly)) => {
                let start = today.and_time(NaiveTime::MIN);
                (Some(units.with_standby(standby_w, default_meter).with_assignments((start, now), first_switch, &assignments, default_meter)), hourly)
            }
            None => (None, Vec::new()),
        };
        if let Some(units) = &today_units {
            days.push(units.clone());
        }
        let first_data_date = days.iter().filter(|day| day.has_data()).map(|day| day.date).min().map(|date| date.format("%Y-%m-%d").to_string());
        let yesterday = today.pred_opt().and_then(|date| days.iter().find(|day| day.date == date).cloned());
        let recent_days = (0..RECENT_DAYS)
            .rev()
            .map(|back| today - Duration::days(back))
            .map(|date| days.iter().find(|day| day.date == date).cloned().unwrap_or_else(|| DayUnits::empty(date)))
            .collect();
        let active_meter = active.map(|switch| switch.meter);
        let projecting = active_meter.or(default_meter);
        let bill = bill_period(&days, &splits, current_start, now, projecting);
        let meters = base_reading.zip(latest_reading).and_then(|(base, latest)| {
            meters_now(
                &meter_ids,
                base,
                latest,
                &bill.so_far,
                &counted_since(&days, base_split.as_ref(), base.at),
                &counted_since(&days, latest_split.as_ref(), latest.at),
            )
        });
        let billed = self.records.billed_units();
        let billed_for = |start: NaiveDateTime| billed.iter().find(|bill| bill.start.date() == start.date()).copied();
        let previous_billed = billed_for(previous_start);
        let history: Vec<PeriodUsage> = period_starts
            .iter()
            .map(|&start| {
                let period = if start == current_start { bill.clone() } else { bill_period(&days, &splits, start, now, projecting) };
                let split = period.so_far;
                let (units, is_billed) = match (billed_for(start), &meters) {
                    (Some(bill), _) => (bill.units, true),
                    (None, Some(meters)) if start == current_start => (meters.meters_kwh, false),
                    _ => {
                        let mut units = [0.0; MAX_METERS];
                        for id in &meter_ids {
                            units[usize::from(*id) - 1] = split.meter(*id) + split.unassigned_kwh / meter_ids.len() as f64;
                        }
                        (units, false)
                    }
                };
                PeriodUsage {
                    start,
                    end: period.end,
                    partial: start == current_start,
                    billed: is_billed,
                    units,
                    house_kwh: period.house_kwh,
                    grid_kwh: split.grid_kwh,
                    coverage: if period.elapsed_hours > 0.0 { (period.log_hours / period.elapsed_hours).min(1.0) } else { 0.0 },
                }
            })
            .skip_while(|usage| usage.house_kwh <= 0.0 && !usage.billed)
            .collect();
        let rates = config.rates;
        let balance = meter_balance(&bill, &meter_ids, active_meter, now, meters.as_ref());
        let expected_units = match (&balance, &bill.projected) {
            (Some(plan), _) => Some((plan.meters_kwh, "plan")),
            (None, Some(projected)) => {
                let factor = meters.as_ref().map_or(1.0, |meters| meters.factor);
                let rest = |key: &dyn Fn(&units::GridSplit) -> f64| (key(projected) - key(&bill.so_far)).max(0.0) * factor;
                let now_units: PerMeter = history.last().map_or([0.0; MAX_METERS], |usage| usage.units);
                let unassigned = rest(&|split| split.unassigned_kwh) / meter_ids.len() as f64;
                let mut expected = [0.0; MAX_METERS];
                for id in &meter_ids {
                    expected[usize::from(*id) - 1] = per_meter(&now_units, *id) + rest(&|split| split.meter(*id)) + unassigned;
                }
                Some((expected, "pace"))
            }
            _ => None,
        };
        let expected = expected_units.and_then(|(units, basis)| expected_bill(&history, &meter_ids, units, basis, &rates));
        let savings = savings(&history, &meter_ids, &rates);
        let summary = EnergySummary {
            configured,
            today: today_units,
            today_hourly,
            yesterday,
            recent_days,
            first_data_date,
            balance,
            meters,
            readings,
            opening_reading: base_reading,
            latest_reading,
            previous_billed,
            bill_rates: rates,
            expected_bill: expected,
            savings,
            bill: Some(bill),
            previous_bill: Some(bill_period(&days, &splits, previous_start, now, projecting)),
            bill_reading_day: reading.day,
            bill_reading_time: reading.time.format(READING_TIME_FORMAT).to_string(),
            standby_w,
            active_meter,
            active_since: active.map(|switch| switch.at),
            assignments,
            updated_at,
            error,
            backfill,
            records_dir: self.records_dir.clone(),
            configured_meters: meter_ids
                .iter()
                .map(|id| config.meters.iter().find(|meter| meter.id == *id).cloned().unwrap_or(MeterInfo { id: *id, name: None }))
                .collect(),
            meter_alert_units: config.meter_alert_units,
        };
        *self.summary.lock().await = Some(summary.clone());
        summary
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 9, 28).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    #[test]
    fn reading_config_defaults_and_parses() {
        let config = EnergyConfig::default();
        assert_eq!(config.reading(), Reading { day: 23, time: NaiveTime::from_hms_opt(11, 57, 0).unwrap() });
        let old: EnergyConfig = serde_json::from_str(r#"{"bill_reading_day": 12}"#).unwrap();
        assert_eq!(old.bill_reading_time, "11:57");
        assert_eq!(old.standby_w, 14.0);
        let odd = EnergyConfig {
            bill_reading_day: 31,
            bill_reading_time: "noon".into(),
            standby_w: 0.0,
            rates: BillRates::default(),
            meters: Vec::new(),
            meter_alert_units: None,
            statements: Vec::new(),
        };
        assert_eq!(odd.reading(), Reading { day: 28, time: NaiveTime::MIN });
    }

    #[test]
    fn a_stored_config_without_meters_keeps_the_two_meter_home_and_a_new_one_has_one() {
        let stored: EnergyConfig = serde_json::from_str(r#"{"bill_reading_day": 12}"#).unwrap();
        assert_eq!(stored.meter_ids(), vec![1, 2]);
        assert_eq!(stored.default_meter(), None);
        let fresh = EnergyConfig::default();
        assert_eq!(fresh.meter_ids(), vec![1]);
        assert_eq!(fresh.default_meter(), Some(1));
        let three: EnergyConfig = serde_json::from_str(r#"{"meters": [{"id": 1}, {"id": 2, "name": "Upstairs"}, {"id": 3}]}"#).unwrap();
        assert_eq!(three.meter_ids(), vec![1, 2, 3]);
        assert_eq!(three.meters[1].name.as_deref(), Some("Upstairs"));
        let round: EnergyConfig = serde_json::from_str(&serde_json::to_string(&fresh).unwrap()).unwrap();
        assert_eq!(round, fresh);
    }

    #[test]
    fn meter_alert_units_default_on_and_can_be_turned_off() {
        let stored: EnergyConfig = serde_json::from_str(r#"{"bill_reading_day": 12}"#).unwrap();
        assert_eq!(stored.meter_alert_units, Some(190.0));
        let off: EnergyConfig = serde_json::from_str(r#"{"meter_alert_units": null}"#).unwrap();
        assert_eq!(off.meter_alert_units, None);
        let round: EnergyConfig = serde_json::from_str(&serde_json::to_string(&off).unwrap()).unwrap();
        assert_eq!(round.meter_alert_units, None);
    }

    #[test]
    fn the_meter_in_use_alerts_once_past_the_limit_and_names_the_emptiest_other() {
        let meters = vec![
            MeterInfo { id: 1, name: None },
            MeterInfo { id: 2, name: Some("Upstairs".into()) },
            MeterInfo { id: 3, name: None },
        ];
        let units = |id: u8| [195.4, 120.0, 80.0][usize::from(id) - 1];
        let start = at(11, 57);
        assert_eq!(limit_alert(200.0, &meters, Some(1), units, start), None);
        assert_eq!(limit_alert(190.0, &meters, None, units, start), None);
        let alert = limit_alert(190.0, &meters, Some(1), units, start).unwrap();
        assert_eq!(alert.meter, 1);
        assert_eq!(alert.title, "Meter 1 passed 190 units");
        assert_eq!(alert.body, "It's at 195 units this bill. Switch to Meter 3, which is at 80.");
        let full = limit_alert(50.0, &meters, Some(2), units, start).unwrap();
        assert_eq!(full.title, "Upstairs passed 50 units");
        assert_eq!(full.body, "It's at 120 units this bill, and every meter has passed 50.");
        assert_eq!(limit_alert(190.0, &meters, Some(4), units, start), None);
    }

    #[test]
    fn a_single_meter_alerts_without_being_switched_to() {
        let meters = vec![MeterInfo { id: 1, name: None }];
        let alert = limit_alert(190.0, &meters, None, |_| 190.0, at(11, 57)).unwrap();
        assert_eq!(alert.title, "Your meter passed 190 units");
        assert_eq!(alert.body, "It's at 190 units this bill.");
    }

    #[test]
    fn the_opening_reading_is_the_one_nearest_the_bill_start() {
        let reading = |at: NaiveDateTime, meter2: f64| MeterReading::pair(at, 0.0, meter2);
        let start = at(11, 57) - Duration::days(7);
        let previous = start - Duration::days(30);
        let readings = [
            reading(previous - Duration::days(1), 1700.0),
            reading(start + Duration::days(2), 1872.26),
            reading(at(10, 38), 1892.0),
        ];
        let (opening, latest) = bill_readings(&readings, start, previous, at(12, 0));
        assert_eq!(opening.map(|r| r.meter(2)), Some(1872.26));
        assert_eq!(latest.map(|r| r.meter(2)), Some(1892.0));
        let (opening, latest) = bill_readings(&readings[..2], start, previous, at(12, 0));
        assert_eq!(opening.map(|r| r.meter(2)), Some(1872.26));
        assert_eq!(latest, None, "a lone opening reading has nothing to compare with");
    }

    #[test]
    fn switch_defaults_to_now() {
        assert_eq!(switch_time(at(14, 5), None, None), Ok(at(14, 5)));
        assert_eq!(switch_time(at(14, 5), None, Some("  ")), Ok(at(14, 5)));
    }

    #[test]
    fn switch_can_be_backdated_within_today() {
        assert_eq!(switch_time(at(14, 5), Some(at(9, 0)), Some("13:30")), Ok(at(13, 30)));
    }

    #[test]
    fn switch_rejects_future_bad_and_out_of_order_times() {
        assert!(switch_time(at(14, 5), None, Some("15:00")).is_err());
        assert!(switch_time(at(14, 5), None, Some("2pm")).is_err());
        assert!(switch_time(at(14, 5), Some(at(13, 0)), Some("12:00")).is_err());
        let yesterday_evening = at(22, 0) - Duration::days(1);
        assert_eq!(switch_time(at(0, 30), Some(yesterday_evening), Some("00:10")), Ok(at(0, 10)));
    }
}
