use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use chrono::{Datelike, Months, NaiveDate, NaiveDateTime};

use super::units::{per_meter_from, BilledUnits, DayUnits, GridSplit, MeterAssignment, MeterReading, MeterSwitch, PerMeter, MAX_METERS};
use crate::automation::history::{num, opt_f64, split_csv_line, HistoryStore};

const KIND: &str = "energy";
const DAY_HEADER: &str =
    "date,grid_units,meter1_units,meter2_units,unassigned_units,house_kwh,solar_kwh,battery_kwh,grid_off_minutes,data_hours,extra_meters";
const SWITCH_HEADER: &str = "timestamp,meter";
const SWITCHES_FILE: &str = "meter-switches.csv";
const ASSIGNMENT_HEADER: &str = "from,to,meter";
const ASSIGNMENTS_FILE: &str = "meter-assignments.csv";
const READING_HEADER: &str = "timestamp";
const READINGS_FILE: &str = "meter-readings.csv";
const BILLED_HEADER: &str = "bill_start";
const BILLED_FILE: &str = "billed-units.csv";
const BACKUP_SUFFIX: &str = "two-meter-backup.csv";
const FIRST_EXTRA_METER: u8 = 3;
const DATE_FORMAT: &str = "%Y-%m-%d";
const TIMESTAMP_FORMAT: &str = "%Y-%m-%d %H:%M:%S";

/// Daily unit totals (`energy/YYYY-MM.csv`, one row per finished day) and the
/// changeover-switch log (`energy/meter-switches.csv`). Append-only.
#[derive(Debug, Clone)]
pub struct EnergyRecords {
    store: HistoryStore,
}

impl EnergyRecords {
    pub fn new(store: HistoryStore) -> Self {
        Self { store }
    }

    pub fn append_day(&self, day: &DayUnits) -> std::io::Result<()> {
        self.store.append(KIND, DAY_HEADER, day.date, &day_to_csv(day))
    }

    /// Saved days from `from` to `to` inclusive; a date written twice keeps its
    /// last row.
    pub fn days_between(&self, from: NaiveDate, to: NaiveDate) -> Vec<DayUnits> {
        let mut days = BTreeMap::new();
        let mut month = from.with_day(1).unwrap_or(from);
        while month <= to {
            for day in self.store.read_lines(KIND, month).iter().filter_map(|line| parse_day(line)) {
                if day.date >= from && day.date <= to {
                    days.insert(day.date, day);
                }
            }
            let Some(next) = month.checked_add_months(Months::new(1)) else { break };
            month = next;
        }
        days.into_values().collect()
    }

    fn switches_path(&self) -> PathBuf {
        self.store.root().join(KIND).join(SWITCHES_FILE)
    }

    pub fn meter_switches(&self) -> Vec<MeterSwitch> {
        let mut switches: Vec<MeterSwitch> = fs::read_to_string(self.switches_path())
            .map(|text| text.lines().skip(1).filter_map(parse_switch).collect())
            .unwrap_or_default();
        switches.sort_by_key(|switch| switch.at);
        switches
    }

    fn assignments_path(&self) -> PathBuf {
        self.store.root().join(KIND).join(ASSIGNMENTS_FILE)
    }

    pub fn meter_assignments(&self) -> Vec<MeterAssignment> {
        let mut assignments: Vec<MeterAssignment> = fs::read_to_string(self.assignments_path())
            .map(|text| text.lines().skip(1).filter_map(parse_assignment).collect())
            .unwrap_or_default();
        assignments.sort_by_key(|assignment| assignment.from);
        assignments
    }

    fn write_assignments(&self, assignments: &[MeterAssignment]) -> std::io::Result<()> {
        let path = self.assignments_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut text = format!("{ASSIGNMENT_HEADER}\n");
        for assignment in assignments {
            text.push_str(&format!(
                "{},{},{}\n",
                assignment.from.format(TIMESTAMP_FORMAT),
                assignment.to.format(TIMESTAMP_FORMAT),
                assignment.meter
            ));
        }
        fs::write(path, text)
    }

