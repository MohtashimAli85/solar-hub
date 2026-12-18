use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use chrono::{NaiveDateTime, Utc};
use tauri::AppHandle;

use super::commands::{change, switch};
use super::schedule::{decide, Action, Decision, SolarContext};
use super::{Tank, TuyaState};
use crate::automation::AutomationState;
use crate::notifications::{Importance, Notifier};
use crate::storage::load_app_settings;

const TICK: Duration = Duration::from_secs(15);
/// How often a running motor's tank sensor is checked, and how often a stopped one is looked at.
const RUNNING_CHECK: Duration = Duration::from_secs(30);
/// While push is connected, polling is only a safety net.
const PUSH_BACKUP_CHECK: Duration = Duration::from_secs(60);
const IDLE_CHECK: Duration = Duration::from_secs(60);
/// A motor stops when its sensor has been offline or silent this long.
const SENSOR_GRACE: Duration = Duration::from_secs(60);
const ENERGY_EVERY: Duration = Duration::from_secs(300);
/// Longer gaps (the computer slept) are not counted as use.
const MAX_SAMPLE_GAP_S: f64 = 900.0;
/// A live solar reading older than this is not trusted.
const PV_MAX_AGE_MINUTES: i64 = 20;

/// The phone build has no notification plugin, so alerts wait for the phone's watch service to post them.
fn notify(state: &TuyaState, notifier: &Option<Notifier>, importance: Importance, title: &str, message: &str) {
    match notifier {
        Some(notifier) => notifier.send(importance, title, message),
        None => state.queue_alert(title, message),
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

/// Stops a motor when its tank is full, or when its sensor can't be trusted.
async fn guard_tanks(state: &TuyaState, app: &AppHandle, notifier: &Option<Notifier>, memory: &mut Memory, devices: &[super::TuyaDevice]) {
    let guarded: Vec<_> = devices.iter().filter(|device| device.tank_sensor.is_some()).collect();
    if guarded.is_empty() {
        return;
    }
    let pushed = state.push_up.load(std::sync::atomic::Ordering::Relaxed);
    let wait = if memory.running.is_empty() { IDLE_CHECK } else if pushed { PUSH_BACKUP_CHECK } else { RUNNING_CHECK };
    if memory.last_guard.is_some_and(|at| at.elapsed() < wait) {
        return;
    }
    memory.last_guard = Some(Instant::now());
    for device in guarded {
        let Some(sensor) = device.tank_sensor.as_deref() else { continue };
        if state.state_of(device).await.on != Some(true) {
            memory.running.remove(&device.id);
            memory.sensor_lost.remove(&device.id);
            continue;
        }
        memory.running.insert(device.id.clone());
        let reason = match state.tank_level(sensor).await {
            Tank::Dry => {
                memory.sensor_lost.remove(&device.id);
                continue;
            }
            Tank::Full => "the tank is full".to_string(),
            Tank::Unknown(why) => {
                let since = *memory.sensor_lost.entry(device.id.clone()).or_insert_with(Instant::now);
                if since.elapsed() < SENSOR_GRACE {
                    continue;
                }
                format!("{why} for over a minute")
            }
        };
        match switch(app, state, &device.id, false, None).await {
            Ok(()) => {
                memory.running.remove(&device.id);
                memory.sensor_lost.remove(&device.id);
                state.log(&device.name, format!("{reason}, switched off")).await;
                notify(state, notifier, Importance::Change, &format!("{} off", device.name), &format!("Switched off: {reason}."));
            }
            Err(error) => {
                state.log(&device.name, format!("{reason}, but it could not be switched off: {error}")).await;
                notify(state, notifier, Importance::Action, &format!("{} still on", device.name), &format!("{reason}, but switching it off failed. Turn it off by hand."));
            }
        }
    }
}

struct Memory {
    /// Devices already cut during the current outage.
    outage_cut: HashSet<String>,
    last_sample: Instant,
    last_guard: Option<Instant>,
    /// Motors seen running at the last guard check.
    running: HashSet<String>,
    /// When each running motor's sensor was first found unreadable.
    sensor_lost: HashMap<String, Instant>,
}

pub fn spawn(state: TuyaState, automation: AutomationState, notifier: Option<Notifier>, app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut memory = Memory { outage_cut: HashSet::new(), last_sample: Instant::now(), last_guard: None, running: HashSet::new(), sensor_lost: HashMap::new() };
        loop {
            let woken = tokio::select! {
                _ = tokio::time::sleep(TICK) => false,
                _ = state.wake.notified() => true,
            };
            if woken {
                memory.last_guard = None;
            }
            tick(&state, &automation, &notifier, &app, &mut memory).await;
        }
    });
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
            notify(state, notifier, Importance::Info, &format!("{} off", device.name), &message);
        }
    }

    guard_tanks(state, app, notifier, memory, &config.devices).await;

    match ctx.grid_on {
        Some(true) => memory.outage_cut.clear(),
        Some(false) => {
            let fresh: Vec<_> = config.devices.iter().filter(|device| device.cut_on_outage && !memory.outage_cut.contains(&device.id)).collect();
            for device in fresh {
                memory.outage_cut.insert(device.id.clone());
                if state.state_of(device).await.on == Some(true) && switch(app, state, &device.id, false, None).await.is_ok() {
                    state.log(&device.name, "the grid is off, switched off").await;
                    notify(state, notifier, Importance::Info, &format!("{} off", device.name), "The grid went off, so it was switched off.");
                }
            }
        }
        None => {}
    }

    if memory.last_sample.elapsed() >= ENERGY_EVERY {
        let elapsed = memory.last_sample.elapsed().as_secs_f64().min(MAX_SAMPLE_GAP_S);
        memory.last_sample = Instant::now();
        let readings = futures_util::future::join_all(config.devices.iter().filter(|device| !device.is_sensor()).map(|device| state.state_of(device))).await;
        let date = now.date();
        let _ = change(app, state, |config| {
            for reading in readings.iter().filter(|reading| reading.online) {
                super::record_energy(config, &reading.id, date, reading.energy_kwh, reading.power_w, elapsed);
            }
        })
        .await;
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
                notify(state, notifier, Importance::Info, &format!("{} not run", device.name), &format!("The {} schedule was {reason}.", schedule.time));
                let _ = change(app, state, finished(now.date())).await;
            }
            Decision::Fire => {
                let on = schedule.action == Action::On;
                let minutes = if on { schedule.duration_min } else { None };
                match switch(app, state, &device.id, on, minutes).await {
                    Ok(()) => {
                        notes.remove(&schedule.id);
                        let verb = if on { "on" } else { "off" };
                        notify(state, notifier, Importance::Info, &format!("{} {verb}", device.name), &format!("Switched {verb} by its {} schedule.", schedule.time));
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
