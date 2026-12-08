use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use chrono::{Duration as Span, NaiveDate, NaiveDateTime, NaiveTime};
use chrono_tz::Tz;
use tauri::{AppHandle, Manager};
use tokio::sync::{Mutex, Notify};

use super::units::{compute_day, DayUnits, UnitPoint};
use super::{bill_readings, local_now, Backfill, EnergyConfig, EnergyState};
use crate::automation::history::HistoryStore;
use crate::events;
use crate::inverter::sources::load_saved_login;
use crate::inverter::watchpower::{DayHistory, WatchPowerClient};
use crate::inverter::watchpower_history::{SolarPoint, WatchPowerHistory};
use crate::inverter::InverterError;
use crate::storage::{load_hidden_watchpower, load_watchpower_energy_configs, save_watchpower_energy_config};

const REFRESH_EVERY: Duration = Duration::from_secs(10 * 60);
const UNCONFIGURED_RETRY: Duration = Duration::from_secs(30);
const BACKFILL_PAUSE: Duration = Duration::from_secs(1);
const BACKFILL_EMIT_EVERY: usize = 5;
const DAY_SETTLE_MINUTES: u32 = 15;
const EMPTY_DAY_SAVE_AFTER_DAYS: i64 = 2;
const MAX_SN_CHARS: usize = 64;

pub fn clean_sn(sn: &str) -> Option<String> {
    let sn = sn.trim();
    (!sn.is_empty() && sn.chars().count() <= MAX_SN_CHARS).then(|| sn.to_string())
}

fn safe_name(sn: &str) -> String {
    sn.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

pub fn event_name(sn: &str) -> String {
    format!("{}/watchpower/{}", events::ENERGY_UPDATED, safe_name(sn))
}

pub fn unit_points_from_samples(samples: &[SolarPoint]) -> Vec<UnitPoint> {
    let mut points: Vec<UnitPoint> = samples
        .iter()
        .filter_map(|sample| {
            Some(UnitPoint {
                at: sample.at,
                house_w: sample.load_w.filter(|watts| watts.is_finite())?.max(0.0),
                pv_w: sample.pv_w.filter(|watts| watts.is_finite()).unwrap_or(0.0).max(0.0),
                discharge_w: sample.discharge_w.filter(|watts| watts.is_finite()).unwrap_or(0.0).max(0.0),
                grid_on: sample.grid_on?,
            })
        })
        .collect();
    points.sort_by_key(|point| point.at);
    points
}

pub fn choose_points(cloud: Option<&DayHistory>, recorded: &[SolarPoint]) -> Vec<UnitPoint> {
    if let Some(DayHistory::Samples(samples)) = cloud {
        let points = unit_points_from_samples(samples);
        if !points.is_empty() {
            return points;
        }
    }
    unit_points_from_samples(recorded)
}

pub fn day_units(points: &[UnitPoint], day: NaiveDate, default_meter: Option<u8>) -> DayUnits {
    let day_end = day.succ_opt().unwrap_or(day).and_time(NaiveTime::MIN);
    compute_day(points, &[], default_meter, day, day_end).0
}

fn day_bounds(day: NaiveDate) -> (NaiveDateTime, NaiveDateTime) {
    let from = day.and_time(NaiveTime::MIN);
    (from, from + Span::days(1))
}

#[derive(Clone)]
pub struct WatchPowerEnergy {
    states: Arc<Mutex<HashMap<String, EnergyState>>>,
    cloud_tried: Arc<Mutex<HashSet<(String, NaiveDate)>>>,
    root: PathBuf,
    wake: Arc<Notify>,
}

impl WatchPowerEnergy {
    pub fn new(app: &AppHandle, root: PathBuf) -> Self {
        let wake = Arc::new(Notify::new());
        let states = load_watchpower_energy_configs(app)
            .into_iter()
            .map(|(sn, config)| {
                let state = Self::build(&root, &wake, &sn, config);
                (sn, state)
            })
            .collect();
        Self { states: Arc::new(Mutex::new(states)), cloud_tried: Arc::new(Mutex::new(HashSet::new())), root, wake }
    }

    fn build(root: &std::path::Path, wake: &Arc<Notify>, sn: &str, config: EnergyConfig) -> EnergyState {
        let store = HistoryStore::new(root.join(format!("watchpower-{}", safe_name(sn))));
        let mut state = EnergyState::new(config, store);
        state.wake = wake.clone();
        state
    }

    pub async fn state_for(&self, app: &AppHandle, sn: &str) -> Result<EnergyState, String> {
        let sn = clean_sn(sn).ok_or_else(|| "Pick an inverter first.".to_string())?;
        let mut states = self.states.lock().await;
        if let Some(state) = states.get(&sn) {
            return Ok(state.clone());
        }
        let config = EnergyConfig::default();
        save_watchpower_energy_config(app, &sn, &config)?;
        let state = Self::build(&self.root, &self.wake, &sn, config);
        states.insert(sn, state.clone());
        self.wake.notify_one();
        Ok(state)
    }

    pub async fn forget_all(&self) {
        self.states.lock().await.clear();
        self.cloud_tried.lock().await.clear();
    }

    /// The inverter's units, if it has any set up; unlike `state_for` this
    /// never adds one.
    pub async fn existing(&self, sn: &str) -> Option<EnergyState> {
        self.states.lock().await.get(sn.trim()).cloned()
    }

    async fn serials(&self) -> Vec<(String, EnergyState)> {
        self.states.lock().await.iter().map(|(sn, state)| (sn.clone(), state.clone())).collect()
    }

    async fn cloud_needed(&self, sn: &str, day: NaiveDate) -> bool {
        !self.cloud_tried.lock().await.contains(&(sn.to_string(), day))
    }

    async fn mark_tried(&self, sn: &str, day: NaiveDate) {
        self.cloud_tried.lock().await.insert((sn.to_string(), day));
    }
}

pub fn spawn(energy: WatchPowerEnergy, app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let configured = refresh_all(&energy, &app).await;
            let wait = if configured { REFRESH_EVERY } else { UNCONFIGURED_RETRY };
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = energy.wake.notified() => {}
            }
        }
    });
}

