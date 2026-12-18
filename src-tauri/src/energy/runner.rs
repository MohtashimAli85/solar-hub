use std::collections::HashSet;
use std::time::Duration;

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use chrono_tz::Tz;
use tauri::{AppHandle, Manager};

use super::units::{compute_day, day_window, unit_points, HISTORY_KEYS};
use super::{bill_readings, local_now, Backfill, EnergyState, EnergySummary};
use crate::automation::config::BatterySource;
use crate::automation::history::{cloud_samples, HistoryStore};
use crate::automation::AutomationState;
use crate::events;
use crate::inverter::client::{HistoryPoint, SolarClient};
use crate::inverter::InverterError;
use crate::notifications::{Importance, Notifier};

const REFRESH_EVERY: Duration = Duration::from_secs(10 * 60);
/// The login can come in a moment after start (the Keychain may ask first).
const UNCONFIGURED_RETRY: Duration = Duration::from_secs(30);
const BACKFILL_PAUSE: Duration = Duration::from_secs(1);
const BACKFILL_EMIT_EVERY: usize = 5;
/// Give the logger a few minutes past midnight before a day counts as finished.
const DAY_SETTLE_MINUTES: u32 = 15;
/// An empty recent day may just be the cloud catching up, so it isn't saved
/// until it is this old.
const EMPTY_DAY_SAVE_AFTER_DAYS: i64 = 2;
const SAMPLE_BACKFILL_DAYS: i64 = 7;
const SAMPLE_BACKFILL_AGAIN_MINUTES: i64 = 30;

pub fn spawn(state: EnergyState, client: SolarClient, app: AppHandle) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        let mut sample_fill = SampleFill::default();
        loop {
            refresh(&state, &client, &app, &mut sample_fill).await;
            let wait = if client.is_configured() { REFRESH_EVERY } else { UNCONFIGURED_RETRY };
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = state.wake.notified() => {}
            }
        }
    })
}

async fn publish(state: &EnergyState, app: &AppHandle) {
    let summary = state.rebuild().await;
    if summary.configured_meters.len() > 1 {
        if let Some(meter) = state.due_switch(&summary).await {
            if let Some(notifier) = app.try_state::<Notifier>() {
                let label = summary
                    .configured_meters
                    .iter()
                    .find(|info| info.id == meter)
                    .and_then(|info| info.name.clone())
                    .unwrap_or_else(|| format!("Meter {meter}"));
                let evenness = if summary.configured_meters.len() == 2 { "both meters" } else { "the meters" };
                notifier.send(
                    Importance::Action,
                    &format!("Switch to {label}"),
                    &format!("Move the changeover to {label} now to keep {evenness} even this bill."),
                );
            }
        }
    }
    send_meter_alert(state, &summary, app).await;
    events::emit(app, events::ENERGY_UPDATED, summary);
}

/// The desktop's meter-limit alert. Phones pick theirs up in `phone_alerts`.
pub(super) async fn send_meter_alert(state: &EnergyState, summary: &EnergySummary, app: &AppHandle) {
    let Some(notifier) = app.try_state::<Notifier>() else {
        return;
    };
    if let Some(alert) = state.due_meter_alert(summary).await {
        notifier.send(Importance::Action, &alert.title, &alert.body);
    }
}

fn friendly(error: &InverterError) -> String {
    match error {
        InverterError::Config(message) => message.clone(),
        InverterError::Auth(_) => "The inverter cloud rejected the login; check Settings.".into(),
        _ => "Couldn't reach the inverter cloud; showing the last numbers.".into(),
    }
}

async fn fetch_points(client: &SolarClient, tz: Tz, day: NaiveDate, with_soc: bool) -> Result<Vec<HistoryPoint>, InverterError> {
    let (from, to) = day_window(day, tz).ok_or_else(|| InverterError::TimeZone("no such local day".into()))?;
    let mut keys = HISTORY_KEYS.to_vec();
    if with_soc {
        keys.push("batterySOC");
    }
    client.read_attribute_history(from, to, &keys).await
}

async fn fetch_day(client: &SolarClient, tz: Tz, day: NaiveDate) -> Result<Vec<super::units::UnitPoint>, InverterError> {
    Ok(unit_points(&fetch_points(client, tz, day, false).await?, tz))
}

#[derive(Default)]
struct SampleFill {
    last_deep: Option<NaiveDateTime>,
}

struct Recording {
    automation: AutomationState,
    history: HistoryStore,
    with_soc: bool,
}

async fn recording(app: &AppHandle) -> Option<Recording> {
    let automation = app.try_state::<AutomationState>()?.inner().clone();
    let with_soc = automation.config().await.battery_source == BatterySource::Inverter;
    let history = automation.history.clone();
    Some(Recording { automation, history, with_soc })
}

impl Recording {
    fn fill(&self, points: &[HistoryPoint]) -> usize {
        match self.history.merge_cloud_samples(&cloud_samples(points, self.with_soc)) {
            Ok(added) => added,
            Err(error) => {
                tracing::warn!("energy: couldn't fill the recorded samples from the cloud: {error}");
                0
            }
        }
    }

