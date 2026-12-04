use std::collections::BTreeMap;

use chrono::{Datelike, Duration, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Timelike};
use chrono_tz::Tz;
use serde::ser::{SerializeStruct, Serializer};
use serde::Serialize;

use crate::inverter::client::HistoryPoint;
use crate::inverter::types::MAINS_PRESENT_VOLTS;

pub const HISTORY_KEYS: [&str; 5] = [
    "load_power",
    "pvInputPower",
    "batteryDischargeCurrent",
    "batteryVoltage",
    "acInputVoltage",
];
const MAX_POINT_SPAN_MINUTES: i64 = 10;
const LAST_POINT_SPAN_MINUTES: i64 = 5;

pub const MAX_METERS: usize = 4;

pub type PerMeter = [f64; MAX_METERS];

fn slot(id: u8) -> Option<usize> {
    usize::from(id).checked_sub(1).filter(|index| *index < MAX_METERS)
}

pub fn per_meter(values: &PerMeter, id: u8) -> f64 {
    slot(id).map_or(0.0, |index| values[index])
}

pub fn per_meter_from(pairs: &[(u8, f64)]) -> PerMeter {
    let mut values = [0.0; MAX_METERS];
    for (id, kwh) in pairs {
        if let Some(index) = slot(*id) {
            values[index] = *kwh;
        }
    }
    values
}

pub fn per_meter_map(values: &PerMeter) -> BTreeMap<String, f64> {
    values.iter().enumerate().map(|(index, kwh)| ((index + 1).to_string(), *kwh)).collect()
}