async fn refresh_all(energy: &WatchPowerEnergy, app: &AppHandle) -> bool {
    let (Some(client), Some(history)) = (app.try_state::<WatchPowerClient>(), app.try_state::<WatchPowerHistory>()) else {
        return false;
    };
    let configured = match load_saved_login(app, &client).await {
        Ok(configured) => configured,
        Err(error) => {
            tracing::warn!("watchpower energy skipped: {error}");
            false
        }
    };
    let hidden = load_hidden_watchpower(app);
    for (sn, state) in energy.serials().await {
        if hidden.contains(&sn) {
            continue;
        }
        refresh(energy, &sn, &state, &client, &history, configured, app).await;
    }
    configured
}

async fn publish(state: &EnergyState, sn: &str, app: &AppHandle) {
    let summary = state.rebuild().await;
    super::runner::send_meter_alert(state, &summary, app).await;
    events::emit(app, &event_name(sn), summary);
}

fn friendly(error: &InverterError) -> String {
    match error {
        InverterError::Config(message) => message.clone(),
        InverterError::Auth(_) => "WatchPower rejected the login; check Settings.".into(),
        _ => "Couldn't reach WatchPower; showing the last numbers.".into(),
    }
}

struct DayPoints {
    points: Vec<UnitPoint>,
    cloud_error: Option<InverterError>,
    asked_cloud: bool,
}

async fn day_points(
    energy: &WatchPowerEnergy,
    sn: &str,
    day: NaiveDate,
    client: &WatchPowerClient,
    history: &WatchPowerHistory,
    app: &AppHandle,
    force_cloud: bool,
) -> DayPoints {
    let mut cloud = None;
    let mut cloud_error = None;
    let asked_cloud = force_cloud || energy.cloud_needed(sn, day).await;
    if asked_cloud {
        match client.day_history(sn, day).await {
            Ok(result) => {
                energy.mark_tried(sn, day).await;
                if let DayHistory::Samples(samples) = &result {
                    history.merge(app, sn, samples);
                }
                cloud = Some(result);
            }
            Err(error) => {
                tracing::warn!("watchpower energy: history for {day} failed: {error}");
                cloud_error = Some(error);
            }
        }
    }
    let (from, until) = day_bounds(day);
    let recorded = history.between(app, sn, from, until);
    DayPoints { points: choose_points(cloud.as_ref(), &recorded), cloud_error, asked_cloud }
}

fn machine_tz() -> Tz {
    iana_time_zone::get_timezone().ok().and_then(|name| name.parse().ok()).unwrap_or(chrono_tz::Asia::Karachi)
}

