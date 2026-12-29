use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use serde::{Deserialize, Serialize};

use crate::automation::telemetry::estimate_discharge_a;
use crate::inverter::client::HistoryPoint;
use crate::inverter::types::MAINS_PRESENT_VOLTS;

const TIMESTAMP_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
const SAMPLE_HEADER: &str = "timestamp,soc_pct,load_w,pv_w,battery_a,battery_v,grid_on,grid_basis,mode,source";
const DECISION_HEADER: &str = "timestamp,window,mode,reserve_soc,recheck_minutes,confidence,dry_run,applied,reason,model";
/// Decision files written before the `model` column; their header is widened
/// in place the next time a row is added, and old rows read with no model.
const LEGACY_DECISION_HEADER: &str = "timestamp,window,mode,reserve_soc,recheck_minutes,confidence,dry_run,applied,reason";
const FORECAST_HEADER: &str = "date,forecast_wh,actual_wh";
pub const CLOUD_SOURCE: &str = "cloud";
const CLOUD_NEAR_MINUTES: i64 = 4;
const COVERAGE_GAP_MINUTES: i64 = 15;
const NIGHT_HOURS: [u32; 15] = [17, 18, 19, 20, 21, 22, 23, 0, 1, 2, 3, 4, 5, 6, 7];
const DAY_HOURS: [u32; 14] = [6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19];
const MIN_HOURS_FOR_A_NIGHT: usize = 3;
const BASE_PERCENTILE: f64 = 0.1;
/// No hour's house load is taken as more than this many times the typical
/// hour's: around midday a flexible load is on in almost every reading.
const BASE_SPREAD: f64 = 2.0;
const BASE_MIN_SAMPLES: usize = 6;
const FULL_SOC: f64 = 95.0;
const OUTAGE_GAP_MINUTES: i64 = 60;
/// A sample counts as "on battery" when the inverter is on SBG and the BMS
/// shows at least this much discharge.
const ON_BATTERY_A: f64 = 1.0;
const SLEEP_HOURS: std::ops::Range<u32> = 0..6;
const STANDBY_DARK_PV_W: f64 = 50.0;
const STANDBY_MAX_A: f64 = 3.0;
const STANDBY_MIN_SAMPLES: usize = 6;
pub const CLOUD_SOURCE_DRAW: &str = "cloud-draw";
pub const CLOUD_MARGIN_W: f64 = 150.0;
const ABSORPTION_MIN_V: f64 = 27.8;
const ABSORPTION_MARGIN_V: f64 = 0.15;
const MEASURED_CAP_MIN_A: f64 = 20.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub at: NaiveDateTime,
    pub soc: Option<f64>,
    pub load_w: Option<f64>,
    pub pv_w: Option<f64>,
    pub battery_a: Option<f64>,
    pub battery_v: Option<f64>,
    pub grid_on: Option<bool>,
    pub grid_basis: String,
    pub mode: Option<String>,
    pub source: String,
}

/// Stored as the model of a decision a person made with a tap or a timer.
pub const BY_YOU: &str = "you";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DecisionRow {
    pub at: NaiveDateTime,
    pub window: String,
    pub mode: String,
    pub reserve_soc: Option<f64>,
    pub recheck_minutes: Option<u32>,
    pub confidence: Option<f64>,
    pub dry_run: bool,
    pub applied: bool,
    pub reason: String,
    /// The AI model that made the decision; empty for the engine's own rules.
    pub model: Option<String>,
}

const WANTED_MODE_FILE: &str = "wanted-mode.json";

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct WantedMode {
    pub mode: u32,
    pub tries: u32,
    pub at: NaiveDateTime,
}

#[derive(Debug, Clone)]
pub struct HistoryStore {
    root: PathBuf,
    samples_lock: Arc<Mutex<()>>,
}