fn sum_meters(values: &PerMeter, meters: &[u8]) -> f64 {
    meters.iter().fold(0.0, |total, id| total + per_meter(values, *id))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnitPoint {
    pub at: NaiveDateTime,
    pub house_w: f64,
    pub pv_w: f64,
    pub discharge_w: f64,
    pub grid_on: bool,
}

/// Local-time points with the values the unit count needs; points missing the
/// house load or the grid voltage can't be attributed and are dropped.
pub fn unit_points(points: &[HistoryPoint], tz: Tz) -> Vec<UnitPoint> {
    let mut converted: Vec<UnitPoint> = points
        .iter()
        .filter_map(|point| {
            let house_kw = point.value("load_power")?;
            let ac_volts = point.value("acInputVoltage")?;
            let discharge_w = point.value("batteryDischargeCurrent").unwrap_or(0.0)
                * point.value("batteryVoltage").unwrap_or(0.0);
            Some(UnitPoint {
                at: point.at.with_timezone(&tz).naive_local().with_nanosecond(0)?,
                house_w: (house_kw * 1000.0).max(0.0),
                pv_w: (point.value("pvInputPower").unwrap_or(0.0) * 1000.0).max(0.0),
                discharge_w: discharge_w.max(0.0),
                grid_on: ac_volts >= MAINS_PRESENT_VOLTS,
            })
        })
        .collect();
    converted.sort_by_key(|point| point.at);
    converted
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MeterSwitch {
    pub at: NaiveDateTime,
    pub meter: u8,
}

/// The meter the changeover switch was on at `at`, from switches sorted oldest
/// first; `None` before the first recorded switch.
pub fn meter_at(switches: &[MeterSwitch], at: NaiveDateTime) -> Option<u8> {
    switches.iter().take_while(|switch| switch.at <= at).last().map(|switch| switch.meter)
}

/// A stretch of past time the homeowner says was on one meter. It moves the
/// units nobody assigned in that stretch to the meter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MeterAssignment {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub meter: u8,
}

impl MeterAssignment {
    pub fn overlaps(&self, other: &MeterAssignment) -> bool {
        self.from < other.to && other.from < self.to
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GridSplit {
    pub grid_kwh: f64,
    pub meters_kwh: PerMeter,
    pub unassigned_kwh: f64,
}

impl Serialize for GridSplit {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("GridSplit", 5)?;
        out.serialize_field("grid_kwh", &self.grid_kwh)?;
        out.serialize_field("meter1_kwh", &self.meter(1))?;
        out.serialize_field("meter2_kwh", &self.meter(2))?;
        out.serialize_field("unassigned_kwh", &self.unassigned_kwh)?;
        out.serialize_field("per_meter", &per_meter_map(&self.meters_kwh))?;
        out.end()
    }
}

impl GridSplit {
    pub fn meter(&self, id: u8) -> f64 {
        per_meter(&self.meters_kwh, id)
    }

    pub fn with_meter(mut self, id: u8, kwh: f64) -> GridSplit {
        if let Some(index) = slot(id) {
            self.meters_kwh[index] = kwh;
        }
        self
    }

    fn add(&mut self, meter: Option<u8>, kwh: f64) {
        self.grid_kwh += kwh;
        match meter.and_then(slot) {
            Some(index) => self.meters_kwh[index] += kwh,
            None => self.unassigned_kwh += kwh,
        }
    }

    fn scaled(&self, factor: f64) -> GridSplit {
        GridSplit {
            grid_kwh: self.grid_kwh * factor,
            meters_kwh: self.meters_kwh.map(|kwh| kwh * factor),
            unassigned_kwh: self.unassigned_kwh * factor,
        }
    }

    fn minus(&self, other: &GridSplit) -> GridSplit {
        self.plus(&other.scaled(-1.0))
    }

    fn plus(mut self, other: &GridSplit) -> GridSplit {
        self.grid_kwh += other.grid_kwh;
        for (kwh, extra) in self.meters_kwh.iter_mut().zip(other.meters_kwh) {
            *kwh += extra;
        }
        self.unassigned_kwh += other.unassigned_kwh;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DayUnits {
    pub date: NaiveDate,
    #[serde(flatten)]
    pub grid: GridSplit,
    pub house_kwh: f64,
    pub solar_kwh: f64,
    pub battery_kwh: f64,
    pub grid_off_minutes: f64,
    pub data_hours: f64,
    /// The inverter's own draw from the grid, already included in `grid`.
    pub standby_kwh: f64,
}

impl DayUnits {
    pub fn empty(date: NaiveDate) -> Self {
        Self {
            date,
            grid: GridSplit::default(),
            house_kwh: 0.0,
            solar_kwh: 0.0,
            battery_kwh: 0.0,
            grid_off_minutes: 0.0,
            data_hours: 0.0,
            standby_kwh: 0.0,
        }
    }

    pub fn has_data(&self) -> bool {
        self.house_kwh > 0.0
    }

    pub fn grid_on_hours(&self) -> f64 {
        (self.data_hours - self.grid_off_minutes / 60.0).max(0.0)
    }

    /// Adds the inverter's own draw from the grid, which its load reading never
    /// shows, for every hour the grid was up. It goes to the day's meters in
    /// the same shares as the rest of the day's units.
    pub fn with_standby(mut self, watts: f64, default_meter: Option<u8>) -> DayUnits {
        let extra = watts.max(0.0) * self.grid_on_hours() / 1000.0;
        if extra <= 0.0 {
            return self;
        }
        if let Some(index) = default_meter.and_then(slot) {
            self.grid.meters_kwh[index] += extra;
        } else {
            let total = self.grid.grid_kwh;
            let share = |part: f64| if total > 0.0 { part / total } else { 0.0 };
            let mut rest = 1.0;
            for kwh in self.grid.meters_kwh.iter_mut() {
                let part = share(*kwh);
                *kwh += extra * part;
                rest -= part;
            }
            self.grid.unassigned_kwh += extra * rest;
        }
        self.grid.grid_kwh += extra;
        self.standby_kwh += extra;
        self
    }

    /// Moves the unassigned units in `window` to the meters in `assignments`,
    /// pro rata by the clock. Only the time before the first changeover is
    /// unassigned, so that is the stretch the assignments are measured against.
    pub fn with_assignments(
        mut self,
        window: (NaiveDateTime, NaiveDateTime),
        first_switch: Option<NaiveDateTime>,
        assignments: &[MeterAssignment],
        default_meter: Option<u8>,
    ) -> DayUnits {
        if let Some(index) = default_meter.and_then(slot) {
            self.grid.meters_kwh[index] += self.grid.unassigned_kwh;
            self.grid.unassigned_kwh = 0.0;
            return self;
        }
        let unassigned_until = first_switch.map_or(window.1, |at| at.min(window.1));
        let span = (unassigned_until - window.0).num_seconds() as f64;
        if span <= 0.0 {
            return self;
        }
        let original = self.grid.unassigned_kwh;
        for assignment in assignments {
            let overlap = (assignment.to.min(unassigned_until) - assignment.from.max(window.0)).num_seconds() as f64;
            if overlap <= 0.0 {
                continue;
            }
            let Some(index) = slot(assignment.meter) else { continue };
            let moved = (original * overlap / span).min(self.grid.unassigned_kwh);
            self.grid.unassigned_kwh -= moved;
            self.grid.meters_kwh[index] += moved;
        }
        self
    }

    fn scaled(&self, factor: f64) -> DayUnits {
        DayUnits {
            date: self.date,
            grid: self.grid.scaled(factor),
            house_kwh: self.house_kwh * factor,
            solar_kwh: self.solar_kwh * factor,
            battery_kwh: self.battery_kwh * factor,
            grid_off_minutes: self.grid_off_minutes * factor,
            data_hours: self.data_hours * factor,
            standby_kwh: self.standby_kwh * factor,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HourUnits {
    pub hour: u32,
    pub grid_kwh: f64,
    pub house_kwh: f64,
    pub solar_kwh: f64,
    pub battery_kwh: f64,
}

/// Where each watt of house load came from at one point: solar first, then
/// battery discharge, and the rest from the grid while it is up. During an
/// outage whatever solar didn't cover came from the battery.
pub fn split_point(point: &UnitPoint) -> (f64, f64, f64) {
    let solar = point.pv_w.min(point.house_w);
    let rest = point.house_w - solar;
    if !point.grid_on {
        return (solar, rest, 0.0);
    }
    let battery = point.discharge_w.min(rest);
    (solar, battery, rest - battery)
}

/// Energy used between `from` and `until`. Each point stands for the time until
/// the next one, capped so a gap in the log doesn't count as hours of the same
/// load, and clipped to the window so a reading time can split a day exactly.
pub fn compute_window(
    points: &[UnitPoint],
    switches: &[MeterSwitch],
    default_meter: Option<u8>,
    from: NaiveDateTime,
    until: NaiveDateTime,
) -> (DayUnits, Vec<HourUnits>) {
    let day_end = from.date().and_time(NaiveTime::MIN) + Duration::days(1);
    let mut units = DayUnits::empty(from.date());
    let mut hourly: Vec<HourUnits> = (0..24)
        .map(|hour| HourUnits { hour, grid_kwh: 0.0, house_kwh: 0.0, solar_kwh: 0.0, battery_kwh: 0.0 })
        .collect();
    for (index, point) in points.iter().enumerate() {
        let covered_until = match points.get(index + 1) {
            Some(next) => next.at.min(point.at + Duration::minutes(MAX_POINT_SPAN_MINUTES)),
            None => point.at + Duration::minutes(LAST_POINT_SPAN_MINUTES),
        };
        let start = point.at.max(from);
        let end = covered_until.min(until);
        if end <= start {
            continue;
        }
        let hours = (end - start).num_seconds() as f64 / 3600.0;
        let (solar, battery, grid) = split_point(point);
        let kwh = |watts: f64| watts * hours / 1000.0;
        units.grid.add(meter_at(switches, start).or(default_meter), kwh(grid));
        units.house_kwh += kwh(point.house_w);
        units.solar_kwh += kwh(solar);
        units.battery_kwh += kwh(battery);
        units.data_hours += hours;
        if !point.grid_on {
            units.grid_off_minutes += hours * 60.0;
        }
        if start < day_end {
            let hour = &mut hourly[start.hour() as usize];
            hour.grid_kwh += kwh(grid);
            hour.house_kwh += kwh(point.house_w);
            hour.solar_kwh += kwh(solar);
            hour.battery_kwh += kwh(battery);
        }
    }
    let hours_so_far = if until < day_end { until.hour() + 1 } else { 24 };
    hourly.truncate(hours_so_far as usize);
    (units, hourly)
}

/// Grid units for one local day, up to `now` if the day isn't over.
pub fn compute_day(
    points: &[UnitPoint],
    switches: &[MeterSwitch],
    default_meter: Option<u8>,
    day: NaiveDate,
    now: NaiveDateTime,
) -> (DayUnits, Vec<HourUnits>) {
    let day_start = day.and_time(NaiveTime::MIN);
    compute_window(points, switches, default_meter, day_start, now.min(day_start + Duration::days(1)))
}

/// The UTC window covering one local day, for the history request.
pub fn day_window(day: NaiveDate, tz: Tz) -> Option<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)> {
    let start = tz.from_local_datetime(&day.and_time(NaiveTime::MIN)).earliest()?;
    let end = tz
        .from_local_datetime(&day.and_hms_opt(23, 59, 59)?)
        .latest()?;
    Some((start.with_timezone(&chrono::Utc), end.with_timezone(&chrono::Utc)))
}

/// When the meters are read each month: a day (1–28) and a time of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub day: u32,
    pub time: NaiveTime,
}

fn shift_months(at: NaiveDateTime, months: i32) -> NaiveDateTime {
    let shifted = if months >= 0 {
        at.checked_add_months(Months::new(months as u32))
    } else {
        at.checked_sub_months(Months::new(months.unsigned_abs()))
    };
    shifted.unwrap_or(at)
}

impl Reading {
    /// The reading that opened the bill period running at `now`.
    pub fn period_start(&self, now: NaiveDateTime) -> NaiveDateTime {
        let date = now.date();
        let this_month = date.with_day(self.day.clamp(1, 28)).unwrap_or(date).and_time(self.time);
        if now >= this_month {
            this_month
        } else {
            shift_months(this_month, -1)
        }
    }

    pub fn previous_period_start(&self, now: NaiveDateTime) -> NaiveDateTime {
        shift_months(self.period_start(now), -1)
    }
}

pub fn next_period_start(start: NaiveDateTime) -> NaiveDateTime {
    shift_months(start, 1)
}

/// A reading day's units before and after the reading time.
#[derive(Debug, Clone, PartialEq)]
pub struct DaySplit {
    pub before: DayUnits,
    pub after: DayUnits,
}

impl DaySplit {
    pub fn with_standby(self, watts: f64, default_meter: Option<u8>) -> DaySplit {
        DaySplit { before: self.before.with_standby(watts, default_meter), after: self.after.with_standby(watts, default_meter) }
    }
}

impl DaySplit {
    pub fn with_assignments(self, at: NaiveDateTime, day_end: NaiveDateTime, first_switch: Option<NaiveDateTime>, assignments: &[MeterAssignment], default_meter: Option<u8>) -> DaySplit {
        let day_start = at.date().and_time(NaiveTime::MIN);
        let cut = at.min(day_end);
        DaySplit {
            before: self.before.with_assignments((day_start, cut), first_switch, assignments, default_meter),
            after: self.after.with_assignments((cut, day_end), first_switch, assignments, default_meter),
        }
    }
}

pub fn split_day(points: &[UnitPoint], switches: &[MeterSwitch], default_meter: Option<u8>, at: NaiveDateTime, now: NaiveDateTime) -> DaySplit {
    let day_start = at.date().and_time(NaiveTime::MIN);
    let day_end = (day_start + Duration::days(1)).min(now);
    let (before, _) = compute_window(points, switches, default_meter, day_start, at.min(day_end));
    let (after, _) = compute_window(points, switches, default_meter, at, day_end);
    DaySplit { before, after }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BillPeriod {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub days_total: u32,
    pub days_with_data: u32,
    pub so_far: GridSplit,
    pub house_kwh: f64,
    pub standby_kwh: f64,
    /// Hours of the period so far that the inverter's log covers, against the
    /// hours that have passed; a gap means units that weren't counted.
    pub log_hours: f64,
    pub elapsed_hours: f64,
    /// For the running period: what it adds up to if the rest of it uses the
    /// grid like the days so far, with the remaining units going to the meter
    /// the switch is on now.
    pub projected: Option<GridSplit>,
}

fn day_fraction(time: NaiveTime) -> f64 {
    time.num_seconds_from_midnight() as f64 / 86_400.0
}

/// Units between one reading and the next. The two reading days count only
/// the part after (or before) the reading time: exactly when that day's log is
/// in `splits`, otherwise pro rata by the clock.
pub fn bill_period(
    days: &[DayUnits],
    splits: &BTreeMap<NaiveDate, DaySplit>,
    start: NaiveDateTime,
    now: NaiveDateTime,
    active_meter: Option<u8>,
) -> BillPeriod {
    let next = next_period_start(start);
    let (first, last) = (start.date(), next.date());
    let mut so_far = GridSplit::default();
    let mut standby_kwh = 0.0;
    let mut house_kwh = 0.0;
    let mut log_hours = 0.0;
    let mut days_with_data = 0;
    for day in days.iter().filter(|day| day.date >= first && day.date <= last) {
        let part = if day.date == first {
            splits.get(&first).map(|split| split.after.clone()).unwrap_or_else(|| day.scaled(1.0 - day_fraction(start.time())))
        } else if day.date == last {
            splits.get(&last).map(|split| split.before.clone()).unwrap_or_else(|| day.scaled(day_fraction(next.time())))
        } else {
            day.clone()
        };
        so_far = so_far.plus(&part.grid);
        standby_kwh += part.standby_kwh;
        house_kwh += part.house_kwh;
        log_hours += part.data_hours;
        if day.has_data() && day.date < last {
            days_with_data += 1;
        }
    }
    let projected = (now >= start && now < next).then(|| {
        let elapsed_days = (now - start).num_seconds() as f64 / 86_400.0;
        let remaining_days = (next - now).num_seconds() as f64 / 86_400.0;
        let per_day = if elapsed_days >= 0.25 { so_far.grid_kwh / elapsed_days } else { 0.0 };
        let mut projected = so_far;
        projected.add(active_meter, per_day * remaining_days);
        projected
    });
    BillPeriod {
        start,
        end: next,
        days_total: (last - first).num_days() as u32,
        days_with_data,
        so_far,
        house_kwh,
        standby_kwh,
        log_hours,
        elapsed_hours: (now.min(next) - start).num_seconds().max(0) as f64 / 3600.0,
        projected,
    }
}

const SWITCH_ROUND_MINUTES: i64 = 30;
const NIGHT_FROM: (u32, u32) = (22, 30);
const NIGHT_UNTIL: (u32, u32) = (7, 0);

/// The pace behind a planned switch is hours wide, so it is rounded to the
/// half hour and moved out of the night to whichever edge is nearer.
pub fn friendly_switch_time(at: NaiveDateTime) -> NaiveDateTime {
    let step = SWITCH_ROUND_MINUTES * 60;
    let since_midnight = at.time().num_seconds_from_midnight() as i64;
    let rounded = at.date().and_time(NaiveTime::MIN) + Duration::seconds((since_midnight + step / 2) / step * step);
    let (evening, morning) = (
        NaiveTime::from_hms_opt(NIGHT_FROM.0, NIGHT_FROM.1, 0).unwrap_or(NaiveTime::MIN),
        NaiveTime::from_hms_opt(NIGHT_UNTIL.0, NIGHT_UNTIL.1, 0).unwrap_or(NaiveTime::MIN),
    );
    if (morning..=evening).contains(&rounded.time()) {
        return rounded;
    }
    let night_start = if rounded.time() > evening { rounded.date() } else { rounded.date() - Duration::days(1) };
    let (before, after) = (night_start.and_time(evening), (night_start + Duration::days(1)).and_time(morning));
    if rounded - before <= after - rounded { before } else { after }
}

/// What the meters' registers showed at one moment, typed in by hand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeterReading {
    pub at: NaiveDateTime,
    pub registers: PerMeter,
}

impl MeterReading {
    pub fn pair(at: NaiveDateTime, meter1: f64, meter2: f64) -> Self {
        Self { at, registers: per_meter_from(&[(1, meter1), (2, meter2)]) }
    }

    pub fn meter(&self, id: u8) -> f64 {
        per_meter(&self.registers, id)
    }
}

impl Serialize for MeterReading {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("MeterReading", 4)?;
        out.serialize_field("at", &self.at)?;
        out.serialize_field("meter1", &self.meter(1))?;
        out.serialize_field("meter2", &self.meter(2))?;
        out.serialize_field("values", &per_meter_map(&self.registers))?;
        out.end()
    }
}

/// Units counted from `at` until now: the rest of `at`'s day (exactly when its
/// log is in `split`, otherwise pro rata by the clock) and every day after it.
pub fn counted_since(days: &[DayUnits], split: Option<&DaySplit>, at: NaiveDateTime) -> GridSplit {
    days.iter().filter(|day| day.date >= at.date()).fold(GridSplit::default(), |total, day| {
        if day.date > at.date() {
            return total.plus(&day.grid);
        }
        let part = split.map(|split| split.after.grid).unwrap_or_else(|| day.grid.scaled(1.0 - day_fraction(at.time())));
        total.plus(&part)
    })
}

/// The count's shortfall is only trusted within these bounds.
const MIN_FACTOR_BASIS_KWH: f64 = 1.0;
const FACTOR_RANGE: (f64, f64) = (0.5, 3.0);

/// Units this bill by the meters themselves: the registers' rise between the
/// two readings, plus what was counted from the bill start to the first one and
/// since the latest one, scaled by how far the count was off between them. The
/// first reading needn't be at the bill start: IESCO's pro-rata bills date the
/// reading a couple of days before the meter was actually read.
#[derive(Debug, Clone, PartialEq)]
pub struct MetersNow {
    pub start: MeterReading,
    pub latest: MeterReading,
    /// Units the log counted between the two readings.
    pub counted_kwh: f64,
    pub factor: f64,
    pub meters_kwh: PerMeter,
}

impl MetersNow {
    pub fn meter(&self, id: u8) -> f64 {
        per_meter(&self.meters_kwh, id)
    }
}

impl Serialize for MetersNow {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("MetersNow", 7)?;
        out.serialize_field("start", &self.start)?;
        out.serialize_field("latest", &self.latest)?;
        out.serialize_field("counted_kwh", &self.counted_kwh)?;
        out.serialize_field("factor", &self.factor)?;
        out.serialize_field("meter1_kwh", &self.meter(1))?;
        out.serialize_field("meter2_kwh", &self.meter(2))?;
        out.serialize_field("per_meter", &per_meter_map(&self.meters_kwh))?;
        out.end()
    }
}

pub fn meters_now(
    meters: &[u8],
    start: MeterReading,
    latest: MeterReading,
    so_far: &GridSplit,
    since_start: &GridSplit,
    since_latest: &GridSplit,
) -> Option<MetersNow> {
    let rises = meters.iter().map(|id| latest.meter(*id) - start.meter(*id));
    if rises.clone().any(|rise| rise < 0.0) || latest.at <= start.at {
        return None;
    }
    let rise_total = rises.fold(0.0, |total, rise| total + rise);
    let counted_kwh = (since_start.grid_kwh - since_latest.grid_kwh).max(0.0);
    let factor = if counted_kwh >= MIN_FACTOR_BASIS_KWH && rise_total > 0.0 {
        (rise_total / counted_kwh).clamp(FACTOR_RANGE.0, FACTOR_RANGE.1)
    } else {
        1.0
    };
    let before = so_far.minus(since_start);
    let mut meters_kwh = [0.0; MAX_METERS];
    for id in meters {
        if let Some(index) = slot(*id) {
            let rise = latest.registers[index] - start.registers[index];
            meters_kwh[index] = (rise + (before.meters_kwh[index] + since_latest.meters_kwh[index]) * factor).max(0.0);
        }
    }
    Some(MetersNow { start, latest, counted_kwh, factor, meters_kwh })
}

/// What the electricity company billed each meter for one bill period.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BilledUnits {
    pub start: NaiveDateTime,
    pub units: PerMeter,
}

impl BilledUnits {
    pub fn pair(start: NaiveDateTime, meter1: f64, meter2: f64) -> Self {
        Self { start, units: per_meter_from(&[(1, meter1), (2, meter2)]) }
    }

    pub fn meter(&self, id: u8) -> f64 {
        per_meter(&self.units, id)
    }
}

impl Serialize for BilledUnits {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("BilledUnits", 4)?;
        out.serialize_field("start", &self.start)?;
        out.serialize_field("meter1", &self.meter(1))?;
        out.serialize_field("meter2", &self.meter(2))?;
        out.serialize_field("values", &per_meter_map(&self.units))?;
        out.end()
    }
}

/// Meters this close at the reading count as even, so the advice doesn't flip
/// back and forth over a few hours of use.
const BALANCE_TOLERANCE_UNITS: f64 = 1.0;
const BALANCE_TOLERANCE_SHARE: f64 = 0.05;

#[derive(Debug, Clone, PartialEq)]
pub struct MeterBalance {
    /// Each meter's even share of the bill's projected units, leaving out
    /// units that aren't assigned to a meter.
    pub target_kwh: f64,
    /// The meter to move the changeover to; `None` means stay put until the reading.
    pub switch_to: Option<u8>,
    /// When to move it at the bill's pace so far; at or before now means now.
    pub switch_at: Option<NaiveDateTime>,
    /// Where each meter ends up at the reading if the advice is followed.
    pub meters_kwh: PerMeter,
}

impl MeterBalance {
    pub fn meter(&self, id: u8) -> f64 {
        per_meter(&self.meters_kwh, id)
    }
}

impl Serialize for MeterBalance {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("MeterBalance", 6)?;
        out.serialize_field("target_kwh", &self.target_kwh)?;
        out.serialize_field("switch_to", &self.switch_to)?;
        out.serialize_field("switch_at", &self.switch_at)?;
        out.serialize_field("meter1_kwh", &self.meter(1))?;
        out.serialize_field("meter2_kwh", &self.meter(2))?;
        out.serialize_field("per_meter", &per_meter_map(&self.meters_kwh))?;
        out.end()
    }
}