async fn refresh(
    energy: &WatchPowerEnergy,
    sn: &str,
    state: &EnergyState,
    client: &WatchPowerClient,
    history: &WatchPowerHistory,
    configured: bool,
    app: &AppHandle,
) {
    let tz = machine_tz();
    state.set_tz(tz, configured).await;
    if !configured {
        publish(state, sn, app).await;
        return;
    }
    let now = local_now(tz);
    let today = now.date();

    let fetched = day_points(energy, sn, today, client, history, app, true).await;
    match (&fetched.cloud_error, fetched.points.is_empty()) {
        (Some(error), true) => state.set_error(Some(friendly(error))).await,
        _ => state.set_error(None).await,
    }
    state.set_today(today, fetched.points, local_now(tz)).await;
    publish(state, sn, app).await;

    let reading = state.config().await.reading();
    let previous_start = reading.previous_period_start(now);
    let from = previous_start.date();
    let (opening, latest) = bill_readings(&state.records.meter_readings(), reading.period_start(now), previous_start, now);
    let reading_moments = [opening, latest].into_iter().flatten().map(|reading| reading.at);
    let mut loaded = false;
    for start in [previous_start, reading.period_start(now)].into_iter().chain(reading_moments) {
        let day = start.date();
        if day == today || state.has_reading_day(day).await {
            continue;
        }
        let result = day_points(energy, sn, day, client, history, app, false).await;
        state.set_reading_day_points(day, result.points).await;
        loaded = true;
    }
    if loaded {
        publish(state, sn, app).await;
    }
    let settle = NaiveTime::from_hms_opt(0, DAY_SETTLE_MINUTES, 0).unwrap_or(NaiveTime::MIN);
    let finished_back = if now.time() >= settle { 1 } else { 2 };
    let last_finished = today - Span::days(finished_back);
    let saved: HashSet<NaiveDate> = state.records.days_between(from, last_finished).iter().map(|day| day.date).collect();
    let missing: Vec<NaiveDate> = from
        .iter_days()
        .take_while(|day| *day <= last_finished)
        .filter(|day| !saved.contains(day))
        .collect();
    if missing.is_empty() {
        return;
    }

    let total = missing.len() as u32;
    for (index, day) in missing.iter().rev().enumerate() {
        state.set_backfill(Some(Backfill { done: index as u32, total })).await;
        if index % BACKFILL_EMIT_EVERY == 0 {
            publish(state, sn, app).await;
        }
        let result = day_points(energy, sn, *day, client, history, app, false).await;
        if let Some(error) = &result.cloud_error {
            state.set_error(Some(friendly(error))).await;
            break;
        }
        let units = day_units(&result.points, *day, state.config().await.default_meter());
        let old_enough = (today - *day).num_days() > EMPTY_DAY_SAVE_AFTER_DAYS;
        if units.has_data() || old_enough {
            if let Err(error) = state.records.append_day(&units) {
                tracing::warn!("watchpower energy: couldn't save {day}: {error}");
            }
        }
        if result.asked_cloud {
            tokio::time::sleep(BACKFILL_PAUSE).await;
        }
    }
    state.set_backfill(None).await;
    publish(state, sn, app).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 3).unwrap()
    }

    fn sample(minutes: u32, pv_w: Option<f64>, load_w: Option<f64>, grid_on: Option<bool>, discharge_w: Option<f64>) -> SolarPoint {
        SolarPoint { at: day().and_time(NaiveTime::MIN) + Span::minutes(minutes as i64), pv_w, load_w, grid_on, discharge_w }
    }

    #[test]
    fn samples_without_a_load_or_grid_state_are_skipped() {
        let samples = [
            sample(0, Some(100.0), Some(500.0), Some(true), Some(0.0)),
            sample(5, Some(100.0), None, Some(true), None),
            sample(10, Some(100.0), Some(500.0), None, None),
            sample(15, None, Some(300.0), Some(false), None),
        ];
        let points = unit_points_from_samples(&samples);
        assert_eq!(points.len(), 2);
        assert_eq!(points[1].pv_w, 0.0);
        assert_eq!(points[1].discharge_w, 0.0);
        assert!(!points[1].grid_on);
    }

    #[test]
    fn a_day_of_five_minute_samples_gives_the_grid_units() {
        let samples: Vec<SolarPoint> = (0..288).map(|index| sample(index * 5, Some(0.0), Some(1000.0), Some(true), Some(0.0))).collect();
        let units = day_units(&unit_points_from_samples(&samples), day(), None);
        assert!((units.grid.grid_kwh - 24.0).abs() < 1e-6, "{}", units.grid.grid_kwh);
        assert!((units.house_kwh - 24.0).abs() < 1e-6);
        assert!(units.has_data());
    }

    #[test]
    fn solar_and_battery_come_off_the_grid_units() {
        let samples: Vec<SolarPoint> = (0..12).map(|index| sample(index * 5, Some(600.0), Some(1000.0), Some(true), Some(100.0))).collect();
        let units = day_units(&unit_points_from_samples(&samples), day(), None);
        assert!((units.house_kwh - 1.0).abs() < 1e-6);
        assert!((units.grid.grid_kwh - 0.3).abs() < 1e-6, "{}", units.grid.grid_kwh);
    }

    #[test]
    fn the_cloud_history_is_used_when_it_has_points_else_the_recordings() {
        let cloud = DayHistory::Samples(vec![sample(0, Some(0.0), Some(800.0), Some(true), Some(0.0))]);
        let recorded = [sample(0, Some(0.0), Some(200.0), Some(true), Some(0.0)), sample(5, Some(0.0), Some(200.0), Some(true), Some(0.0))];
        assert_eq!(choose_points(Some(&cloud), &recorded)[0].house_w, 800.0);
        assert_eq!(choose_points(Some(&DayHistory::Unavailable), &recorded).len(), 2);
        assert_eq!(choose_points(None, &recorded).len(), 2);
        let unusable = DayHistory::Samples(vec![sample(0, None, None, Some(true), None)]);
        assert_eq!(choose_points(Some(&unusable), &recorded).len(), 2);
        assert!(choose_points(Some(&DayHistory::Unavailable), &[]).is_empty());
    }

    #[test]
    fn serials_name_their_folder_and_event_safely() {
        assert_eq!(safe_name("AB12/..\\x y"), "AB12____x_y");
        assert_eq!(event_name("AB-12_x"), "energy://updated/watchpower/AB-12_x");
        assert_eq!(clean_sn("  "), None);
        assert_eq!(clean_sn(" S1 "), Some("S1".into()));
    }
}
