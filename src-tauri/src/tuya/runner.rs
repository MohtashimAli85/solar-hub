use std::collections::HashSet;
use std::time::{Duration, Instant};

use chrono::{NaiveDateTime, Utc};
use tauri::AppHandle;

use super::commands::{change, switch};
use super::schedule::{decide, Action, Decision, SolarContext};
use super::TuyaState;
use crate::automation::AutomationState;
use crate::notifications::{Importance, Notifier};
use crate::one_controller::Hold;
use crate::storage::load_app_settings;

const TICK: Duration = Duration::from_secs(30);
const ENERGY_EVERY: Duration = Duration::from_secs(300);
/// Longer gaps (the computer slept) are not counted as use.
const MAX_SAMPLE_GAP_S: f64 = 900.0;
/// A live solar reading older than this is not trusted.
const PV_MAX_AGE_MINUTES: i64 = 20;

/// The phone build has no notification plugin, so alerts are skipped there.
fn notify(notifier: &Option<Notifier>, importance: Importance, title: &str, message: &str) {
    if let Some(notifier) = notifier {
        notifier.send(importance, title, message);
    }
}

pub fn site_now(app: &AppHandle) -> NaiveDateTime {
    let zone = load_app_settings(app).time_zone;
    match zone.parse::<chrono_tz::Tz>() {
        Ok(tz) => Utc::now().with_timezone(&tz).naive_local(),
        Err(_) => chrono::Local::now().naive_local(),
    }
}

async fn solar_context(automation: &AutomationState, now: NaiveDateTime) -> SolarContext {
    let insights = automation.insights().await;
    let pv_w = insights
        .weather
        .as_ref()
        .and_then(|weather| weather.today_measured.last())
        .filter(|point| (now - point.at).num_minutes().abs() <= PV_MAX_AGE_MINUTES)
        .map(|point| point.watts);
    SolarContext {
        soc: insights.soc,
        pv_w,
        fills_today: insights.day.as_ref().is_some_and(|day| day.fills()),
        grid_on: insights.grid.as_ref().and_then(|grid| grid.on),
    }
}

/// While another Solar Hub runs the automation it runs the schedules too.
/// Switching off (a run's end, a protection) is safe to repeat, so it stays.
fn runs_schedules(hold: &Hold) -> bool {
    matches!(hold, Hold::Clear)
}

struct Memory {
    /// Devices already cut during the current outage.
    outage_cut: HashSet<String>,
    last_sample: Instant,
}

pub fn spawn(state: TuyaState, automation: AutomationState, notifier: Option<Notifier>, app: AppHandle) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        let mut memory = Memory { outage_cut: HashSet::new(), last_sample: Instant::now() };
        loop {
            tokio::time::sleep(TICK).await;
            tick(&state, &automation, &notifier, &app, &mut memory).await;
        }
    })
}

async fn tick(state: &TuyaState, automation: &AutomationState, notifier: &Option<Notifier>, app: &AppHandle, memory: &mut Memory) {
    let config = state.config.lock().await.clone();
    if config.devices.is_empty() {
        return;
    }
    let now = site_now(app);
    let ctx = solar_context(automation, now).await;

    let unix_now = Utc::now().timestamp();
    for (id, at) in &config.pending_off {
        if *at > unix_now {
            continue;
        }
        match switch(app, state, id, false, None).await {
            Ok(()) => {}
            Err(error) => state.log(id, format!("could not switch off at the end of the run: {error}")).await,
        }
    }

    for device in &config.devices {
        let (Some(cut), Some(soc)) = (device.cut_below_soc, ctx.soc) else { continue };
        if soc >= cut {
            continue;
        }
        if state.state_of(device).await.on == Some(true) && switch(app, state, &device.id, false, None).await.is_ok() {
            let message = format!("battery {soc:.0}% is below {cut:.0}%, switched off");
            state.log(&device.name, message.clone()).await;
            notify(notifier, Importance::Info, &format!("{} off", device.name), &message);
        }
    }

    match ctx.grid_on {
        Some(true) => memory.outage_cut.clear(),
        Some(false) => {
            let fresh: Vec<_> = config.devices.iter().filter(|device| device.cut_on_outage && !memory.outage_cut.contains(&device.id)).collect();
            for device in fresh {
                memory.outage_cut.insert(device.id.clone());
                if state.state_of(device).await.on == Some(true) && switch(app, state, &device.id, false, None).await.is_ok() {
                    state.log(&device.name, "the grid is off, switched off").await;
                    notify(notifier, Importance::Info, &format!("{} off", device.name), "The grid went off, so it was switched off.");
                }
            }
        }
        None => {}
    }

    if memory.last_sample.elapsed() >= ENERGY_EVERY {
        let elapsed = memory.last_sample.elapsed().as_secs_f64().min(MAX_SAMPLE_GAP_S);
        memory.last_sample = Instant::now();
        let readings = futures_util::future::join_all(config.devices.iter().map(|device| state.state_of(device))).await;
        let date = now.date();
        let _ = change(app, state, |config| {
            for reading in readings.iter().filter(|reading| reading.online) {
                super::record_energy(config, &reading.id, date, reading.energy_kwh, reading.power_w, elapsed);
            }
        })
        .await;
    }

    if !runs_schedules(&automation.controller.borrow()) {
        return;
    }
    let mut notes = state.notes.lock().await;
    for schedule in &config.schedules {
        let Some(device) = config.devices.iter().find(|device| device.id == schedule.device_id) else { continue };
        let finished = |today| {
            let id = schedule.id.clone();
            move |config: &mut super::TuyaConfig| {
                if let Some(found) = config.schedules.iter_mut().find(|found| found.id == id) {
                    found.last_run = Some(today);
                }
            }
        };
        match decide(schedule, now, device.watts, &ctx) {
            Decision::NotDue => {
                notes.remove(&schedule.id);
            }
            Decision::Hold(reason) => {
                let note = format!("waiting, {reason}");
                if notes.get(&schedule.id) != Some(&note) {
                    state.log(&device.name, note.clone()).await;
                    notes.insert(schedule.id.clone(), note);
                }
            }
            Decision::Skip(reason) => {
                notes.remove(&schedule.id);
                state.log(&device.name, format!("scheduled {} {reason}", schedule.time)).await;
                notify(notifier, Importance::Info, &format!("{} not run", device.name), &format!("The {} schedule was {reason}.", schedule.time));
                let _ = change(app, state, finished(now.date())).await;
            }
            Decision::Fire => {
                let on = schedule.action == Action::On;
                let minutes = if on { schedule.duration_min } else { None };
                match switch(app, state, &device.id, on, minutes).await {
                    Ok(()) => {
                        notes.remove(&schedule.id);
                        let verb = if on { "on" } else { "off" };
                        notify(notifier, Importance::Info, &format!("{} {verb}", device.name), &format!("Switched {verb} by its {} schedule.", schedule.time));
                        let _ = change(app, state, finished(now.date())).await;
                    }
                    Err(error) => {
                        let note = format!("schedule failed: {error}");
                        if notes.get(&schedule.id) != Some(&note) {
                            state.log(&device.name, note.clone()).await;
                            notes.insert(schedule.id.clone(), note);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedules_wait_while_another_solar_hub_is_in_charge_or_that_is_not_known_yet() {
        assert!(runs_schedules(&Hold::Clear));
        assert!(!runs_schedules(&Hold::Checking));
        assert!(!runs_schedules(&Hold::Held(crate::one_controller::MAIN_APP_RUNNING)));
    }
}