impl HistoryStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root, samples_lock: Arc::new(Mutex::new(())) }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn month_file(&self, kind: &str, date: NaiveDate) -> PathBuf {
        self.root.join(kind).join(format!("{:04}-{:02}.csv", date.year(), date.month()))
    }

    pub(crate) fn append(&self, kind: &str, header: &str, date: NaiveDate, line: &str) -> std::io::Result<()> {
        let path = self.month_file(kind, date);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let is_new = !path.exists();
        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        if is_new {
            writeln!(file, "{header}")?;
        }
        writeln!(file, "{line}")
    }

    pub fn save_wanted_mode(&self, wanted: Option<&WantedMode>) -> std::io::Result<()> {
        let path = self.root.join(WANTED_MODE_FILE);
        match wanted {
            Some(wanted) => {
                fs::create_dir_all(&self.root)?;
                fs::write(path, serde_json::to_string(wanted)?)
            }
            None => match fs::remove_file(path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            },
        }
    }

    pub fn wanted_mode(&self) -> Option<WantedMode> {
        serde_json::from_str(&fs::read_to_string(self.root.join(WANTED_MODE_FILE)).ok()?).ok()
    }

    pub fn append_sample(&self, sample: &Sample) -> std::io::Result<()> {
        let _guard = self.samples_lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.append("samples", SAMPLE_HEADER, sample.at.date(), &sample_to_csv(sample))
    }

    /// Adds samples from the cloud where nothing was recorded: a point within
    /// a few minutes of a sample already there is skipped, so the app's own
    /// readings always win and the two never interleave. Each month file
    /// stays sorted by time. Returns how many were added.
    pub fn merge_cloud_samples(&self, incoming: &[Sample]) -> std::io::Result<usize> {
        let _guard = self.samples_lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut months: BTreeMap<(i32, u32), Vec<&Sample>> = BTreeMap::new();
        for sample in incoming {
            months.entry((sample.at.year(), sample.at.month())).or_default().push(sample);
        }
        let near = Duration::minutes(CLOUD_NEAR_MINUTES);
        let mut added = 0;
        for group in months.values_mut() {
            group.sort_by_key(|sample| sample.at);
            let date = group[0].at.date();
            let neighbours = [previous_month(date), next_month(date)];
            let mut known: Vec<NaiveDateTime> = neighbours
                .iter()
                .flat_map(|day| self.read_lines("samples", *day))
                .filter_map(|line| parse_sample(&line).map(|sample| sample.at))
                .collect();
            let path = self.month_file("samples", date);
            let text = fs::read_to_string(&path).unwrap_or_default();
            let mut lines = text.lines();
            let header = lines.next().filter(|line| line.starts_with("timestamp")).unwrap_or(SAMPLE_HEADER).to_string();
            let mut rows: Vec<(Option<NaiveDateTime>, String)> = text
                .lines()
                .skip(1)
                .map(|line| (parse_sample(line).map(|sample| sample.at), line.to_string()))
                .collect();
            known.extend(rows.iter().filter_map(|(at, _)| *at));
            known.sort();
            let mut fresh = 0;
            for sample in group.iter() {
                let index = known.partition_point(|at| *at < sample.at);
                let close = [index.checked_sub(1), Some(index)]
                    .into_iter()
                    .flatten()
                    .filter_map(|position| known.get(position))
                    .any(|at| (*at - sample.at).abs() <= near);
                if close {
                    continue;
                }
                known.insert(index, sample.at);
                rows.push((Some(sample.at), sample_to_csv(sample)));
                fresh += 1;
            }
            if fresh == 0 {
                continue;
            }
            rows.sort_by_key(|(at, _)| *at);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = String::with_capacity(text.len() + fresh * 80);
            out.push_str(&header);
            out.push('\n');
            for (_, line) in &rows {
                out.push_str(line);
                out.push('\n');
            }
            let temp = path.with_extension("csv.tmp");
            fs::write(&temp, out)?;
            fs::rename(&temp, &path)?;
            added += fresh;
        }
        Ok(added)
    }

    /// The days among the `days` before `today` whose recorded samples leave
    /// a stretch of more than a quarter of an hour uncovered.
    pub fn days_with_gaps(&self, today: NaiveDate, days: i64) -> Vec<NaiveDate> {
        let samples = self.recent_samples(today);
        (1..=days)
            .filter_map(|back| today.checked_sub_signed(Duration::days(back)))
            .filter(|day| {
                let start = day.and_time(NaiveTime::MIN);
                let end = start + Duration::days(1);
                let times: Vec<NaiveDateTime> = samples.iter().filter(|s| s.at.date() == *day).map(|s| s.at).collect();
                has_gap(&times, start, end)
            })
            .collect()
    }

    pub fn today_has_gap(&self, now: NaiveDateTime) -> bool {
        let start = now.date().and_time(NaiveTime::MIN);
        let times: Vec<NaiveDateTime> = self.recent_samples(now.date()).iter().filter(|s| s.at.date() == now.date()).map(|s| s.at).collect();
        has_gap(&times, start, now)
    }

    pub fn append_decision(&self, row: &DecisionRow) -> std::io::Result<()> {
        let path = self.month_file("decisions", row.at.date());
        if let Ok(text) = fs::read_to_string(&path) {
            if text.lines().next() == Some(LEGACY_DECISION_HEADER) {
                let rest = &text[LEGACY_DECISION_HEADER.len()..];
                fs::write(&path, format!("{DECISION_HEADER}{rest}"))?;
            }
        }
        self.append("decisions", DECISION_HEADER, row.at.date(), &decision_to_csv(row))
    }

    /// One JSON line per reading or action in loads/<day>.jsonl, for looking back at what the app did and why.
    pub fn append_loads_log(&self, at: NaiveDateTime, line: &serde_json::Value) -> std::io::Result<()> {
        self.append_json_line("loads", at, line)
    }

    /// One JSON line per night decision in night/<day>.jsonl: the forecast numbers and the checks behind it.
    pub fn append_night_log(&self, at: NaiveDateTime, line: &serde_json::Value) -> std::io::Result<()> {
        self.append_json_line("night", at, line)
    }

    fn append_json_line(&self, folder: &str, at: NaiveDateTime, line: &serde_json::Value) -> std::io::Result<()> {
        let path = self.root.join(folder).join(format!("{}.jsonl", at.date().format("%Y-%m-%d")));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        writeln!(file, "{line}")
    }

    /// Adds the day's forecast error to forecast/<month>.csv, or replaces the
    /// day's row when it is already there. Nothing is written when the row
    /// is unchanged.
    pub fn save_forecast_day(&self, day: &ForecastDay) -> std::io::Result<()> {
        let path = self.month_file("forecast", day.date);
        let line = forecast_day_to_csv(day);
        let prefix = format!("{},", day.date.format("%Y-%m-%d"));
        let text = fs::read_to_string(&path).unwrap_or_default();
        let mut rows: Vec<String> = text.lines().skip(1).map(str::to_owned).collect();
        match rows.iter_mut().find(|row| row.starts_with(&prefix)) {
            Some(existing) if *existing == line => return Ok(()),
            Some(existing) => *existing = line,
            None => rows.push(line),
        }
        rows.sort();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, format!("{FORECAST_HEADER}\n{}\n", rows.join("\n")))
    }

    /// The saved forecast errors of the last `days` days before `today`, oldest first.
    pub fn recent_forecast_days(&self, today: NaiveDate, days: i64) -> Vec<ForecastDay> {
        let since = today - Duration::days(days);
        let mut rows: Vec<ForecastDay> = [previous_month(today), today]
            .iter()
            .flat_map(|date| self.read_lines("forecast", *date))
            .filter_map(|line| parse_forecast_day(&line))
            .filter(|day| day.date >= since && day.date < today)
            .collect();
        rows.sort_by_key(|day| day.date);
        rows
    }

    pub(crate) fn read_lines(&self, kind: &str, date: NaiveDate) -> Vec<String> {
        fs::read_to_string(self.month_file(kind, date))
            .map(|text| text.lines().skip(1).map(str::to_owned).collect())
            .unwrap_or_default()
    }

    /// Samples from the previous and the current month, oldest first.
    pub fn recent_samples(&self, today: NaiveDate) -> Vec<Sample> {
        let mut samples: Vec<Sample> = [previous_month(today), today]
            .iter()
            .flat_map(|date| self.read_lines("samples", *date))
            .filter_map(|line| parse_sample(&line))
            .collect();
        samples.sort_by_key(|sample| sample.at);
        samples
    }

    pub fn recent_decisions(&self, today: NaiveDate, limit: usize) -> Vec<DecisionRow> {
        let mut rows: Vec<DecisionRow> = [previous_month(today), today]
            .iter()
            .flat_map(|date| self.read_lines("decisions", *date))
            .filter_map(|line| parse_decision(&line))
            .collect();
        rows.sort_by_key(|row| std::cmp::Reverse(row.at));
        rows.truncate(limit);
        rows
    }

    pub fn rows_this_month(&self, kind: &str, today: NaiveDate) -> usize {
        self.read_lines(kind, today).len()
    }
}

pub(crate) fn previous_month(date: NaiveDate) -> NaiveDate {
    date.with_day(1).and_then(|first| first.pred_opt()).unwrap_or(date)
}

fn next_month(date: NaiveDate) -> NaiveDate {
    let first = date.with_day(1).unwrap_or(date);
    first.checked_add_months(chrono::Months::new(1)).unwrap_or(date)
}

fn has_gap(times: &[NaiveDateTime], start: NaiveDateTime, end: NaiveDateTime) -> bool {
    let mut previous = start;
    for at in times.iter().copied().chain(std::iter::once(end)) {
        if at - previous > Duration::minutes(COVERAGE_GAP_MINUTES) {
            return true;
        }
        previous = at;
    }
    false
}

/// Samples from the cloud's logged points. The cloud has no battery current
/// or output mode, so those stay empty; the battery % is only filled when it
/// was asked for and the point carries it.
pub fn cloud_samples(points: &[HistoryPoint], with_soc: bool) -> Vec<Sample> {
    let mut samples: Vec<Sample> = points
        .iter()
        .filter_map(|point| {
            let at = point.at.with_timezone(&Local).naive_local().with_nanosecond(0)?;
            let load_w = point.value("load_power").map(|kw| (kw * 1000.0).max(0.0));
            let pv_w = point.value("pvInputPower").map(|kw| (kw * 1000.0).max(0.0));
            if load_w.is_none() && pv_w.is_none() {
                return None;
            }
            let soc = point.value("batterySOC").filter(|soc| with_soc && (0.0..=100.0).contains(soc));
            let grid_on = point.value("acInputVoltage").map(|volts| volts >= MAINS_PRESENT_VOLTS);
            Some(Sample {
                at,
                soc,
                load_w,
                pv_w,
                battery_a: None,
                battery_v: point.value("batteryVoltage").filter(|volts| *volts > 0.0),
                grid_on,
                grid_basis: if grid_on.is_some() { "ac_input".into() } else { String::new() },
                mode: None,
                source: CLOUD_SOURCE.into(),
            })
        })
        .collect();
    samples.sort_by_key(|sample| sample.at);
    samples
}

pub(crate) fn num(value: Option<f64>, digits: usize) -> String {
    value.map(|v| format!("{v:.digits$}")).unwrap_or_default()
}

pub(crate) fn quote(text: &str) -> String {
    let flat = text.replace(['\n', '\r'], " ");
    if flat.contains([',', '"']) {
        format!("\"{}\"", flat.replace('"', "\"\""))
    } else {
        flat
    }
}

fn sample_to_csv(sample: &Sample) -> String {
    [
        sample.at.format(TIMESTAMP_FORMAT).to_string(),
        num(sample.soc, 1),
        num(sample.load_w, 0),
        num(sample.pv_w, 0),
        num(sample.battery_a, 2),
        num(sample.battery_v, 2),
        sample.grid_on.map(|on| if on { "1" } else { "0" }.to_string()).unwrap_or_default(),
        quote(&sample.grid_basis),
        quote(sample.mode.as_deref().unwrap_or("")),
        quote(&sample.source),
    ]
    .join(",")
}

fn decision_to_csv(row: &DecisionRow) -> String {
    [
        row.at.format(TIMESTAMP_FORMAT).to_string(),
        quote(&row.window),
        quote(&row.mode),
        num(row.reserve_soc, 0),
        row.recheck_minutes.map(|m| m.to_string()).unwrap_or_default(),
        num(row.confidence, 2),
        (row.dry_run as u8).to_string(),
        (row.applied as u8).to_string(),
        quote(&row.reason),
        quote(row.model.as_deref().unwrap_or("")),
    ]
    .join(",")
}