    pub fn add_assignment(&self, assignment: MeterAssignment) -> Result<(), String> {
        let mut assignments = self.meter_assignments();
        if assignments.iter().any(|existing| existing.overlaps(&assignment)) {
            return Err("That overlaps a period you already assigned. Remove it first.".into());
        }
        assignments.push(assignment);
        assignments.sort_by_key(|assignment| assignment.from);
        self.write_assignments(&assignments).map_err(|error| format!("Couldn't save the assignment: {error}"))
    }

    pub fn remove_assignment(&self, from: NaiveDateTime) -> Result<(), String> {
        let mut assignments = self.meter_assignments();
        assignments.retain(|assignment| assignment.from != from);
        self.write_assignments(&assignments).map_err(|error| format!("Couldn't save the change: {error}"))
    }

    fn readings_path(&self) -> PathBuf {
        self.store.root().join(KIND).join(READINGS_FILE)
    }

    pub fn meter_readings(&self) -> Vec<MeterReading> {
        let mut readings: Vec<MeterReading> = fs::read_to_string(self.readings_path())
            .map(|text| {
                let width = header_width(&text);
                text.lines().skip(1).filter_map(|line| parse_reading(line, width)).collect()
            })
            .unwrap_or_default();
        readings.sort_by_key(|reading| reading.at);
        readings
    }

    fn write_readings(&self, readings: &[MeterReading]) -> Result<(), String> {
        let path = self.readings_path();
        let registers: Vec<PerMeter> = readings.iter().map(|reading| reading.registers).collect();
        let width = columns_needed(&path, &registers);
        let mut text = format!("{}\n", header(READING_HEADER, width));
        for reading in readings {
            text.push_str(&row(&reading.at, &reading.registers, width));
        }
        path.parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|_| back_up(&path))
            .and_then(|_| fs::write(path, text))
            .map_err(|error| format!("Couldn't save the readings: {error}"))
    }

    /// Saves a reading, replacing one already taken at the same moment.
    pub fn add_reading(&self, reading: MeterReading) -> Result<(), String> {
        let mut readings = self.meter_readings();
        readings.retain(|existing| existing.at != reading.at);
        readings.push(reading);
        readings.sort_by_key(|reading| reading.at);
        self.write_readings(&readings)
    }

    pub fn remove_reading(&self, at: NaiveDateTime) -> Result<(), String> {
        let mut readings = self.meter_readings();
        readings.retain(|reading| reading.at != at);
        self.write_readings(&readings)
    }

    fn billed_path(&self) -> PathBuf {
        self.store.root().join(KIND).join(BILLED_FILE)
    }

    pub fn billed_units(&self) -> Vec<BilledUnits> {
        let mut billed: Vec<BilledUnits> = fs::read_to_string(self.billed_path())
            .map(|text| {
                let width = header_width(&text);
                text.lines().skip(1).filter_map(|line| parse_billed(line, width)).collect()
            })
            .unwrap_or_default();
        billed.sort_by_key(|bill| bill.start);
        billed
    }

    /// Saves one bill's units, replacing whatever was saved for the same bill.
    pub fn set_billed_units(&self, bill: BilledUnits) -> Result<(), String> {
        self.set_many_billed_units(vec![bill])
    }

    /// Saves several bills' units at once, replacing whatever was saved for the same bills.
    pub fn set_many_billed_units(&self, bills: Vec<BilledUnits>) -> Result<(), String> {
        let mut billed = self.billed_units();
        for bill in bills {
            billed.retain(|existing| existing.start.date() != bill.start.date());
            billed.push(bill);
        }
        billed.sort_by_key(|bill| bill.start);
        let path = self.billed_path();
        let units: Vec<PerMeter> = billed.iter().map(|bill| bill.units).collect();
        let width = columns_needed(&path, &units);
        let mut text = format!("{}\n", header(BILLED_HEADER, width));
        for bill in &billed {
            text.push_str(&row(&bill.start, &bill.units, width));
        }
        path.parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|_| back_up(&path))
            .and_then(|_| fs::write(path, text))
            .map_err(|error| format!("Couldn't save the bill: {error}"))
    }

    pub fn append_switch(&self, switch: MeterSwitch) -> std::io::Result<()> {
        let path = self.switches_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let is_new = !path.exists();
        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        if is_new {
            writeln!(file, "{SWITCH_HEADER}")?;
        }
        writeln!(file, "{},{}", switch.at.format(TIMESTAMP_FORMAT), switch.meter)
    }
}