/// When to move the changeover so both meters end the running bill with about
/// the same units. One switch is enough: stay on the active meter until it has
/// its even share, then let the other take the rest. Real meter readings, when
/// there are any, replace the count and correct its pace.
pub fn meter_balance(
    period: &BillPeriod,
    meters: &[u8],
    active: Option<u8>,
    now: NaiveDateTime,
    reading: Option<&MetersNow>,
) -> Option<MeterBalance> {
    let active = active.filter(|meter| meters.contains(meter))?;
    if meters.len() < 2 {
        return None;
    }
    let projected = period.projected?;
    let remaining_days = (period.end - now).num_seconds() as f64 / 86_400.0;
    let factor = reading.map_or(1.0, |reading| reading.factor);
    let remaining = (projected.grid_kwh - period.so_far.grid_kwh) * factor;
    if remaining_days <= 0.0 || remaining <= 0.0 {
        return None;
    }
    let per_day = remaining / remaining_days;
    let current = reading.map_or(period.so_far.meters_kwh, |reading| reading.meters_kwh);
    let on = per_meter(&current, active);
    let mut kwh = [0.0; MAX_METERS];
    if let [first, second] = meters {
        let other = if *first == active { *second } else { *first };
        let off = per_meter(&current, other);
        let target = (on + off + remaining) / 2.0;
        let tolerance = BALANCE_TOLERANCE_UNITS.max(target * 2.0 * BALANCE_TOLERANCE_SHARE);
        let (on_end, switch_to, switch_at) = if on + remaining <= off + tolerance {
            (on + remaining, None, None)
        } else {
            let stay = (target - on).max(0.0);
            let at = if stay > 0.0 {
                friendly_switch_time(now + Duration::seconds((stay / per_day * 86_400.0).round() as i64)).max(now)
            } else {
                now
            };
            (on + stay, Some(other), Some(at))
        };
        let off_end = on + off + remaining - on_end;
        for (id, value) in [(active, on_end), (other, off_end)] {
            if let Some(index) = slot(id) {
                kwh[index] = value;
            }
        }
        return Some(MeterBalance { target_kwh: target, switch_to, switch_at, meters_kwh: kwh });
    }
    for id in meters {
        if let Some(index) = slot(*id) {
            kwh[index] = current[index];
        }
    }
    let count = meters.len() as f64;
    let target = (sum_meters(&current, meters) + remaining) / count;
    let tolerance = BALANCE_TOLERANCE_UNITS.max(target * count * BALANCE_TOLERANCE_SHARE);
    let mut switch = (None, None);
    let mut on_end = on + remaining;
    if on + remaining > target + tolerance {
        let stay = (target - on).max(0.0);
        let at = if stay > 0.0 {
            friendly_switch_time(now + Duration::seconds((stay / per_day * 86_400.0).round() as i64)).max(now)
        } else {
            now
        };
        let lowest = meters
            .iter()
            .filter(|id| **id != active)
            .fold(None, |best: Option<u8>, id| match best {
                Some(best) if per_meter(&current, best) <= per_meter(&current, *id) => Some(best),
                _ => Some(*id),
            });
        if let Some(next) = lowest {
            on_end = on + stay;
            if let Some(index) = slot(next) {
                kwh[index] += remaining - stay;
            }
            switch = (Some(next), Some(at));
        }
    }
    if let Some(index) = slot(active) {
        kwh[index] = on_end;
    }
    Some(MeterBalance { target_kwh: target, switch_to: switch.0, switch_at: switch.1, meters_kwh: kwh })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 9, day).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    fn point(when: NaiveDateTime, house_w: f64, pv_w: f64, discharge_w: f64, grid_on: bool) -> UnitPoint {
        UnitPoint { at: when, house_w, pv_w, discharge_w, grid_on }
    }

    /// One point every 5 minutes for an hour starting at `hour`.
    fn hour_of(day: u32, hour: u32, house_w: f64, pv_w: f64, discharge_w: f64, grid_on: bool) -> Vec<UnitPoint> {
        (0..12).map(|i| point(at(day, hour, i * 5), house_w, pv_w, discharge_w, grid_on)).collect()
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    fn day(date: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 9, date).unwrap()
    }

    #[test]
    fn solar_mode_without_sun_is_all_grid() {
        let points = hour_of(20, 2, 400.0, 0.0, 0.0, true);
        let (units, hourly) = compute_day(&points, &[], None, day(20), at(21, 0, 0));
        assert!(close(units.grid.grid_kwh, 0.4));
        assert!(close(units.house_kwh, 0.4));
        assert!(close(units.grid.unassigned_kwh, 0.4));
        assert!(close(hourly[2].grid_kwh, 0.4));
        assert_eq!(hourly.len(), 24);
    }

    #[test]
    fn battery_discharge_is_not_counted() {
        let points = hour_of(20, 23, 240.0, 0.0, 330.0, true);
        let (units, _) = compute_day(&points, &[], None, day(20), at(21, 0, 0));
        assert!(close(units.grid.grid_kwh, 0.0));
        assert!(close(units.battery_kwh, 0.24));
    }

    #[test]
    fn only_the_load_solar_misses_is_grid() {
        let points = hour_of(20, 8, 1000.0, 700.0, 0.0, true);
        let (units, _) = compute_day(&points, &[], None, day(20), at(21, 0, 0));
        assert!(close(units.grid.grid_kwh, 0.3));
        assert!(close(units.solar_kwh, 0.7));
        let sunny = hour_of(20, 11, 300.0, 1500.0, 0.0, true);
        let (units, _) = compute_day(&sunny, &[], None, day(20), at(21, 0, 0));
        assert!(close(units.grid.grid_kwh, 0.0));
        assert!(close(units.solar_kwh, 0.3));
    }

    #[test]
    fn outage_counts_nothing_and_the_battery_covers_the_rest() {
        let points = hour_of(20, 12, 1000.0, 700.0, 0.0, false);
        let (units, _) = compute_day(&points, &[], None, day(20), at(21, 0, 0));
        assert!(close(units.grid.grid_kwh, 0.0));
        assert!(close(units.battery_kwh, 0.3));
        assert!(close(units.grid_off_minutes, 60.0));
    }

    #[test]
    fn gaps_are_capped_and_the_last_point_counts_briefly() {
        let points = vec![point(at(20, 1, 0), 600.0, 0.0, 0.0, true), point(at(20, 1, 30), 600.0, 0.0, 0.0, true)];
        let (units, _) = compute_day(&points, &[], None, day(20), at(21, 0, 0));
        assert!(close(units.data_hours, 15.0 / 60.0));
        assert!(close(units.grid.grid_kwh, 0.15));
    }

    #[test]
    fn today_stops_at_now_and_trims_future_hours() {
        let points = hour_of(28, 9, 600.0, 0.0, 0.0, true);
        let (units, hourly) = compute_day(&points, &[], None, day(28), at(28, 9, 30));
        assert!(close(units.data_hours, 0.5));
        assert_eq!(hourly.len(), 10);
    }

    #[test]
    fn a_day_without_load_has_no_data() {
        let (units, hourly) = compute_day(&[], &[], None, day(20), at(21, 0, 0));
        assert!(!units.has_data());
        assert!(hourly.iter().all(|hour| hour.house_kwh == 0.0));
    }

    #[test]
    fn meter_switch_splits_the_day() {
        let switches = [
            MeterSwitch { at: at(20, 12, 0), meter: 1 },
            MeterSwitch { at: at(20, 14, 0), meter: 2 },
        ];
        assert_eq!(meter_at(&switches, at(20, 11, 59)), None);
        assert_eq!(meter_at(&switches, at(20, 12, 0)), Some(1));
        assert_eq!(meter_at(&switches, at(20, 20, 0)), Some(2));
        let points: Vec<UnitPoint> = (11..15).flat_map(|hour| hour_of(20, hour, 500.0, 0.0, 0.0, true)).collect();
        let (units, _) = compute_day(&points, &switches, None, day(20), at(21, 0, 0));
        assert!(close(units.grid.unassigned_kwh, 0.5));
        assert!(close(units.grid.meter(1), 1.0));
        assert!(close(units.grid.meter(2), 0.5));
        assert!(close(units.grid.grid_kwh, 2.0));
    }

    fn reading(day: u32, hour: u32, minute: u32) -> Reading {
        Reading { day, time: NaiveTime::from_hms_opt(hour, minute, 0).unwrap() }
    }

    fn on(month: u32, date: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, month, date).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    #[test]
    fn bill_period_starts_at_the_reading_time() {
        let read = reading(23, 11, 57);
        assert_eq!(read.period_start(on(9, 23, 11, 56)), on(8, 23, 11, 57));
        assert_eq!(read.period_start(on(9, 23, 11, 57)), on(9, 23, 11, 57));
        assert_eq!(read.period_start(on(9, 28, 9, 0)), on(9, 23, 11, 57));
        assert_eq!(read.previous_period_start(on(9, 28, 9, 0)), on(8, 23, 11, 57));
        assert_eq!(next_period_start(on(9, 23, 11, 57)), on(10, 23, 11, 57));
        let january = NaiveDate::from_ymd_opt(2027, 1, 3).unwrap().and_hms_opt(8, 0, 0).unwrap();
        assert_eq!(reading(12, 0, 0).period_start(january), on(12, 12, 0, 0));
    }

    fn day_units(date: NaiveDate, meter1: f64, meter2: f64) -> DayUnits {
        let mut units = DayUnits::empty(date);
        units.grid.add(Some(1), meter1);
        units.grid.add(Some(2), meter2);
        units.house_kwh = 5.0;
        units
    }

    #[test]
    fn bill_period_totals_and_projects_onto_the_active_meter() {
        let days: Vec<DayUnits> = (1..=10).map(|d| day_units(day(d), 1.0, 1.0)).collect();
        let period = bill_period(&days, &BTreeMap::new(), at(1, 0, 0), at(11, 0, 0), Some(2));
        assert_eq!(period.days_total, 30);
        assert_eq!(period.days_with_data, 10);
        assert!(close(period.so_far.grid_kwh, 20.0));
        let projected = period.projected.unwrap();
        assert!(close(projected.grid_kwh, 60.0));
        assert!(close(projected.meter(1), 10.0));
        assert!(close(projected.meter(2), 50.0));
    }

    #[test]
    fn reading_days_count_only_their_side_of_the_reading_time() {
        let august = NaiveDate::from_ymd_opt(2026, 8, 23).unwrap();
        let days = vec![
            day_units(august, 4.0, 0.0),
            day_units(day(1), 1.0, 0.0),
            day_units(day(23), 0.0, 2.0),
            day_units(day(24), 9.0, 9.0),
        ];
        let mut splits = BTreeMap::new();
        let mut before = DayUnits::empty(day(23));
        before.grid.add(Some(2), 0.5);
        before.data_hours = 12.0;
        splits.insert(day(23), DaySplit { before, after: DayUnits::empty(day(23)) });
        let period = bill_period(&days, &splits, on(8, 23, 12, 0), on(9, 28, 9, 0), None);
        assert_eq!(period.end, on(9, 23, 12, 0));
        assert_eq!(period.days_total, 31);
        assert!(close(period.so_far.meter(1), 2.0 + 1.0));
        assert!(close(period.so_far.meter(2), 0.5));
        assert!(close(period.log_hours, 12.0));
        assert!(close(period.elapsed_hours, 31.0 * 24.0));
        assert!(period.projected.is_none());
    }

    #[test]
    fn standby_is_added_for_grid_on_hours_in_the_days_meter_shares() {
        let mut units = day_units(day(24), 3.0, 1.0);
        units.data_hours = 24.0;
        units.grid_off_minutes = 240.0;
        let corrected = units.with_standby(10.0, None);
        assert!(close(corrected.standby_kwh, 0.2));
        assert!(close(corrected.grid.grid_kwh, 4.2));
        assert!(close(corrected.grid.meter(1), 3.15));
        assert!(close(corrected.grid.meter(2), 1.05));
        let mut quiet = DayUnits::empty(day(25));
        quiet.data_hours = 10.0;
        let quiet = quiet.with_standby(10.0, None);
        assert!(close(quiet.grid.unassigned_kwh, 0.1));
    }

    #[test]
    fn split_day_cuts_at_the_reading_minute() {
        let points: Vec<UnitPoint> = (0..24).flat_map(|hour| hour_of(23, hour, 600.0, 0.0, 0.0, true)).collect();
        let switches = [MeterSwitch { at: at(23, 0, 0), meter: 2 }];
        let split = split_day(&points, &switches, None, at(23, 11, 57), at(28, 0, 0));
        assert!(close(split.before.grid.meter(2), 0.6 * (11.0 + 57.0 / 60.0)));
        assert!(close(split.after.grid.meter(2), 0.6 * (12.0 + 3.0 / 60.0)));
        let today = split_day(&points, &switches, None, at(23, 11, 57), at(23, 13, 0));
        assert!(close(today.after.grid.meter(2), 0.6 * (63.0 / 60.0)));
    }

    #[test]
    fn history_points_convert_to_local_time_and_watts() {
        use std::collections::BTreeMap;
        let mut values = BTreeMap::new();
        values.insert("load_power".to_string(), Some(0.24));
        values.insert("pvInputPower".to_string(), Some(0.0));
        values.insert("batteryDischargeCurrent".to_string(), Some(13.0));
        values.insert("batteryVoltage".to_string(), Some(26.0));
        values.insert("acInputVoltage".to_string(), Some(238.7));
        let raw = HistoryPoint { at: "2026-09-20T19:09:59.932Z".parse().unwrap(), values };
        let mut no_voltage = raw.clone();
        no_voltage.values.insert("acInputVoltage".to_string(), None);
        let points = unit_points(&[raw, no_voltage], chrono_tz::Asia::Karachi);
        assert_eq!(points.len(), 1);
        assert_eq!(points[0].at, at(21, 0, 9) + Duration::seconds(59));
        assert!(close(points[0].house_w, 240.0));
        assert!(close(points[0].discharge_w, 338.0));
        assert!(points[0].grid_on);
    }

    fn unassigned_day(kwh: f64) -> DayUnits {
        let mut units = DayUnits::empty(day(26));
        units.grid.grid_kwh = kwh;
        units.grid.unassigned_kwh = kwh;
        units
    }

    #[test]
    fn assigning_a_whole_stretch_moves_all_its_unassigned_units() {
        let window = (at(26, 0, 0), at(27, 0, 0));
        let assignment = MeterAssignment { from: at(25, 12, 0), to: at(27, 6, 0), meter: 2 };
        let units = unassigned_day(1.2).with_assignments(window, None, &[assignment], None);
        assert!(close(units.grid.meter(2), 1.2));
        assert!(close(units.grid.unassigned_kwh, 0.0));
        assert!(close(units.grid.grid_kwh, 1.2), "the total never changes");
    }

    #[test]
    fn a_partial_stretch_moves_its_share_and_only_the_time_before_the_first_switch_counts() {
        let window = (at(26, 0, 0), at(27, 0, 0));
        let first_half = MeterAssignment { from: at(26, 0, 0), to: at(26, 6, 0), meter: 1 };
        let units = unassigned_day(1.0).with_assignments(window, Some(at(26, 12, 0)), &[first_half], None);
        assert!(close(units.grid.meter(1), 0.5), "6 of the 12 unassigned hours");
        assert!(close(units.grid.unassigned_kwh, 0.5));

        let after_the_switch = MeterAssignment { from: at(26, 13, 0), to: at(26, 20, 0), meter: 1 };
        let untouched = unassigned_day(1.0).with_assignments(window, Some(at(26, 12, 0)), &[after_the_switch], None);
        assert!(close(untouched.grid.unassigned_kwh, 1.0));
    }

    fn running_bill(meter1: f64, meter2: f64, remaining: f64) -> BillPeriod {
        let so_far = GridSplit { grid_kwh: meter1 + meter2, unassigned_kwh: 0.0, ..GridSplit::default() }.with_meter(1, meter1).with_meter(2, meter2);
        BillPeriod {
            start: at(1, 0, 0),
            end: on(10, 1, 0, 0),
            days_total: 30,
            days_with_data: 10,
            so_far,
            house_kwh: 0.0,
            standby_kwh: 0.0,
            log_hours: 0.0,
            elapsed_hours: 0.0,
            projected: Some(GridSplit { grid_kwh: so_far.grid_kwh + remaining, ..so_far }),
        }
    }

    #[test]
    fn balance_stays_on_the_behind_meter_until_it_catches_up() {
        let period = running_bill(25.0, 0.0, 20.0);
        let plan = meter_balance(&period, &[1, 2], Some(2), at(21, 0, 0), None).unwrap();
        assert!(close(plan.target_kwh, 22.5));
        assert_eq!(plan.switch_to, None, "meter 2 can't catch up, so it takes all the rest");
        assert!(close(plan.meter(1), 25.0));
        assert!(close(plan.meter(2), 20.0));

        let period = running_bill(0.0, 10.0, 20.0);
        let plan = meter_balance(&period, &[1, 2], Some(2), at(21, 0, 0), None).unwrap();
        assert_eq!(plan.switch_to, Some(1));
        assert_eq!(plan.switch_at, Some(at(23, 12, 0)), "5 units at 2 a day");
        assert!(close(plan.meter(1), 15.0));
        assert!(close(plan.meter(2), 15.0));
    }

    #[test]
    fn switch_times_round_to_the_half_hour_and_skip_the_night() {
        assert_eq!(friendly_switch_time(at(9, 14, 44)), at(9, 14, 30));
        assert_eq!(friendly_switch_time(at(9, 14, 46)), at(9, 15, 0));
        assert_eq!(friendly_switch_time(at(9, 22, 30)), at(9, 22, 30));
        assert_eq!(friendly_switch_time(at(9, 23, 50)), at(9, 22, 30));
        assert_eq!(friendly_switch_time(at(10, 2, 10)), at(9, 22, 30));
        assert_eq!(friendly_switch_time(at(10, 5, 0)), at(10, 7, 0));
        assert_eq!(friendly_switch_time(at(10, 7, 0)), at(10, 7, 0));
    }

    #[test]
    fn balance_says_switch_now_when_the_active_meter_is_already_ahead() {
        let period = running_bill(2.0, 20.0, 10.0);
        let plan = meter_balance(&period, &[1, 2], Some(2), at(21, 0, 0), None).unwrap();
        assert_eq!(plan.switch_to, Some(1));
        assert_eq!(plan.switch_at, Some(at(21, 0, 0)));
        assert!(close(plan.meter(1), 12.0));
        assert!(close(plan.meter(2), 20.0));
    }

    #[test]
    fn balance_holds_when_the_meters_end_close_enough() {
        let period = running_bill(15.4, 10.0, 5.0);
        let plan = meter_balance(&period, &[1, 2], Some(2), at(21, 0, 0), None).unwrap();
        assert_eq!(plan.switch_to, None);
        assert!(meter_balance(&period, &[1, 2], None, at(21, 0, 0), None).is_none());
    }

    fn register(when: NaiveDateTime, meter1: f64, meter2: f64) -> MeterReading {
        MeterReading::pair(when, meter1, meter2)
    }

    #[test]
    fn meters_now_takes_the_register_rise_and_scales_what_was_counted_since() {
        let so_far = GridSplit { grid_kwh: 25.0, ..GridSplit::default() }.with_meter(1, 3.0).with_meter(2, 22.0);
        let since = GridSplit { grid_kwh: 3.0, ..GridSplit::default() }.with_meter(2, 3.0);
        let meters = meters_now(&[1, 2], register(at(21, 12, 0), 1000.0, 5000.0), register(at(28, 12, 0), 1005.5, 5022.0), &so_far, &so_far, &since).unwrap();
        assert!(close(meters.counted_kwh, 22.0));
        assert!(close(meters.factor, 27.5 / 22.0));
        assert!(close(meters.meter(1), 5.5));
        assert!(close(meters.meter(2), 22.0 + 3.0 * 1.25));
        assert!(meters_now(&[1, 2], register(at(21, 12, 0), 1000.0, 5000.0), register(at(28, 12, 0), 999.0, 5022.0), &so_far, &so_far, &since).is_none());
    }

    #[test]
    fn a_reading_taken_after_the_bill_start_adds_what_was_counted_before_it() {
        let split = |meter1: f64, meter2: f64| GridSplit { grid_kwh: meter1 + meter2, unassigned_kwh: 0.0, ..GridSplit::default() }.with_meter(1, meter1).with_meter(2, meter2);
        let so_far = split(3.0, 17.0);
        let since_photo = split(0.0, 15.0);
        let since_latest = split(0.0, 1.0);
        let meters = meters_now(&[1, 2], register(at(23, 12, 0), 4309.42, 1872.26), register(at(30, 12, 0), 4309.42, 1889.06), &so_far, &since_photo, &since_latest).unwrap();
        assert!(close(meters.counted_kwh, 14.0));
        assert!(close(meters.factor, 1.2));
        assert!(close(meters.meter(1), 3.0 * 1.2), "the two days before the photo were all on meter 1");
        assert!(close(meters.meter(2), 16.8 + (2.0 + 1.0) * 1.2));
    }

    #[test]
    fn balance_uses_the_meters_and_their_pace() {
        let period = running_bill(3.0, 22.0, 10.0);
        let so_far = period.so_far;
        let meters = meters_now(&[1, 2], register(at(1, 0, 0), 0.0, 0.0), register(at(21, 0, 0), 5.0, 25.0), &so_far, &so_far, &GridSplit::default()).unwrap();
        let plan = meter_balance(&period, &[1, 2], Some(2), at(21, 0, 0), Some(&meters)).unwrap();
        assert!(close(meters.factor, 1.2));
        assert_eq!(plan.switch_to, Some(1));
        assert_eq!(plan.switch_at, Some(at(21, 0, 0)));
        assert!(close(plan.meter(1), 17.0));
        assert!(close(plan.meter(2), 25.0));
    }

    #[test]
    fn counted_since_takes_the_rest_of_the_reading_day_and_every_day_after() {
        let days = vec![day_units(day(20), 1.0, 1.0), day_units(day(21), 0.0, 2.0), day_units(day(22), 0.0, 3.0)];
        let since = counted_since(&days, None, at(21, 18, 0));
        assert!(close(since.meter(2), 0.5 + 3.0));
        let mut after = DayUnits::empty(day(21));
        after.grid.add(Some(2), 1.5);
        let split = DaySplit { before: DayUnits::empty(day(21)), after };
        assert!(close(counted_since(&days, Some(&split), at(21, 18, 0)).grid_kwh, 4.5));
    }

    #[test]
    fn overlapping_assignments_are_detected() {
        let a = MeterAssignment { from: at(25, 0, 0), to: at(26, 0, 0), meter: 1 };
        let b = MeterAssignment { from: at(25, 12, 0), to: at(27, 0, 0), meter: 2 };
        let c = MeterAssignment { from: at(26, 0, 0), to: at(27, 0, 0), meter: 2 };
        assert!(a.overlaps(&b));
        assert!(!a.overlaps(&c), "touching ends don't overlap");
    }

    #[test]
    fn the_summary_json_keeps_its_two_meter_fields_and_adds_per_meter_maps() {
        let split = GridSplit { grid_kwh: 3.0, unassigned_kwh: 0.5, ..GridSplit::default() }.with_meter(1, 1.0).with_meter(2, 1.5);
        assert_eq!(
            serde_json::to_string(&split).unwrap(),
            r#"{"grid_kwh":3.0,"meter1_kwh":1.0,"meter2_kwh":1.5,"unassigned_kwh":0.5,"per_meter":{"1":1.0,"2":1.5,"3":0.0,"4":0.0}}"#
        );
        let reading = register(at(21, 12, 0), 1.0, 2.0);
        assert_eq!(
            serde_json::to_string(&reading).unwrap(),
            r#"{"at":"2026-09-21T12:00:00","meter1":1.0,"meter2":2.0,"values":{"1":1.0,"2":2.0,"3":0.0,"4":0.0}}"#
        );
        let billed = BilledUnits::pair(at(21, 12, 0), 70.0, 57.0);
        assert_eq!(
            serde_json::to_string(&billed).unwrap(),
            r#"{"start":"2026-09-21T12:00:00","meter1":70.0,"meter2":57.0,"values":{"1":70.0,"2":57.0,"3":0.0,"4":0.0}}"#
        );
    }

    #[test]
    fn one_meter_owns_every_unit_without_a_switch_log() {
        let points = hour_of(20, 2, 400.0, 0.0, 0.0, true);
        let (units, _) = compute_day(&points, &[], Some(1), day(20), at(21, 0, 0));
        assert!(close(units.grid.meter(1), 0.4));
        assert!(close(units.grid.unassigned_kwh, 0.0));
        let mut quiet = DayUnits::empty(day(25));
        quiet.data_hours = 10.0;
        let quiet = quiet.with_standby(10.0, Some(1));
        assert!(close(quiet.grid.meter(1), 0.1));
        assert!(close(quiet.grid.unassigned_kwh, 0.0));
        let split = split_day(&points, &[], Some(1), at(20, 2, 30), at(21, 0, 0));
        assert!(close(split.before.grid.meter(1) + split.after.grid.meter(1), 0.4));
        assert!(close(unassigned_day(1.2).with_assignments((at(26, 0, 0), at(27, 0, 0)), None, &[], Some(1)).grid.meter(1), 1.2));
        let period = bill_period(&[day_units(day(1), 2.0, 0.0)], &BTreeMap::new(), at(1, 0, 0), at(11, 0, 0), Some(1));
        assert!(close(period.projected.unwrap().unassigned_kwh, 0.0));
        let running = running_bill(10.0, 0.0, 20.0);
        assert!(meter_balance(&running, &[1], Some(1), at(21, 0, 0), None).is_none());
    }

    fn three_meter_bill(m1: f64, m2: f64, m3: f64, remaining: f64) -> BillPeriod {
        let so_far = GridSplit { grid_kwh: m1 + m2 + m3, ..GridSplit::default() }.with_meter(1, m1).with_meter(2, m2).with_meter(3, m3);
        BillPeriod { projected: Some(GridSplit { grid_kwh: so_far.grid_kwh + remaining, ..so_far }), so_far, ..running_bill(0.0, 0.0, 0.0) }
    }

    #[test]
    fn three_meters_balance_by_moving_to_the_one_furthest_below_target() {
        let period = three_meter_bill(10.0, 2.0, 6.0, 20.0);
        let plan = meter_balance(&period, &[1, 2, 3], Some(1), at(21, 0, 0), None).unwrap();
        assert!(close(plan.target_kwh, 38.0 / 3.0));
        assert_eq!(plan.switch_to, Some(2));
        assert!(plan.switch_at.unwrap() > at(21, 0, 0));
        assert!(close(plan.meter(1), 38.0 / 3.0));
        assert!(close(plan.meter(3), 6.0));
        assert!(close(plan.meter(1) + plan.meter(2) + plan.meter(3), 38.0));

        let ahead = three_meter_bill(14.0, 6.0, 2.0, 10.0);
        let plan = meter_balance(&ahead, &[1, 2, 3], Some(1), at(21, 0, 0), None).unwrap();
        assert_eq!(plan.switch_to, Some(3));
        assert_eq!(plan.switch_at, Some(at(21, 0, 0)));
        assert!(close(plan.meter(1), 14.0));
        assert!(close(plan.meter(3), 12.0));

        let behind = three_meter_bill(0.0, 8.0, 8.0, 4.0);
        assert_eq!(meter_balance(&behind, &[1, 2, 3], Some(1), at(21, 0, 0), None).unwrap().switch_to, None);
    }

    #[test]
    fn three_meters_rescale_from_the_combined_count() {
        let split = |m1: f64, m2: f64, m3: f64| {
            GridSplit { grid_kwh: m1 + m2 + m3, ..GridSplit::default() }.with_meter(1, m1).with_meter(2, m2).with_meter(3, m3)
        };
        let so_far = split(4.0, 4.0, 4.0);
        let since_start = split(4.0, 4.0, 5.0);
        let since_latest = split(0.0, 0.0, 1.0);
        let mut start = register(at(21, 12, 0), 0.0, 0.0);
        let mut latest = register(at(28, 12, 0), 0.0, 0.0);
        start.registers = per_meter_from(&[(1, 100.0), (2, 200.0), (3, 300.0)]);
        latest.registers = per_meter_from(&[(1, 106.0), (2, 206.0), (3, 312.0)]);
        let meters = meters_now(&[1, 2, 3], start, latest, &so_far, &since_start, &since_latest).unwrap();
        assert!(close(meters.counted_kwh, 12.0));
        assert!(close(meters.factor, 2.0));
        assert!(close(meters.meter(1), 6.0));
        assert!(close(meters.meter(3), 12.0));
    }
}