pub(crate) fn split_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if in_quotes && chars.peek() == Some(&'"') => {
                current.push('"');
                chars.next();
            }
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => fields.push(std::mem::take(&mut current)),
            _ => current.push(ch),
        }
    }
    fields.push(current);
    fields
}

pub(crate) fn opt_f64(text: &str) -> Option<f64> {
    text.trim().parse().ok().filter(|v: &f64| v.is_finite())
}

fn opt_text(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn parse_sample(line: &str) -> Option<Sample> {
    let f = split_csv_line(line);
    if f.len() < 10 {
        return None;
    }
    Some(Sample {
        at: NaiveDateTime::parse_from_str(f[0].trim(), TIMESTAMP_FORMAT).ok()?,
        soc: opt_f64(&f[1]),
        load_w: opt_f64(&f[2]),
        pv_w: opt_f64(&f[3]),
        battery_a: opt_f64(&f[4]),
        battery_v: opt_f64(&f[5]),
        grid_on: match f[6].trim() {
            "1" => Some(true),
            "0" => Some(false),
            _ => None,
        },
        grid_basis: f[7].trim().to_string(),
        mode: opt_text(&f[8]),
        source: f[9].trim().to_string(),
    })
}

fn parse_decision(line: &str) -> Option<DecisionRow> {
    let f = split_csv_line(line);
    if f.len() < 9 {
        return None;
    }
    Some(DecisionRow {
        at: NaiveDateTime::parse_from_str(f[0].trim(), TIMESTAMP_FORMAT).ok()?,
        window: f[1].trim().to_string(),
        mode: f[2].trim().to_string(),
        reserve_soc: opt_f64(&f[3]),
        recheck_minutes: f[4].trim().parse().ok(),
        confidence: opt_f64(&f[5]),
        dry_run: f[6].trim() == "1",
        applied: f[7].trim() == "1",
        reason: f[8].clone(),
        model: f.get(9).and_then(|text| opt_text(text)),
    })
}

/// Evening hours (from 17:00) belong to that date's night; early-morning hours to the
/// previous date's night; midday belongs to no night.
pub fn night_key(at: NaiveDateTime) -> Option<NaiveDate> {
    match at.hour() {
        17..=23 => Some(at.date()),
        0..=7 => at.date().pred_opt(),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HourLoad {
    pub hour: u32,
    pub load_w: f64,
    pub nights: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct NightProfile {
    pub nights_with_data: u32,
    pub hourly: Vec<HourLoad>,
}

impl NightProfile {
    pub fn load_at(&self, hour: u32) -> Option<f64> {
        self.hourly.iter().find(|h| h.hour == hour).map(|h| h.load_w)
    }

    /// First hour after `from_hour` where typical load falls below 60% of the
    /// `from_hour` load: when the house usually goes quiet.
    pub fn quiet_by(&self, from_hour: u32) -> Option<u32> {
        let start = self.load_at(from_hour)?;
        let position = NIGHT_HOURS.iter().position(|h| *h == from_hour)?;
        NIGHT_HOURS[position + 1..]
            .iter()
            .find(|hour| self.load_at(**hour).is_some_and(|load| load < start * 0.6))
            .copied()
    }
}

fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(|a, b| a.total_cmp(b));
    let mid = values.len() / 2;
    Some(if values.len().is_multiple_of(2) {
        (values[mid - 1] + values[mid]) / 2.0
    } else {
        values[mid]
    })
}

fn hourly_means(samples: &[&Sample], hours: &[u32]) -> Vec<(u32, f64)> {
    hours
        .iter()
        .filter_map(|hour| {
            let loads: Vec<f64> = samples
                .iter()
                .filter(|s| s.at.hour() == *hour)
                .filter_map(|s| s.load_w)
                .collect();
            (!loads.is_empty()).then(|| (*hour, loads.iter().sum::<f64>() / loads.len() as f64))
        })
        .collect()
}

/// Typical load per night hour: each past night's hourly mean, then the
/// median across the most recent `nights` nights that have enough data.
pub fn night_profile(samples: &[Sample], exclude_night: NaiveDate, nights: usize) -> NightProfile {
    let mut by_night: Vec<(NaiveDate, Vec<(u32, f64)>)> = Vec::new();
    let mut keys: Vec<NaiveDate> = samples
        .iter()
        .filter_map(|s| night_key(s.at))
        .filter(|key| *key < exclude_night)
        .collect();
    keys.sort();
    keys.dedup();
    for key in keys.into_iter().rev() {
        let night_samples: Vec<&Sample> = samples.iter().filter(|s| night_key(s.at) == Some(key)).collect();
        let means = hourly_means(&night_samples, &NIGHT_HOURS);
        if means.len() >= MIN_HOURS_FOR_A_NIGHT {
            by_night.push((key, means));
        }
        if by_night.len() == nights {
            break;
        }
    }
    let hourly = NIGHT_HOURS
        .iter()
        .filter_map(|hour| {
            let mut values: Vec<f64> = by_night
                .iter()
                .filter_map(|(_, means)| means.iter().find(|(h, _)| h == hour).map(|(_, v)| *v))
                .collect();
            let count = values.len() as u32;
            median(&mut values).map(|load_w| HourLoad { hour: *hour, load_w, nights: count })
        })
        .collect();
    NightProfile {
        nights_with_data: by_night.len() as u32,
        hourly,
    }
}

pub fn tonight_hourly(samples: &[Sample], night: NaiveDate) -> Vec<HourLoad> {
    let tonight: Vec<&Sample> = samples.iter().filter(|s| night_key(s.at) == Some(night)).collect();
    hourly_means(&tonight, &NIGHT_HOURS)
        .into_iter()
        .map(|(hour, load_w)| HourLoad { hour, load_w, nights: 1 })
        .collect()
}

/// Typical house load per daytime hour over the last `days` days (median of
/// each day's hourly mean), so one day with an EV charging doesn't skew it.
pub fn day_profile(samples: &[Sample], today: NaiveDate, days: i64) -> Vec<HourLoad> {
    let per_day: Vec<Vec<(u32, f64)>> = (1..=days)
        .filter_map(|back| today.checked_sub_signed(Duration::days(back)))
        .map(|date| {
            let day: Vec<&Sample> = samples.iter().filter(|s| s.at.date() == date).collect();
            hourly_means(&day, &DAY_HOURS)
        })
        .filter(|means| means.len() >= MIN_HOURS_FOR_A_NIGHT)
        .collect();
    DAY_HOURS
        .iter()
        .filter_map(|hour| {
            let mut values: Vec<f64> = per_day
                .iter()
                .filter_map(|means| means.iter().find(|(h, _)| h == hour).map(|(_, v)| *v))
                .collect();
            let count = values.len() as u32;
            median(&mut values).map(|load_w| HourLoad { hour: *hour, load_w, nights: count })
        })
        .collect()
}

/// The house's own load by hour: a low percentile of the readings, so the
/// geyser, motor, hotplate and charger, which run only part of the time,
/// don't count as the house, held near the typical hour's for the hours
/// when one of them is nearly always on.
pub fn day_base_profile(samples: &[Sample], today: NaiveDate, days: i64) -> Vec<HourLoad> {
    let mut hours = day_low_loads(samples, today, days);
    let mut lows: Vec<f64> = hours.iter().map(|h| h.load_w).collect();
    if let Some(typical) = median(&mut lows) {
        for hour in &mut hours {
            hour.load_w = hour.load_w.min(typical * BASE_SPREAD);
        }
    }
    hours
}

fn day_low_loads(samples: &[Sample], today: NaiveDate, days: i64) -> Vec<HourLoad> {
    let since = today - Duration::days(days);
    DAY_HOURS
        .iter()
        .filter_map(|hour| {
            let mut values: Vec<f64> = samples
                .iter()
                .filter(|s| s.at.date() >= since && s.at.date() < today && s.at.hour() == *hour)
                .filter_map(|s| s.load_w)
                .collect();
            if values.len() < BASE_MIN_SAMPLES {
                return None;
            }
            values.sort_by(f64::total_cmp);
            let load_w = values[((values.len() - 1) as f64 * BASE_PERCENTILE).round() as usize];
            Some(HourLoad { hour: *hour, load_w, nights: days as u32 })
        })
        .collect()
}

pub fn soc_points(samples: &[Sample], since: NaiveDateTime) -> Vec<(NaiveDateTime, f64)> {
    samples
        .iter()
        .filter(|s| s.at >= since)
        .filter_map(|s| s.soc.map(|soc| (s.at, soc)))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Outage {
    pub start: NaiveDateTime,
    pub minutes: f64,
    pub ongoing: bool,
}

/// Grid-off stretches since `since`. An outage ends at the first grid-on
/// sample; a data gap longer than an hour closes it at the last off sample.
pub fn outages(samples: &[Sample], since: NaiveDateTime) -> Vec<Outage> {
    let mut events = Vec::new();
    let mut open: Option<(NaiveDateTime, NaiveDateTime)> = None;
    for sample in samples.iter().filter(|s| s.at >= since) {
        if let Some((start, last)) = open {
            if sample.at - last > Duration::minutes(OUTAGE_GAP_MINUTES) {
                events.push(Outage { start, minutes: minutes_between(start, last), ongoing: false });
                open = None;
            }
        }
        match (sample.grid_on, open) {
            (Some(false), None) => open = Some((sample.at, sample.at)),
            (Some(false), Some((start, _))) => open = Some((start, sample.at)),
            (Some(true), Some((start, _))) => {
                events.push(Outage { start, minutes: minutes_between(start, sample.at), ongoing: false });
                open = None;
            }
            _ => {}
        }
    }
    if let Some((start, last)) = open {
        events.push(Outage { start, minutes: minutes_between(start, last), ongoing: true });
    }
    events
}

const USUAL_OUTAGE_DAYS: i64 = 7;
const USUAL_OUTAGE_MIN_DAYS: usize = 2;
const USUAL_OUTAGE_SPREAD_MINUTES: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsualOutage {
    pub from: NaiveTime,
    pub minutes: i64,
    pub days: usize,
    pub of_days: usize,
}

/// Outages that started at about the same time of day on at least two of the last seven days.
pub fn usual_outages(samples: &[Sample], today: NaiveDate) -> Vec<UsualOutage> {
    let first = today - Duration::days(USUAL_OUTAGE_DAYS);
    let of_days = (0..USUAL_OUTAGE_DAYS)
        .filter(|day| {
            let date = first + Duration::days(*day);
            let hours: BTreeSet<u32> = samples.iter().filter(|s| s.at.date() == date && s.grid_on.is_some()).map(|s| s.at.hour()).collect();
            hours.len() >= NIGHT_OUTAGE_KNOWN_HOURS
        })
        .count();
    let minute = |at: NaiveDateTime| i64::from(at.hour() * 60 + at.minute());
    let apart = |a: i64, b: i64| (a - b + 720).rem_euclid(1440) - 720;
    let mut left: Vec<Outage> = outages(samples, (first - Duration::days(1)).and_time(NaiveTime::MIN))
        .into_iter()
        .filter(|outage| !outage.ongoing && outage.minutes >= NIGHT_OUTAGE_MIN_MINUTES as f64)
        .collect();
    let mut usual = Vec::new();
    loop {
        let best = left
            .iter()
            .map(|centre| {
                let centre = minute(centre.start);
                let near: Vec<(i64, i64)> = left
                    .iter()
                    .filter(|outage| apart(minute(outage.start), centre).abs() <= USUAL_OUTAGE_SPREAD_MINUTES)
                    .filter(|outage| {
                        let day = (outage.start + Duration::minutes(720 - centre)).date();
                        day >= first && day < today
                    })
                    .map(|outage| (apart(minute(outage.start), centre), outage.minutes.round() as i64))
                    .collect();
                let days: BTreeSet<NaiveDate> = left
                    .iter()
                    .filter(|outage| apart(minute(outage.start), centre).abs() <= USUAL_OUTAGE_SPREAD_MINUTES)
                    .map(|outage| (outage.start + Duration::minutes(720 - centre)).date())
                    .filter(|day| *day >= first && *day < today)
                    .collect();
                (days.len(), centre, near)
            })
            .max_by_key(|(days, _, near)| (*days, near.len()));
        let Some((days, centre, near)) = best.filter(|(days, ..)| *days >= USUAL_OUTAGE_MIN_DAYS) else { break };
        let middle = |mut values: Vec<i64>| {
            values.sort_unstable();
            values[values.len() / 2]
        };
        let from = (centre + middle(near.iter().map(|one| one.0).collect())).rem_euclid(1440) as u32;
        usual.push(UsualOutage {
            from: NaiveTime::from_hms_opt(from / 60, from % 60, 0).unwrap_or(NaiveTime::MIN),
            minutes: middle(near.iter().map(|one| one.1).collect()),
            days,
            of_days: of_days.max(days),
        });
        left.retain(|outage| apart(minute(outage.start), centre).abs() > USUAL_OUTAGE_SPREAD_MINUTES);
    }
    usual.sort_by_key(|outage| outage.from);
    usual
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NightOutage {
    pub from: NaiveTime,
    pub until: NaiveTime,
    pub off_hours: f64,
    pub nights: usize,
    pub known: usize,
}

const NIGHT_OUTAGE_END_HOUR: u32 = 7;
const NIGHT_OUTAGE_MIN_MINUTES: i64 = 30;
const NIGHT_OUTAGE_KNOWN_HOURS: usize = 4;
const NIGHT_OUTAGE_MIN_KNOWN: usize = 4;

/// `None` unless at least half of the recorded mornings up to `last` had the
/// grid off between midnight and 7.
pub fn usual_night_outage(samples: &[Sample], last: NaiveDate, mornings: i64) -> Option<NightOutage> {
    let first = last - Duration::days(mornings - 1);
    let events = outages(samples, (first - Duration::days(1)).and_time(NaiveTime::MIN));
    let (mut known, mut starts, mut ends, mut off) = (0, Vec::new(), Vec::new(), Vec::new());
    for day in (0..mornings).map(|back| last - Duration::days(back)) {
        let midnight = day.and_time(NaiveTime::MIN);
        let morning = midnight + Duration::hours(i64::from(NIGHT_OUTAGE_END_HOUR));
        let hours: BTreeSet<u32> = samples
            .iter()
            .filter(|s| s.at >= midnight && s.at < morning && s.grid_on.is_some())
            .map(|s| s.at.hour())
            .collect();
        if hours.len() < NIGHT_OUTAGE_KNOWN_HOURS {
            continue;
        }
        known += 1;
        let spans: Vec<(NaiveDateTime, NaiveDateTime)> = events
            .iter()
            .map(|outage| {
                let end = outage.start + Duration::minutes(outage.minutes.round() as i64);
                (outage.start.max(midnight), end.min(morning))
            })
            .filter(|(start, end)| end > start)
            .collect();
        let minutes: i64 = spans.iter().map(|(start, end)| (*end - *start).num_minutes()).sum();
        if minutes < NIGHT_OUTAGE_MIN_MINUTES {
            continue;
        }
        let (Some(begins), Some(finishes)) = (spans.first(), spans.last()) else { continue };
        starts.push((begins.0 - midnight).num_minutes());
        ends.push((finishes.1 - midnight).num_minutes());
        off.push(minutes);
    }
    let nights = off.len();
    if known < NIGHT_OUTAGE_MIN_KNOWN || nights * 2 < known {
        return None;
    }
    let middle = |mut values: Vec<i64>| {
        values.sort_unstable();
        values[values.len() / 2]
    };
    let clock = |minutes: i64| NaiveTime::MIN + Duration::minutes(minutes);
    Some(NightOutage {
        from: clock(middle(starts)),
        until: clock(middle(ends)),
        off_hours: middle(off) as f64 / 60.0,
        nights,
        known,
    })
}

/// What the inverter itself draws from the battery in Solar mode with the
/// grid on and no sun: the battery keeps slowly draining after a night switch.
pub fn standby_drain_a(samples: &[Sample], since: NaiveDateTime) -> Option<f64> {
    let mut draws: Vec<f64> = samples
        .iter()
        .filter(|s| s.at >= since && s.grid_on == Some(true) && s.mode.as_deref() == Some("Solar"))
        .filter(|s| s.pv_w.is_some_and(|pv| pv < STANDBY_DARK_PV_W))
        .filter_map(|s| s.battery_a)
        .filter(|a| *a < 0.0 && *a > -STANDBY_MAX_A)
        .map(f64::abs)
        .collect();
    if draws.len() < STANDBY_MIN_SAMPLES {
        return None;
    }
    median(&mut draws)
}

/// How much more the BMS sees leaving the battery on SBG in the dark than the
/// house load implies, so a load-based estimate can stand in when it drops out.
pub fn draw_ratio(samples: &[Sample], since: NaiveDateTime) -> Option<f64> {
    let mut ratios: Vec<f64> = samples
        .iter()
        .filter(|s| s.at >= since && s.mode.as_deref() == Some("SBG"))
        .filter(|s| s.pv_w.is_some_and(|pv| pv < STANDBY_DARK_PV_W))
        .filter_map(|s| {
            let measured = -s.battery_a?;
            let estimated = estimate_discharge_a(s.load_w, s.pv_w, s.battery_v)?;
            (measured >= ON_BATTERY_A && estimated >= ON_BATTERY_A).then(|| measured / estimated)
        })
        .collect();
    if ratios.len() < STANDBY_MIN_SAMPLES {
        return None;
    }
    median(&mut ratios)
}

fn minutes_between(start: NaiveDateTime, end: NaiveDateTime) -> f64 {
    (end - start).num_seconds() as f64 / 60.0
}

/// One day's forecast panel energy against what the panels gave, over the
/// hours the battery didn't hold them back.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ForecastDay {
    pub date: NaiveDate,
    pub forecast_wh: f64,
    pub actual_wh: f64,
}

impl ForecastDay {
    pub fn ratio(&self) -> Option<f64> {
        (self.forecast_wh > 0.0).then(|| self.actual_wh / self.forecast_wh)
    }
}

fn forecast_day_to_csv(day: &ForecastDay) -> String {
    format!("{},{:.0},{:.0}", day.date.format("%Y-%m-%d"), day.forecast_wh, day.actual_wh)
}

fn parse_forecast_day(line: &str) -> Option<ForecastDay> {
    let mut fields = line.split(',');
    Some(ForecastDay {
        date: NaiveDate::parse_from_str(fields.next()?, "%Y-%m-%d").ok()?,
        forecast_wh: fields.next()?.parse().ok()?,
        actual_wh: fields.next()?.parse().ok()?,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DaySolar {
    pub date: NaiveDate,
    pub max_soc: Option<f64>,
    pub full_at: Option<NaiveTime>,
    /// The lowest SOC that morning before the sun filled the battery.
    pub morning_low_soc: Option<f64>,
    pub samples: usize,
}

pub fn daily_solar(samples: &[Sample], today: NaiveDate, days: i64) -> Vec<DaySolar> {
    (1..=days)
        .rev()
        .filter_map(|back| today.checked_sub_signed(Duration::days(back)))
        .filter_map(|date| {
            let daytime: Vec<&Sample> = samples
                .iter()
                .filter(|s| s.at.date() == date && (6..20).contains(&s.at.hour()))
                .collect();
            if daytime.is_empty() {
                return None;
            }
            let max_soc = daytime.iter().filter_map(|s| s.soc).reduce(f64::max);
            let full_at = daytime.iter().find(|s| s.soc.is_some_and(|soc| soc >= FULL_SOC)).map(|s| s.at.time());
            let morning_low_soc = samples
                .iter()
                .filter(|s| s.at.date() == date && s.at.hour() < 10 && full_at.is_none_or(|full| s.at.time() <= full))
                .filter_map(|s| s.soc)
                .reduce(f64::min);
            Some(DaySolar { date, max_soc, full_at, morning_low_soc, samples: daytime.len() })
        })
        .collect()
}

/// How one recorded night actually went on battery, so the agent can see
/// whether earlier starts and reserves worked out.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NightOutcome {
    pub night: NaiveDate,
    pub battery_from: Option<NaiveDateTime>,
    pub soc_at_battery_start: Option<f64>,
    pub battery_until: Option<NaiveDateTime>,
    pub lowest_soc: Option<f64>,
    pub morning_soc: Option<f64>,
    /// Mean battery draw while on battery in the evening (17:00–23:59).
    pub evening_draw_a: Option<f64>,
    /// Mean battery draw while on battery after midnight (00:00–05:59).
    pub sleep_draw_a: Option<f64>,
}

fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, count) = values.fold((0.0, 0usize), |(sum, count), value| (sum + value, count + 1));
    (count > 0).then(|| sum / count as f64)
}

pub fn panel_samples(samples: &[Sample], since: NaiveDateTime) -> Vec<Sample> {
    let mut rows: Vec<Sample> = samples.iter().filter(|s| s.at >= since).cloned().collect();
    let measured_cap = rows.iter().filter_map(|s| s.battery_a).fold(0.0, f64::max);
    let top_volts = rows.iter().filter_map(|s| s.battery_v).fold(0.0, f64::max);
    let absorbing = |volts: f64| top_volts >= ABSORPTION_MIN_V && volts >= top_volts - ABSORPTION_MARGIN_V;
    for row in rows.iter_mut().filter(|s| s.source == CLOUD_SOURCE && s.battery_a.is_none()) {
        let (Some(pv), Some(load)) = (row.pv_w, row.load_w) else { continue };
        let surplus = pv - load;
        if -surplus >= CLOUD_MARGIN_W {
            row.source = CLOUD_SOURCE_DRAW.into();
            continue;
        }
        let Some(volts) = row.battery_v else { continue };
        if surplus < CLOUD_MARGIN_W || volts <= 0.0 || absorbing(volts) || row.soc.is_some_and(|soc| soc >= FULL_SOC) {
            continue;
        }
        let amps = surplus / volts;
        row.battery_a = Some(if measured_cap >= MEASURED_CAP_MIN_A { amps.min(measured_cap) } else { amps });
    }
    rows
}

/// The last `nights` recorded nights before `exclude_night`, newest first.
pub fn night_outcomes(samples: &[Sample], exclude_night: NaiveDate, nights: usize) -> Vec<NightOutcome> {
    let mut by_night: std::collections::BTreeMap<NaiveDate, Vec<&Sample>> = std::collections::BTreeMap::new();
    for sample in samples {
        if let Some(night) = night_key(sample.at).filter(|night| *night < exclude_night) {
            by_night.entry(night).or_default().push(sample);
        }
    }
    by_night
        .into_iter()
        .rev()
        .take(nights)
        .map(|(night, samples)| {
            let battery: Vec<&Sample> = samples
                .iter()
                .copied()
                .filter(|s| s.mode.as_deref() == Some("SBG") && s.battery_a.is_some_and(|amps| amps < -ON_BATTERY_A))
                .collect();
            let draw = |hours: &dyn Fn(u32) -> bool| {
                mean(battery.iter().filter(|s| hours(s.at.hour())).filter_map(|s| s.battery_a.map(|amps| -amps)))
            };
            NightOutcome {
                night,
                battery_from: battery.first().map(|s| s.at),
                soc_at_battery_start: battery.first().and_then(|s| s.soc),
                battery_until: battery.last().map(|s| s.at),
                lowest_soc: samples.iter().filter_map(|s| s.soc).reduce(f64::min),
                morning_soc: samples.iter().rev().find_map(|s| s.soc),
                evening_draw_a: draw(&|hour| hour >= 17),
                sleep_draw_a: draw(&|hour| SLEEP_HOURS.contains(&hour)),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 9, day).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    fn sample(when: NaiveDateTime, load: f64, soc: f64, grid_on: Option<bool>) -> Sample {
        Sample {
            at: when,
            soc: Some(soc),
            load_w: Some(load),
            pv_w: Some(0.0),
            battery_a: Some(-5.0),
            battery_v: Some(51.2),
            grid_on,
            grid_basis: "ac_input".into(),
            mode: Some("Solar".into()),
            source: "inverter+bms".into(),
        }
    }

    fn night_of(day: u32, evening_load: f64, sleep_load: f64) -> Vec<Sample> {
        let mut samples = Vec::new();
        for hour in 18..=23 {
            let load = if hour < 23 { evening_load } else { sleep_load };
            samples.push(sample(at(day, hour, 0), load, 80.0, Some(true)));
            samples.push(sample(at(day, hour, 30), load, 80.0, Some(true)));
        }
        for hour in 0..=6 {
            samples.push(sample(at(day + 1, hour, 0), sleep_load, 60.0, Some(true)));
        }
        samples
    }

    #[test]
    fn csv_round_trips_samples_and_quoted_decisions() {
        let s = sample(at(20, 21, 5), 612.0, 71.0, Some(false));
        assert_eq!(parse_sample(&sample_to_csv(&s)), Some(s.clone()));

        let row = DecisionRow {
            at: at(20, 21, 5),
            window: "night".into(),
            mode: "sbg".into(),
            reserve_soc: Some(35.0),
            recheck_minutes: Some(60),
            confidence: Some(0.8),
            dry_run: true,
            applied: false,
            reason: "Family awake, \"quiet\" by 23:00, sunny tomorrow".into(),
            model: Some("gemini-3.5-flash-lite".into()),
        };
        assert_eq!(parse_decision(&decision_to_csv(&row)), Some(row));
    }

    #[test]
    fn old_decision_files_gain_the_model_column_and_keep_their_rows() {
        let dir = std::env::temp_dir().join(format!("solar-hub-history-{}", uuid::Uuid::new_v4()));
        let store = HistoryStore::new(dir.clone());
        let path = dir.join("decisions").join("2026-09.csv");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("{LEGACY_DECISION_HEADER}\n2026-09-20 21:05:00,night,sbg,35,60,0.80,1,1,\"Old, quoted\"\n")).unwrap();
        let row = DecisionRow {
            at: at(20, 22, 0),
            window: "night".into(),
            mode: "solar".into(),
            reserve_soc: None,
            recheck_minutes: None,
            confidence: None,
            dry_run: true,
            applied: true,
            reason: "Reserve reached".into(),
            model: Some("gemma-4-26b-a4b-it".into()),
        };
        store.append_decision(&row).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(&format!("{DECISION_HEADER}\n2026-09-20 21:05:00")));
        let rows = store.recent_decisions(at(20, 23, 0).date(), 10);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].model.as_deref(), Some("gemma-4-26b-a4b-it"));
        assert_eq!((rows[1].reason.as_str(), rows[1].model.clone()), ("Old, quoted", None));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn store_appends_with_header_and_reads_back() {
        let dir = std::env::temp_dir().join(format!("solar-hub-history-{}", uuid::Uuid::new_v4()));
        let store = HistoryStore::new(dir.clone());
        store.append_sample(&sample(at(20, 21, 0), 500.0, 70.0, Some(true))).unwrap();
        store.append_sample(&sample(at(20, 21, 5), 520.0, 69.0, Some(true))).unwrap();
        let text = fs::read_to_string(dir.join("samples").join("2026-09.csv")).unwrap();
        assert!(text.starts_with(SAMPLE_HEADER));
        assert_eq!(store.recent_samples(at(20, 22, 0).date()).len(), 2);
        assert_eq!(store.rows_this_month("samples", at(20, 22, 0).date()), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    fn cloud(when: NaiveDateTime, load: f64) -> Sample {
        Sample { soc: None, battery_a: None, mode: None, source: CLOUD_SOURCE.into(), ..sample(when, load, 0.0, Some(true)) }
    }

    fn temp_store() -> (HistoryStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!("solar-hub-history-{}", uuid::Uuid::new_v4()));
        (HistoryStore::new(dir.clone()), dir)
    }

    #[test]
    fn forecast_errors_save_one_row_a_day_and_read_back() {
        let (store, dir) = temp_store();
        let day = |d: u32, forecast: f64, actual: f64| ForecastDay { date: at(d, 0, 0).date(), forecast_wh: forecast, actual_wh: actual };
        store.save_forecast_day(&day(18, 5200.0, 4800.0)).unwrap();
        store.save_forecast_day(&day(19, 4000.0, 300.0)).unwrap();
        store.save_forecast_day(&day(19, 4100.0, 320.0)).unwrap();
        store.save_forecast_day(&day(19, 4100.0, 320.0)).unwrap();
        let text = fs::read_to_string(store.month_file("forecast", at(19, 0, 0).date())).unwrap();
        assert_eq!(text.lines().count(), 3);
        assert_eq!(text.lines().next(), Some(FORECAST_HEADER));
        let rows = store.recent_forecast_days(at(20, 0, 0).date(), 7);
        assert_eq!(rows, vec![day(18, 5200.0, 4800.0), day(19, 4100.0, 320.0)]);
        assert!((rows[1].ratio().unwrap() - 320.0 / 4100.0).abs() < 1e-9);
        assert!(store.recent_forecast_days(at(19, 0, 0).date(), 7).len() == 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cloud_points_fill_only_the_gaps_and_the_local_sample_wins() {
        let (store, dir) = temp_store();
        store.append_sample(&sample(at(20, 10, 0), 500.0, 70.0, Some(true))).unwrap();
        store.append_sample(&sample(at(20, 10, 5), 520.0, 69.0, Some(true))).unwrap();
        store.append_sample(&sample(at(20, 11, 0), 540.0, 68.0, Some(true))).unwrap();
        let incoming = [
            cloud(at(20, 9, 55), 111.0),
            cloud(at(20, 10, 1), 111.0),
            cloud(at(20, 10, 7), 111.0),
            cloud(at(20, 10, 30), 300.0),
            cloud(at(20, 10, 35), 310.0),
            cloud(at(20, 11, 1), 111.0),
        ];
        assert_eq!(store.merge_cloud_samples(&incoming).unwrap(), 3);
        let samples = store.recent_samples(at(20, 12, 0).date());
        let times: Vec<(u32, u32)> = samples.iter().map(|s| (s.at.hour(), s.at.minute())).collect();
        assert_eq!(times, vec![(9, 55), (10, 0), (10, 5), (10, 30), (10, 35), (11, 0)]);
        assert_eq!(samples[1].source, "inverter+bms");
        assert_eq!(samples[1].soc, Some(70.0));
        assert_eq!(samples[3].source, CLOUD_SOURCE);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn filling_twice_adds_nothing_the_second_time_and_the_file_stays_sorted_with_one_header() {
        let (store, dir) = temp_store();
        store.append_sample(&sample(at(20, 21, 0), 500.0, 70.0, Some(true))).unwrap();
        let incoming = [cloud(at(20, 8, 0), 200.0), cloud(at(20, 8, 5), 210.0), cloud(at(20, 22, 0), 220.0), cloud(at(19, 23, 55), 190.0)];
        assert_eq!(store.merge_cloud_samples(&incoming).unwrap(), 4);
        assert_eq!(store.merge_cloud_samples(&incoming).unwrap(), 0);
        let text = fs::read_to_string(dir.join("samples").join("2026-09.csv")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], SAMPLE_HEADER);
        assert_eq!(lines.iter().filter(|line| line.starts_with("timestamp")).count(), 1);
        let stamps: Vec<&str> = lines[1..].iter().map(|line| &line[..19]).collect();
        let mut sorted = stamps.clone();
        sorted.sort();
        assert_eq!(stamps, sorted);
        assert_eq!(stamps.len(), 5);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cloud_points_are_thinned_to_one_every_few_minutes_and_a_local_one_next_door_blocks_them() {
        let (store, dir) = temp_store();
        store.append_sample(&sample(at(30, 23, 58), 500.0, 70.0, Some(true))).unwrap();
        let next_month = NaiveDate::from_ymd_opt(2026, 10, 1).unwrap().and_hms_opt(0, 1, 0).unwrap();
        let incoming = [cloud(at(20, 9, 0), 1.0), cloud(at(20, 9, 2), 2.0), cloud(at(20, 9, 5), 3.0), cloud(next_month, 4.0)];
        assert_eq!(store.merge_cloud_samples(&incoming).unwrap(), 2);
        let samples = store.recent_samples(next_month.date());
        assert_eq!(samples.iter().filter(|s| s.source == CLOUD_SOURCE).count(), 2);
        assert!(samples.iter().all(|s| s.at != next_month));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cloud_points_become_samples_with_no_battery_figures_unless_the_soc_was_asked_for() {
        let point = |minute: i64, values: &[(&str, f64)]| HistoryPoint {
            at: chrono::Utc::now() - Duration::minutes(minute),
            values: values.iter().map(|(key, value)| (key.to_string(), Some(*value))).collect(),
        };
        let points = [
            point(10, &[("load_power", 0.45), ("pvInputPower", 1.5), ("batteryVoltage", 25.7), ("acInputVoltage", 231.0), ("batterySOC", 64.0)]),
            point(5, &[("load_power", 0.5), ("acInputVoltage", 0.0), ("batterySOC", 140.0)]),
            point(2, &[("batteryVoltage", 25.7)]),
        ];
        let without = cloud_samples(&points, false);
        assert_eq!(without.len(), 2);
        assert_eq!((without[0].load_w, without[0].pv_w, without[0].grid_on), (Some(450.0), Some(1500.0), Some(true)));
        assert!(without.iter().all(|s| s.soc.is_none() && s.battery_a.is_none() && s.mode.is_none() && s.source == CLOUD_SOURCE));
        assert_eq!(without[1].grid_on, Some(false));
        let with = cloud_samples(&points, true);
        assert_eq!((with[0].soc, with[1].soc), (Some(64.0), None), "a reading outside 0-100 is no reading");
    }

    #[test]
    fn a_cloud_sample_without_a_soc_is_a_gap_in_the_soc_curve_never_zero() {
        let mut with_soc = sample(at(20, 21, 0), 500.0, 70.0, Some(true));
        let later = sample(at(20, 22, 0), 500.0, 66.0, Some(true));
        with_soc.soc = Some(70.0);
        let samples = [with_soc, cloud(at(20, 21, 30), 400.0), later];
        let points = soc_points(&samples, at(20, 20, 0));
        assert_eq!(points.iter().map(|(_, soc)| *soc).collect::<Vec<_>>(), vec![70.0, 66.0]);
        assert_eq!(daily_solar(&samples, at(21, 0, 0).date(), 3).len(), 0);
    }

    #[test]
    fn days_with_a_stretch_of_missing_samples_are_the_ones_to_fill() {
        let (store, dir) = temp_store();
        let day = |d: u32| -> Vec<Sample> {
            (0..288).map(|n| sample(at(d, 0, 0) + Duration::minutes(n * 5), 300.0, 50.0, Some(true))).collect()
        };
        for s in day(18) {
            store.append_sample(&s).unwrap();
        }
        for s in day(19).into_iter().filter(|s| !(s.at.hour() == 14 || s.at.hour() == 15)) {
            store.append_sample(&s).unwrap();
        }
        let today = at(20, 0, 0).date();
        let gaps = store.days_with_gaps(today, 3);
        assert_eq!(gaps, vec![at(19, 0, 0).date(), at(17, 0, 0).date()]);
        assert!(store.today_has_gap(at(20, 9, 0)));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn night_key_groups_evening_with_the_following_morning() {
        assert_eq!(night_key(at(20, 22, 0)), Some(at(20, 0, 0).date()));
        assert_eq!(night_key(at(21, 3, 0)), Some(at(20, 0, 0).date()));
        assert_eq!(night_key(at(21, 12, 0)), None);
    }

    #[test]
    fn profile_takes_the_median_across_nights_and_finds_quiet_hour() {
        let mut samples = night_of(10, 900.0, 250.0);
        samples.extend(night_of(11, 700.0, 300.0));
        samples.extend(night_of(12, 800.0, 200.0));
        let profile = night_profile(&samples, at(13, 0, 0).date(), 7);
        assert_eq!(profile.nights_with_data, 3);
        assert_eq!(profile.load_at(21), Some(800.0));
        assert_eq!(profile.load_at(2), Some(250.0));
        assert_eq!(profile.quiet_by(21), Some(23));
    }

    #[test]
    fn profile_excludes_tonight_and_sparse_nights() {
        let mut samples = night_of(10, 900.0, 250.0);
        samples.push(sample(at(11, 19, 0), 5000.0, 80.0, Some(true)));
        samples.extend(night_of(12, 600.0, 200.0));
        let profile = night_profile(&samples, at(12, 0, 0).date(), 7);
        assert_eq!(profile.nights_with_data, 1, "night 11 is too sparse, night 12 is tonight");
        assert_eq!(profile.load_at(21), Some(900.0));
    }

    fn week_with_outages(cuts: &[(u32, u32, u32, u32)]) -> Vec<Sample> {
        let mut samples = Vec::new();
        let mut at = at(19, 0, 0);
        let end = at + Duration::days(8);
        while at < end {
            let off = cuts.iter().any(|&(day, hour, minute, minutes)| {
                let start = self::at(day, hour, minute);
                at >= start && at < start + Duration::minutes(i64::from(minutes))
            });
            samples.push(sample(at, 300.0, 60.0, Some(!off)));
            at += Duration::minutes(5);
        }
        samples
    }

    #[test]
    fn an_outage_is_usual_from_two_days_and_a_one_off_is_not() {
        let samples = week_with_outages(&[(20, 4, 0, 60), (22, 4, 10, 60), (24, 3, 55, 60), (23, 15, 0, 120)]);
        let usual = usual_outages(&samples, at(27, 0, 0).date());
        assert_eq!(usual.len(), 1);
        assert_eq!((usual[0].from.format("%H:%M").to_string(), usual[0].minutes, usual[0].days, usual[0].of_days), ("04:00".to_string(), 60, 3, 7));
    }

    #[test]
    fn an_outage_that_starts_either_side_of_midnight_is_one_usual_outage() {
        let samples = week_with_outages(&[(20, 23, 50, 60), (22, 0, 10, 60), (23, 23, 55, 60)]);
        let usual = usual_outages(&samples, at(27, 0, 0).date());
        assert_eq!(usual.len(), 1);
        assert_eq!((usual[0].days, usual[0].from.format("%H:%M").to_string()), (3, "23:55".to_string()));
    }

    #[test]
    fn no_history_has_no_usual_outage() {
        assert!(usual_outages(&[], at(27, 0, 0).date()).is_empty());
        assert!(usual_outages(&week_with_outages(&[]), at(27, 0, 0).date()).is_empty());
    }

    #[test]
    fn outages_close_on_grid_back_or_long_gaps() {
        let samples = vec![
            sample(at(20, 22, 0), 400.0, 70.0, Some(true)),
            sample(at(20, 22, 15), 400.0, 69.0, Some(false)),
            sample(at(20, 22, 30), 400.0, 68.0, Some(false)),
            sample(at(20, 23, 15), 400.0, 67.0, Some(true)),
            sample(at(21, 1, 0), 400.0, 60.0, Some(false)),
            sample(at(21, 4, 0), 400.0, 55.0, Some(true)),
            sample(at(21, 5, 0), 400.0, 55.0, Some(false)),
        ];
        let events = outages(&samples, at(20, 0, 0));
        assert_eq!(events.len(), 3);
        assert_eq!((events[0].start, events[0].minutes), (at(20, 22, 15), 60.0));
        assert_eq!(events[1].minutes, 0.0, "gap over an hour closes at the last off sample");
        assert!(events[2].ongoing);
    }

    #[test]
    fn standby_drain_only_counts_solar_mode_with_the_grid_on_in_the_dark() {
        let standby = |minute: u32, amps: f64| Sample { battery_a: Some(amps), ..sample(at(20, 2, minute), 200.0, 19.0, Some(true)) };
        let mut samples: Vec<Sample> = [-0.95, -0.9, -0.92, -0.84, -0.98, -0.91].iter().enumerate().map(|(i, a)| standby(i as u32, *a)).collect();
        samples.push(sample(at(20, 1, 0), 200.0, 24.0, Some(false)));
        samples.push(Sample { mode: Some("SBG".into()), ..standby(30, -10.0) });
        samples.push(Sample { pv_w: Some(800.0), ..standby(40, -0.5) });

        assert!((standby_drain_a(&samples, at(20, 0, 0)).unwrap() - 0.915).abs() < 1e-9);
        assert_eq!(standby_drain_a(&samples[..5], at(20, 0, 0)), None, "too few samples to trust");
    }

    #[test]
    fn draw_ratio_compares_bms_current_with_the_load_on_sbg_in_the_dark() {
        let sbg = |minute: u32, amps: f64| Sample {
            mode: Some("SBG".into()),
            battery_a: Some(amps),
            ..sample(at(20, 2, minute), 230.4, 40.0, Some(true))
        };
        let mut samples: Vec<Sample> = [-5.5, -5.4, -5.6, -5.5, -5.5, -5.7].iter().enumerate().map(|(i, a)| sbg(i as u32, *a)).collect();
        samples.push(sample(at(20, 2, 30), 230.4, 40.0, Some(true)));
        samples.push(Sample { pv_w: Some(800.0), ..sbg(40, -0.5) });

        assert!((draw_ratio(&samples, at(20, 0, 0)).unwrap() - 1.1).abs() < 1e-9);
        assert_eq!(draw_ratio(&samples[..5], at(20, 0, 0)), None, "too few samples to trust");
    }

    #[test]
    fn day_profile_ignores_a_single_heavy_day() {
        let mut samples = Vec::new();
        for day in 20..=24 {
            for hour in 9..=14 {
                let load = if day == 22 { 3500.0 } else { 400.0 };
                samples.push(sample(at(day, hour, 0), load, 70.0, Some(true)));
            }
        }
        let profile = day_profile(&samples, at(25, 0, 0).date(), 7);
        let noon = profile.iter().find(|h| h.hour == 12).unwrap();
        assert_eq!(noon.load_w, 400.0);
        assert_eq!(noon.nights, 5);
    }

    #[test]
    fn daily_solar_finds_when_battery_filled() {
        let samples = vec![
            sample(at(19, 9, 0), 300.0, 60.0, Some(true)),
            sample(at(19, 13, 30), 300.0, 96.0, Some(true)),
            sample(at(19, 15, 0), 300.0, 100.0, Some(true)),
            sample(at(20, 12, 0), 300.0, 70.0, Some(true)),
        ];
        let days = daily_solar(&samples, at(21, 0, 0).date(), 3);
        assert_eq!(days.len(), 2);
        assert_eq!(days[0].full_at, NaiveTime::from_hms_opt(13, 30, 0));
        assert_eq!(days[0].max_soc, Some(100.0));
        assert_eq!(days[1].full_at, None);
    }

    fn battery_sample(when: NaiveDateTime, soc: f64, amps: f64, mode: &str) -> Sample {
        Sample {
            at: when,
            soc: Some(soc),
            load_w: Some(amps.abs() * 25.0),
            pv_w: Some(0.0),
            battery_a: Some(amps),
            battery_v: Some(26.0),
            grid_on: Some(true),
            grid_basis: "ac_input".into(),
            mode: Some(mode.into()),
            source: "inverter+bms".into(),
        }
    }

    #[test]
    fn night_outcomes_describe_when_the_battery_ran_and_how_hard() {
        let samples = vec![
            battery_sample(at(26, 18, 0), 95.0, 0.5, "Solar"),
            battery_sample(at(26, 19, 30), 94.0, -14.0, "SBG"),
            battery_sample(at(26, 22, 0), 80.0, -16.0, "SBG"),
            battery_sample(at(27, 2, 0), 55.0, -4.0, "SBG"),
            battery_sample(at(27, 4, 0), 48.0, -4.2, "SBG"),
            battery_sample(at(27, 5, 30), 46.0, -0.8, "Solar"),
            battery_sample(at(27, 19, 0), 90.0, -12.0, "SBG"),
        ];
        let outcomes = night_outcomes(&samples, at(27, 0, 0).date(), 7);
        assert_eq!(outcomes.len(), 1, "tonight is left out");
        let night = &outcomes[0];
        assert_eq!(night.night, at(26, 0, 0).date());
        assert_eq!(night.battery_from, Some(at(26, 19, 30)));
        assert_eq!(night.soc_at_battery_start, Some(94.0));
        assert_eq!(night.battery_until, Some(at(27, 4, 0)));
        assert_eq!(night.lowest_soc, Some(46.0));
        assert_eq!(night.morning_soc, Some(46.0));
        assert!((night.evening_draw_a.unwrap() - 15.0).abs() < 1e-9);
        assert!((night.sleep_draw_a.unwrap() - 4.1).abs() < 1e-9);
    }
    #[test]
    fn the_house_base_ignores_hours_when_a_load_is_nearly_always_on() {
        let day = NaiveDate::from_ymd_opt(2026, 11, 10).unwrap();
        let mut samples = Vec::new();
        for offset in 0..7 {
            for hour in [9, 10, 11, 12, 13, 14] {
                for minute in [0, 10, 20, 30, 40, 50] {
                    let load = if hour == 12 { 1500.0 } else { 150.0 + f64::from(minute) };
                    samples.push(Sample {
                        at: (day + Duration::days(offset)).and_hms_opt(hour, minute, 0).unwrap(),
                        soc: Some(90.0),
                        load_w: Some(load),
                        pv_w: Some(2000.0),
                        battery_a: Some(0.0),
                        battery_v: Some(27.0),
                        grid_on: Some(false),
                        grid_basis: String::new(),
                        mode: Some("SBG".into()),
                        source: String::new(),
                    });
                }
            }
        }
        let base = day_base_profile(&samples, day + Duration::days(7), 7);
        let at = |hour: u32| base.iter().find(|h| h.hour == hour).unwrap().load_w;
        assert!(at(10) < 200.0, "{}", at(10));
        assert!(at(12) <= 2.0 * at(10) + 1.0, "noon held near the rest: {}", at(12));
    }

    fn charging_day(source: &str, pv: f64, load: f64, volts: f64) -> Sample {
        Sample {
            pv_w: Some(pv),
            load_w: Some(load),
            battery_v: Some(volts),
            soc: None,
            battery_a: None,
            source: source.into(),
            ..sample(at(21, 11, 0), load, 0.0, Some(true))
        }
    }

    #[test]
    fn cloud_readings_count_as_free_only_when_the_panels_clearly_beat_the_house() {
        let rows = vec![
            charging_day(CLOUD_SOURCE, 1500.0, 300.0, 27.0),
            charging_day(CLOUD_SOURCE, 400.0, 300.0, 27.0),
            charging_day(CLOUD_SOURCE, 1500.0, 1480.0, 27.0),
            charging_day(CLOUD_SOURCE, 1500.0, 300.0, 28.5),
            charging_day(CLOUD_SOURCE, 1500.0, 300.0, 27.0),
        ];
        let amps: Vec<Option<f64>> = panel_samples(&rows, at(1, 0, 0)).iter().map(|s| s.battery_a).collect();
        assert!((amps[0].unwrap() - 1200.0 / 27.0).abs() < 1e-9);
        assert_eq!(amps[1], None, "a surplus under the margin says nothing");
        assert_eq!(amps[2], None, "panels level with the house were held back");
        assert_eq!(amps[3], None, "a battery in absorption tapers its charge");
        assert!(amps[4].is_some());
    }

    #[test]
    fn cloud_readings_with_the_house_drawing_more_than_the_panels_give_are_full_output() {
        let rows = vec![
            charging_day(CLOUD_SOURCE, 1500.0, 1700.0, 27.0),
            charging_day(CLOUD_SOURCE, 1500.0, 1700.0, 28.5),
            charging_day(CLOUD_SOURCE, 1500.0, 1600.0, 27.0),
            charging_day(CLOUD_SOURCE, 1500.0, 1400.0, 27.0),
        ];
        let out = panel_samples(&rows, at(1, 0, 0));
        assert!(out[..2].iter().all(|s| s.source == CLOUD_SOURCE_DRAW && s.battery_a.is_none()));
        assert!(out[2..].iter().all(|s| s.source == CLOUD_SOURCE && s.battery_a.is_none()));
    }

    #[test]
    fn local_readings_are_never_touched_and_cap_the_cloud_estimates() {
        let mut local = charging_day("inverter+bms", 1500.0, 300.0, 27.0);
        local.battery_a = Some(30.0);
        let mut no_battery = charging_day("no_battery", 1500.0, 300.0, 27.0);
        no_battery.battery_a = None;
        let cloud = charging_day(CLOUD_SOURCE, 2500.0, 300.0, 27.0);
        let out = panel_samples(&[local.clone(), no_battery.clone(), cloud], at(1, 0, 0));
        assert_eq!(out[0], local);
        assert_eq!(out[1], no_battery);
        assert_eq!(out[2].battery_a, Some(30.0), "never above the charge limit measured locally");
    }

    #[test]
    fn old_readings_are_left_out_of_the_panel_samples() {
        let old = charging_day(CLOUD_SOURCE, 1500.0, 300.0, 27.0);
        assert!(panel_samples(&[old], at(22, 0, 0)).is_empty());
    }
}