fn day_to_csv(day: &DayUnits) -> String {
    [
        day.date.format(DATE_FORMAT).to_string(),
        num(Some(day.grid.grid_kwh), 3),
        num(Some(day.grid.meter(1)), 3),
        num(Some(day.grid.meter(2)), 3),
        num(Some(day.grid.unassigned_kwh), 3),
        num(Some(day.house_kwh), 3),
        num(Some(day.solar_kwh), 3),
        num(Some(day.battery_kwh), 3),
        num(Some(day.grid_off_minutes), 0),
        num(Some(day.data_hours), 2),
        extra_to_csv(&day.grid),
    ]
    .join(",")
}

fn extra_to_csv(grid: &GridSplit) -> String {
    (FIRST_EXTRA_METER..=MAX_METERS as u8)
        .filter(|id| grid.meter(*id) != 0.0)
        .map(|id| format!("{id}:{}", num(Some(grid.meter(id)), 3)))
        .collect::<Vec<_>>()
        .join(";")
}

fn parse_extra(field: &str, mut grid: GridSplit) -> GridSplit {
    for part in field.split(';') {
        let Some((id, kwh)) = part.split_once(':') else { continue };
        let (Ok(id), Some(kwh)) = (id.trim().parse::<u8>(), opt_f64(kwh)) else { continue };
        if (FIRST_EXTRA_METER..=MAX_METERS as u8).contains(&id) {
            grid = grid.with_meter(id, kwh);
        }
    }
    grid
}

fn header(first: &str, width: usize) -> String {
    (1..=width).fold(first.to_string(), |text, id| format!("{text},meter{id}"))
}

fn header_width(text: &str) -> usize {
    text.lines().next().map_or(2, |line| line.split(',').count().saturating_sub(1).clamp(1, MAX_METERS))
}

fn columns_needed(path: &PathBuf, rows: &[PerMeter]) -> usize {
    let existing = fs::read_to_string(path).map_or(1, |text| header_width(&text));
    let used = rows.iter().flat_map(|row| row.iter().rposition(|value| *value != 0.0).map(|index| index + 1)).max().unwrap_or(1);
    existing.max(used).max(2)
}

fn row(at: &NaiveDateTime, values: &PerMeter, width: usize) -> String {
    let cells: Vec<String> = values.iter().take(width).map(|value| value.to_string()).collect();
    format!("{},{}\n", at.format(TIMESTAMP_FORMAT), cells.join(","))
}

fn back_up(path: &PathBuf) -> std::io::Result<()> {
    let backup = path.with_extension(BACKUP_SUFFIX);
    if path.exists() && !backup.exists() {
        fs::copy(path, backup)?;
    }
    Ok(())
}

fn parse_day(line: &str) -> Option<DayUnits> {
    let f = split_csv_line(line);
    if f.len() < 10 {
        return None;
    }
    let value = |index: usize| opt_f64(&f[index]).unwrap_or(0.0);
    Some(DayUnits {
        date: NaiveDate::parse_from_str(f[0].trim(), DATE_FORMAT).ok()?,
        grid: parse_extra(
            f.get(10).map_or("", String::as_str),
            GridSplit { grid_kwh: value(1), unassigned_kwh: value(4), ..GridSplit::default() }
                .with_meter(1, value(2))
                .with_meter(2, value(3)),
        ),
        house_kwh: value(5),
        solar_kwh: value(6),
        battery_kwh: value(7),
        grid_off_minutes: value(8),
        data_hours: value(9),
        standby_kwh: 0.0,
    })
}