    fn filled(&self) {
        self.automation.mark_cloud_filled(chrono::Local::now().naive_local());
    }

    async fn fill_past_days(&self, client: &SolarClient, tz: Tz, today: NaiveDate) {
        let days = self.history.days_with_gaps(today, SAMPLE_BACKFILL_DAYS);
        let mut added = 0;
        for (index, day) in days.iter().rev().enumerate() {
            if index > 0 {
                tokio::time::sleep(BACKFILL_PAUSE).await;
            }
            match fetch_points(client, tz, *day, self.with_soc).await {
                Ok(points) => added += self.fill(&points),
                Err(error) => {
                    tracing::warn!("energy: samples for {day} failed: {error}");
                    break;
                }
            }
        }
        if added > 0 {
            self.automation.wake.notify_one();
        }
    }
}

async fn refresh(state: &EnergyState, client: &SolarClient, app: &AppHandle, sample_fill: &mut SampleFill) {
    let tz = client.time_zone().await;
    let recording = recording(app).await;
    if !client.is_configured() {
        state.set_tz(tz, false).await;
        publish(state, app).await;
        if let Some(recording) = &recording {
            recording.filled();
        }
        return;
    }
    state.set_tz(tz, true).await;
    let now = local_now(tz);
    let today = now.date();

    let gap_today = recording.as_ref().is_some_and(|recording| recording.history.today_has_gap(now));
    let mut fetched_today = false;
    match fetch_points(client, tz, today, recording.as_ref().is_some_and(|recording| recording.with_soc)).await {
        Ok(raw) => {
            fetched_today = true;
            if let Some(recording) = &recording {
                recording.fill(&raw);
            }
            state.set_today(today, unit_points(&raw, tz), local_now(tz)).await;
            state.set_error(None).await;
        }
        Err(error) => {
            tracing::warn!("energy: today's history failed: {error}");
            state.set_error(Some(friendly(&error))).await;
        }
    }
    if let Some(recording) = &recording {
        recording.filled();
    }
    publish(state, app).await;
    if let Some(recording) = recording.as_ref().filter(|_| fetched_today) {
        let deep_due = sample_fill
            .last_deep
            .is_none_or(|last| gap_today && now - last >= chrono::Duration::minutes(SAMPLE_BACKFILL_AGAIN_MINUTES));
        if deep_due {
            sample_fill.last_deep = Some(now);
            recording.fill_past_days(client, tz, today).await;
        }
    }

    let reading = state.config().await.reading();
    let previous_start = reading.previous_period_start(now);
    let from = previous_start.date();
    let (opening, latest) = bill_readings(&state.records.meter_readings(), reading.period_start(now), previous_start, now);
    let reading_moments = [opening, latest].into_iter().flatten().map(|reading| reading.at);
    let mut fetched = false;
    for start in [previous_start, reading.period_start(now)].into_iter().chain(reading_moments) {
        let day = start.date();
        if day == today || state.has_reading_day(day).await {
            continue;
        }
        match fetch_day(client, tz, day).await {
            Ok(points) => {
                state.set_reading_day_points(day, points).await;
                fetched = true;
            }
            Err(error) => tracing::warn!("energy: reading day {day} failed: {error}"),
        }
    }
    if fetched {
        publish(state, app).await;
    }
    let settle = NaiveTime::from_hms_opt(0, DAY_SETTLE_MINUTES, 0).unwrap_or(NaiveTime::MIN);
    let finished_back = if now.time() >= settle { 1 } else { 2 };
    let last_finished = today - chrono::Duration::days(finished_back);
    let saved: HashSet<NaiveDate> = state.records.days_between(from, last_finished).iter().map(|day| day.date).collect();
    let missing: Vec<NaiveDate> = from
        .iter_days()
        .take_while(|day| *day <= last_finished)
        .filter(|day| !saved.contains(day))
        .collect();
    if missing.is_empty() {
        return;
    }

    let switches = state.records.meter_switches();
    let default_meter = state.config().await.default_meter();
    let total = missing.len() as u32;
    for (index, day) in missing.iter().rev().enumerate() {
        state.set_backfill(Some(Backfill { done: index as u32, total })).await;
        if index % BACKFILL_EMIT_EVERY == 0 {
            publish(state, app).await;
        }
        match fetch_day(client, tz, *day).await {
            Ok(points) => {
                let day_end = day.succ_opt().unwrap_or(*day).and_time(NaiveTime::MIN);
                let (units, _) = compute_day(&points, &switches, default_meter, *day, day_end);
                let old_enough = (today - *day).num_days() > EMPTY_DAY_SAVE_AFTER_DAYS;
                if units.has_data() || old_enough {
                    if let Err(error) = state.records.append_day(&units) {
                        tracing::warn!("energy: couldn't save {day}: {error}");
                    }
                }
            }
            Err(error) => {
                tracing::warn!("energy: history for {day} failed: {error}");
                state.set_error(Some(friendly(&error))).await;
                break;
            }
        }
        tokio::time::sleep(BACKFILL_PAUSE).await;
    }
    state.set_backfill(None).await;
    publish(state, app).await;
}