fn parse_assignment(line: &str) -> Option<MeterAssignment> {
    let mut fields = line.split(',');
    let (from, to, meter) = (fields.next()?, fields.next()?, fields.next()?);
    let assignment = MeterAssignment {
        from: NaiveDateTime::parse_from_str(from.trim(), TIMESTAMP_FORMAT).ok()?,
        to: NaiveDateTime::parse_from_str(to.trim(), TIMESTAMP_FORMAT).ok()?,
        meter: meter.trim().parse().ok().filter(|meter| (1..=MAX_METERS as u8).contains(meter))?,
    };
    (assignment.from < assignment.to).then_some(assignment)
}

fn parse_reading(line: &str, width: usize) -> Option<MeterReading> {
    let mut fields = line.split(',');
    let at = NaiveDateTime::parse_from_str(fields.next()?.trim(), TIMESTAMP_FORMAT).ok()?;
    let mut pairs = Vec::new();
    for id in 1..=width as u8 {
        let value = fields.next()?.trim().parse::<f64>().ok().filter(|value| value.is_finite() && *value >= 0.0)?;
        pairs.push((id, value));
    }
    Some(MeterReading { at, registers: per_meter_from(&pairs) })
}

fn parse_billed(line: &str, width: usize) -> Option<BilledUnits> {
    let reading = parse_reading(line, width)?;
    Some(BilledUnits { start: reading.at, units: reading.registers })
}

fn parse_switch(line: &str) -> Option<MeterSwitch> {
    let (timestamp, meter) = line.split_once(',')?;
    let meter: u8 = meter.trim().parse().ok().filter(|meter| (1..=MAX_METERS as u8).contains(meter))?;
    Some(MeterSwitch {
        at: NaiveDateTime::parse_from_str(timestamp.trim(), TIMESTAMP_FORMAT).ok()?,
        meter,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(month: u32, date: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, month, date).unwrap()
    }

    fn records() -> (EnergyRecords, PathBuf) {
        let dir = std::env::temp_dir().join(format!("solar-hub-energy-{}", uuid::Uuid::new_v4()));
        (EnergyRecords::new(HistoryStore::new(dir.clone())), dir)
    }

    fn units(date: NaiveDate, grid: f64) -> DayUnits {
        let mut units = DayUnits::empty(date);
        units.grid.grid_kwh = grid;
        units.grid = units.grid.with_meter(2, grid);
        units.house_kwh = 7.61;
        units.solar_kwh = 4.87;
        units.battery_kwh = 1.99;
        units.grid_off_minutes = 17.0;
        units.data_hours = 24.0;
        units
    }

    #[test]
    fn days_round_trip_across_months_and_dedupe() {
        let (records, dir) = records();
        records.append_day(&units(day(8, 31), 4.2)).unwrap();
        records.append_day(&units(day(9, 27), 0.75)).unwrap();
        records.append_day(&units(day(9, 27), 0.8)).unwrap();
        records.append_day(&units(day(10, 1), 1.0)).unwrap();
        let text = fs::read_to_string(dir.join("energy").join("2026-09.csv")).unwrap();
        assert!(text.starts_with(DAY_HEADER));
        let days = records.days_between(day(8, 31), day(9, 30));
        assert_eq!(days.len(), 2);
        assert_eq!(days[1], units(day(9, 27), 0.8));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn switches_round_trip_sorted_and_skip_bad_rows() {
        let (records, dir) = records();
        let later = MeterSwitch { at: day(9, 28).and_hms_opt(14, 5, 0).unwrap(), meter: 2 };
        let earlier = MeterSwitch { at: day(9, 28).and_hms_opt(9, 0, 0).unwrap(), meter: 1 };
        records.append_switch(later).unwrap();
        records.append_switch(earlier).unwrap();
        let mut file = OpenOptions::new().append(true).open(records.switches_path()).unwrap();
        let third = MeterSwitch { at: day(9, 28).and_hms_opt(15, 0, 0).unwrap(), meter: 3 };
        for meter in [0, 5, 9] {
            writeln!(file, "2026-09-28 16:00:00,{meter}").unwrap();
        }
        writeln!(file, "2026-09-28 15:00:00,3").unwrap();
        assert_eq!(records.meter_switches(), vec![earlier, later, third]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn readings_round_trip_and_replace_the_same_moment() {
        let (records, dir) = records();
        let at = |date: u32, hour: u32| day(9, date).and_hms_opt(hour, 0, 0).unwrap();
        records.add_reading(MeterReading::pair(at(28, 10), 1005.42, 5024.0)).unwrap();
        records.add_reading(MeterReading::pair(at(21, 12), 1000.0, 5000.0)).unwrap();
        records.add_reading(MeterReading::pair(at(28, 10), 1005.5, 5024.0)).unwrap();
        let readings = records.meter_readings();
        assert_eq!(readings.len(), 2);
        assert_eq!(readings[1].meter(1), 1005.5);
        records.remove_reading(at(21, 12)).unwrap();
        assert_eq!(records.meter_readings().len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn billed_units_replace_the_same_bill() {
        let (records, dir) = records();
        let start = |hour: u32| day(9, 21).and_hms_opt(hour, 57, 0).unwrap();
        records.set_billed_units(BilledUnits::pair(start(11), 70.0, 57.0)).unwrap();
        records.set_billed_units(BilledUnits::pair(start(12), 78.0, 57.0)).unwrap();
        assert_eq!(records.billed_units(), vec![BilledUnits::pair(start(12), 78.0, 57.0)]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn assignments_round_trip_reject_overlaps_and_can_be_removed() {
        let (records, dir) = records();
        let first = MeterAssignment { from: day(9, 23).and_hms_opt(11, 57, 0).unwrap(), to: day(9, 28).and_hms_opt(18, 30, 0).unwrap(), meter: 2 };
        let overlapping = MeterAssignment { from: day(9, 25).and_hms_opt(0, 0, 0).unwrap(), to: day(9, 26).and_hms_opt(0, 0, 0).unwrap(), meter: 1 };
        let later = MeterAssignment { from: day(9, 29).and_hms_opt(0, 0, 0).unwrap(), to: day(9, 29).and_hms_opt(6, 0, 0).unwrap(), meter: 1 };
        records.add_assignment(later).unwrap();
        records.add_assignment(first).unwrap();
        assert!(records.add_assignment(overlapping).is_err());
        assert_eq!(records.meter_assignments(), vec![first, later]);
        records.remove_assignment(first.from).unwrap();
        assert_eq!(records.meter_assignments(), vec![later]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn extra_meters_round_trip_and_old_rows_have_none() {
        let (records, dir) = records();
        let mut with_extra = units(day(9, 27), 2.0);
        with_extra.grid = with_extra.grid.with_meter(3, 1.234).with_meter(4, 0.5);
        records.append_day(&with_extra).unwrap();
        let text = fs::read_to_string(dir.join("energy").join("2026-09.csv")).unwrap();
        assert!(text.lines().next().unwrap().ends_with(",extra_meters"));
        assert!(text.trim_end().ends_with(",3:1.234;4:0.500"));
        let plain = units(day(9, 28), 1.0);
        records.append_day(&plain).unwrap();
        let old_row = "2026-09-29,3.000,0.000,3.000,0.000,7.610,4.870,1.990,17,24.00";
        let mut file = OpenOptions::new().append(true).open(dir.join("energy").join("2026-09.csv")).unwrap();
        writeln!(file, "{old_row}").unwrap();
        let days = records.days_between(day(9, 27), day(9, 30));
        assert_eq!(days.len(), 3);
        assert_eq!(days[0].grid.meter(3), 1.234);
        assert_eq!(days[0].grid.meter(4), 0.5);
        assert_eq!(days[1], plain);
        assert_eq!(days[2].grid.meter(2), 3.0);
        assert_eq!(days[2].grid.meter(3), 0.0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_three_column_readings_and_bills_read_unchanged_and_are_backed_up_once() {
        let (records, dir) = records();
        let energy = dir.join("energy");
        fs::create_dir_all(&energy).unwrap();
        let old_readings = "timestamp,meter1,meter2\n2026-09-21 12:00:00,1000,5000\n";
        fs::write(energy.join(READINGS_FILE), old_readings).unwrap();
        fs::write(energy.join(BILLED_FILE), "bill_start,meter1,meter2\n2026-09-23 11:57:00,70,57\n").unwrap();
        assert_eq!(records.meter_readings(), vec![MeterReading::pair(day(9, 21).and_hms_opt(12, 0, 0).unwrap(), 1000.0, 5000.0)]);
        assert_eq!(records.billed_units(), vec![BilledUnits::pair(day(9, 23).and_hms_opt(11, 57, 0).unwrap(), 70.0, 57.0)]);
        records.add_reading(MeterReading::pair(day(9, 28).and_hms_opt(10, 0, 0).unwrap(), 1005.0, 5024.0)).unwrap();
        let backup = energy.join("meter-readings.two-meter-backup.csv");
        assert_eq!(fs::read_to_string(&backup).unwrap(), old_readings);
        records.add_reading(MeterReading::pair(day(9, 29).and_hms_opt(10, 0, 0).unwrap(), 1006.0, 5025.0)).unwrap();
        assert_eq!(fs::read_to_string(&backup).unwrap(), old_readings);
        assert!(fs::read_to_string(energy.join(READINGS_FILE)).unwrap().starts_with("timestamp,meter1,meter2\n"));
        records.set_billed_units(BilledUnits::pair(day(9, 23).and_hms_opt(11, 57, 0).unwrap(), 80.0, 60.0)).unwrap();
        assert!(energy.join("billed-units.two-meter-backup.csv").exists());
        assert_eq!(records.billed_units()[0].meter(1), 80.0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn readings_and_bills_use_as_many_columns_as_the_meters_need() {
        let (records, dir) = records();
        let energy = dir.join("energy");
        let at = day(9, 28).and_hms_opt(10, 0, 0).unwrap();
        let one = MeterReading { at, registers: per_meter_from(&[(1, 12.5)]) };
        records.add_reading(one).unwrap();
        assert_eq!(fs::read_to_string(energy.join(READINGS_FILE)).unwrap(), "timestamp,meter1,meter2\n2026-09-28 10:00:00,12.5,0\n");
        assert_eq!(records.meter_readings(), vec![one]);
        let four = MeterReading { at: day(9, 29).and_hms_opt(10, 0, 0).unwrap(), registers: per_meter_from(&[(1, 13.0), (2, 1.0), (3, 2.0), (4, 3.5)]) };
        records.add_reading(four).unwrap();
        let text = fs::read_to_string(energy.join(READINGS_FILE)).unwrap();
        assert!(text.starts_with("timestamp,meter1,meter2,meter3,meter4\n"));
        assert_eq!(records.meter_readings(), vec![MeterReading { at, registers: per_meter_from(&[(1, 12.5)]) }, four]);
        let bill = BilledUnits { start: at, units: per_meter_from(&[(1, 40.0), (3, 9.0)]) };
        records.set_billed_units(bill).unwrap();
        assert!(fs::read_to_string(energy.join(BILLED_FILE)).unwrap().starts_with("bill_start,meter1,meter2,meter3\n"));
        assert_eq!(records.billed_units(), vec![bill]);
        fs::remove_dir_all(dir).unwrap();
    }
}
