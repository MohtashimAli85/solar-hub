use std::sync::atomic::Ordering;

use chrono::{Local, Utc};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use super::config::AutomationConfig;
use super::timed::{Control, StartFacts, TimedControl, TimedRequest};
use crate::battery::BatteryState;
use crate::one_controller::Hold;
use crate::geyser::jobs::{finish_direct, step_text, Job, JobPhase};
use crate::geyser::press::{press_reliably, Step, MANUAL_PLAN};
use crate::geyser::{Button, GeyserRemote, RemoteStatus};
use crate::scooter::{ScooterReading, ScooterState};
use super::history::DecisionRow;
use super::insights::AutomationInsights;
use super::loads::{geyser_levels, By, EditState, GeyserBoost, GeyserIntent, GeyserNow, GeyserRequest, GeyserTopups, LoadEdit, LoadKind, LoadPhase, LoadsAnswer, NowKind};
use super::{AutomationState, AutomationStatus};
use crate::notifications::Notifier;

#[tauri::command]
pub async fn get_automation_status(state: State<'_, AutomationState>) -> Result<AutomationStatus, String> {
    Ok(state.status().await)
}

#[tauri::command]
pub async fn get_automation_config(state: State<'_, AutomationState>) -> Result<AutomationConfig, String> {
    Ok(state.saved_config().await)
}

#[tauri::command]
pub async fn update_automation_config(
    app: AppHandle,
    state: State<'_, AutomationState>,
    config: AutomationConfig,
) -> Result<AutomationConfig, String> {
    crate::one_controller::check_turning_on(&state, &config).await?;
    state.apply_config(&app, config).await
}

#[tauri::command]
pub async fn get_geyser_topups(state: State<'_, AutomationState>) -> Result<GeyserTopups, String> {
    Ok(state.geyser_topups().await)
}

#[tauri::command]
pub async fn set_geyser_topups(app: AppHandle, state: State<'_, AutomationState>, topups: GeyserTopups) -> Result<GeyserTopups, String> {
    crate::storage::save_geyser_topups(&app, &topups)?;
    *state.geyser_topups.lock().await = topups;
    state.loads_touched();
    Ok(topups)
}

#[tauri::command]
pub async fn get_geyser_boost(state: State<'_, AutomationState>) -> Result<GeyserBoost, String> {
    Ok(state.geyser_boost().await)
}

#[tauri::command]
pub async fn save_geyser_boost(app: AppHandle, state: State<'_, AutomationState>, settings: GeyserBoost) -> Result<GeyserBoost, String> {
    if !settings.below_c.is_finite() {
        return Err("Enter the temperature as a number".into());
    }
    crate::storage::save_geyser_boost(&app, &settings)?;
    *state.geyser_boost.lock().await = settings;
    state.loads_touched();
    Ok(settings)
}

#[tauri::command]
pub async fn resume_geyser(state: State<'_, AutomationState>) -> Result<(), String> {
    state.geyser_resume.store(true, std::sync::atomic::Ordering::SeqCst);
    state.set_status(|status| status.loads.geyser.held_off_until = None).await;
    state.loads_touched();
    Ok(())
}

#[tauri::command]
pub async fn force_automation_check(state: State<'_, AutomationState>) -> Result<(), String> {
    state.force_check.store(true, std::sync::atomic::Ordering::SeqCst);
    state.wake.notify_one();
    Ok(())
}

#[tauri::command]
pub async fn refresh_forecast(state: State<'_, AutomationState>) -> Result<(), String> {
    state.refresh_forecast.store(true, std::sync::atomic::Ordering::SeqCst);
    state.wake.notify_one();
    Ok(())
}

#[tauri::command]
pub async fn get_automation_insights(state: State<'_, AutomationState>) -> Result<AutomationInsights, String> {
    Ok(state.insights().await)
}

#[tauri::command]
pub async fn get_automation_decisions(
    state: State<'_, AutomationState>,
    limit: Option<usize>,
) -> Result<Vec<DecisionRow>, String> {
    let today = chrono::Local::now().date_naive();
    Ok(state.history.recent_decisions(today, limit.unwrap_or(20).min(200)))
}

#[tauri::command]
pub async fn open_records_folder(app: AppHandle, state: State<'_, AutomationState>) -> Result<(), String> {
    let root = state.history.root();
    std::fs::create_dir_all(root).map_err(|error| error.to_string())?;
    app.opener()
        .open_path(root.display().to_string(), None::<&str>)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn mark_water_done(app: AppHandle, state: State<'_, AutomationState>) -> Result<AutomationStatus, String> {
    let today = chrono::Local::now().date_naive();
    crate::storage::save_water_done_on(&app, today)?;
    *state.water_done_on.lock().await = Some(today);
    state
        .set_status(|status| {
            status.water.phase = super::water::WaterPhase::Done;
            status.water.note = None;
            status.loads.water.phase = LoadPhase::Done;
            status.loads.water.note = Some("Filled · updating the plan…".into());
            status.loads.water_running_since = None;
            status.loads.tank_question = None;
        })
        .await;
    state.loads_touched();
    Ok(state.status().await)
}

#[tauri::command]
pub async fn mark_geyser_done(app: AppHandle, state: State<'_, AutomationState>) -> Result<AutomationStatus, String> {
    let today = chrono::Local::now().date_naive();
    crate::storage::save_geyser_done_on(&app, today)?;
    *state.geyser_done_on.lock().await = Some(today);
    state
        .set_status(|status| {
            status.loads.geyser.row.phase = super::loads::LoadPhase::Done;
            status.loads.geyser.row.note = Some("Marked done for today.".into());
        })
        .await;
    state.loads_touched();
    Ok(state.status().await)
}

/// The cloudy-morning answer: "On now" starts the geyser, "Not today" keeps it
/// off for the day and is remembered across a restart.
pub async fn apply_geyser_cloudy(app: &AppHandle, state: &AutomationState, on_now: bool) -> Result<(), String> {
    if on_now {
        *state.loads_answer.lock().await = Some(LoadsAnswer::GeyserOnNow);
    } else {
        let today = chrono::Local::now().date_naive();
        crate::storage::save_geyser_skip_on(app, today)?;
        *state.geyser_skip_on.lock().await = Some(today);
    }
    state.set_status(|status| status.loads.geyser.asking_since = None).await;
    state.loads_touched();
    Ok(())
}

#[tauri::command]
pub async fn answer_geyser_cloudy(app: AppHandle, state: State<'_, AutomationState>, on_now: bool) -> Result<AutomationStatus, String> {
    apply_geyser_cloudy(&app, &state, on_now).await?;
    Ok(state.status().await)
}

#[tauri::command]
pub async fn skip_scooter_today(app: AppHandle, state: State<'_, AutomationState>) -> Result<AutomationStatus, String> {
    let today = chrono::Local::now().date_naive();
    crate::storage::save_ev_skip_on(&app, today)?;
    *state.ev_skip_on.lock().await = Some(today);
    state
        .set_status(|status| {
            status.loads.ev.row.phase = super::loads::LoadPhase::Skipped;
            status.loads.ev.row.note = Some("Skipped for today.".into());
        })
        .await;
    state.loads_touched();
    Ok(state.status().await)
}

#[tauri::command]
pub async fn answer_loads_question(state: State<'_, AutomationState>, yes: bool) -> Result<AutomationStatus, String> {
    *state.loads_answer.lock().await = Some(if yes { LoadsAnswer::Yes } else { LoadsAnswer::No });
    state.set_status(|status| status.loads.question = None).await;
    state.loads_touched();
    Ok(state.status().await)
}

/// The family saying what the load that's on now really is.
#[tauri::command]
pub async fn name_load(state: State<'_, AutomationState>, name: String) -> Result<AutomationStatus, String> {
    let name = crate::household::check_appliance_name(&name)?;
    state.load_namings.lock().await.push(name);
    state.loads_touched();
    Ok(state.status().await)
}

#[tauri::command]
pub async fn forget_appliance(app: AppHandle, state: State<'_, AutomationState>, name: String) -> Result<AutomationStatus, String> {
    let remaining = {
        let mut appliances = state.appliances.lock().await;
        appliances.retain(|known| !known.name.trim().eq_ignore_ascii_case(name.trim()));
        crate::storage::save_appliances(&app, &appliances)?;
        appliances.clone()
    };
    state.set_status(|status| status.loads.appliances = remaining).await;
    state.loads_touched();
    Ok(state.status().await)
}

/// Saves or clears one of the remembered days, keeping the app's copy in step.
async fn set_day(app: &AppHandle, cell: &tokio::sync::Mutex<Option<chrono::NaiveDate>>, key: &str, date: Option<chrono::NaiveDate>) -> Result<(), String> {
    crate::storage::save_day(app, key, date)?;
    *cell.lock().await = date;
    Ok(())
}

async fn clear_if_today(app: &AppHandle, cell: &tokio::sync::Mutex<Option<chrono::NaiveDate>>, key: &str, today: chrono::NaiveDate) -> Result<(), String> {
    if *cell.lock().await == Some(today) {
        set_day(app, cell, key, None).await?;
    }
    Ok(())
}

/// The family correcting what the app believes about a load.
#[tauri::command]
pub async fn edit_load(app: AppHandle, state: State<'_, AutomationState>, edit: LoadEdit) -> Result<AutomationStatus, String> {
    if edit.state == EditState::Hot && edit.load != LoadKind::Geyser {
        return Err("Only the geyser can be on with its water hot".into());
    }
    if edit.load == LoadKind::Geyser {
        *state.geyser_request.lock().await = None;
        state.clear_geyser_refusal();
        state.geyser_jobs.correct();
    }
    let today = chrono::Local::now().date_naive();
    match (edit.load, edit.state) {
        (LoadKind::Water, EditState::Done) => set_day(&app, &state.water_done_on, "water_done_on", Some(today)).await?,
        (LoadKind::Water, _) => clear_if_today(&app, &state.water_done_on, "water_done_on", today).await?,
        (LoadKind::Geyser, EditState::Done) => set_day(&app, &state.geyser_done_on, "geyser_done_on", Some(today)).await?,
        (LoadKind::Geyser, _) => clear_if_today(&app, &state.geyser_done_on, "geyser_done_on", today).await?,
        (LoadKind::Hotplate, EditState::Off) => clear_if_today(&app, &state.hotplate_on, "hotplate_on", today).await?,
        (LoadKind::Hotplate, _) => {
            set_day(&app, &state.hotplate_on, "hotplate_on", Some(today)).await?;
            clear_if_today(&app, &state.hotplate_skip_on, "hotplate_skip_on", today).await?;
        }
        (LoadKind::Ev, EditState::On) => clear_if_today(&app, &state.ev_skip_on, "ev_skip_on", today).await?,
        (LoadKind::Ev, _) => {}
    }
    let (phase, note) = match edit.state {
        EditState::On => (LoadPhase::Running, "On · updating the plan…"),
        EditState::Off => (LoadPhase::Waiting, "Off · updating the plan…"),
        EditState::Done => (LoadPhase::Done, "Done · updating the plan…"),
        EditState::Hot => (LoadPhase::Done, "Hot · updating the plan…"),
    };
    let kind = edit.load;
    state
        .set_status(|status| {
            let loads = &mut status.loads;
            let row = match kind {
                LoadKind::Water => &mut loads.water,
                LoadKind::Geyser => &mut loads.geyser.row,
                LoadKind::Hotplate => &mut loads.hotplate.row,
                LoadKind::Ev => &mut loads.ev.row,
            };
            row.phase = phase;
            row.note = Some(note.into());
            if kind == LoadKind::Geyser {
                loads.geyser.now = corrected_now(&edit, loads.geyser.now.watts);
                loads.geyser.needs_answer = false;
                loads.geyser.refuse_on = None;
                loads.geyser.refuse_off = None;
                if matches!(edit.state, EditState::On | EditState::Hot) {
                    loads.geyser.held_off_until = None;
                }
            }
            if kind == LoadKind::Water {
                loads.tank_question = None;
                if phase == LoadPhase::Done {
                    status.water.phase = super::water::WaterPhase::Done;
                }
            }
        })
        .await;
    state.loads_edits.lock().await.push(edit);
    state.loads_touched();
    Ok(state.status().await)
}

fn corrected_now(edit: &LoadEdit, watts: Option<f64>) -> GeyserNow {
    let watts = edit.watts.or(watts);
    let (kind, watts, hot) = match edit.state {
        EditState::On => (NowKind::On, watts, false),
        EditState::Hot => (NowKind::On, watts, true),
        EditState::Off => (NowKind::Off, None, false),
        EditState::Done => (NowKind::Off, None, true),
    };
    GeyserNow { kind, watts, hot, by: Some(By::Family), since: Some(chrono::Local::now().naive_local()) }
}

#[tauri::command]
pub async fn hotplate_done(state: State<'_, AutomationState>) -> Result<AutomationStatus, String> {
    *state.loads_answer.lock().await = Some(LoadsAnswer::HotplateDone);
    state
        .set_status(|status| {
            status.loads.hotplate.row.phase = LoadPhase::Done;
            status.loads.hotplate.row.note = Some("Done cooking · updating the plan…".into());
        })
        .await;
    state.loads_touched();
    Ok(state.status().await)
}

#[tauri::command]
pub async fn skip_hotplate_today(app: AppHandle, state: State<'_, AutomationState>) -> Result<AutomationStatus, String> {
    let today = chrono::Local::now().date_naive();
    crate::storage::save_hotplate_skip_on(&app, today)?;
    *state.hotplate_skip_on.lock().await = Some(today);
    state
        .set_status(|status| {
            status.loads.hotplate.row.phase = super::loads::LoadPhase::Skipped;
            status.loads.hotplate.row.note = Some("Not cooking on the hotplate today.".into());
        })
        .await;
    state.loads_touched();
    Ok(state.status().await)
}

/// A power-cycled read switches the scooter on and off again, so it only
/// runs when asked for here or when the setting allows it while charging.
#[tauri::command]
pub async fn read_scooter_now(
    state: State<'_, AutomationState>,
    scooter: State<'_, ScooterState>,
    power_cycle: bool,
) -> Result<ScooterReading, String> {
    let config = state.saved_config().await;
    let mac = Some(config.ev_ble_mac.as_str()).filter(|mac| !mac.is_empty());
    let reading = scooter.read(&config.ev_ble_name, mac, power_cycle).await;
    state.loads_touched();
    reading
}

const GEYSER_TIMER_MINUTES: std::ops::RangeInclusive<u32> = 5..=180;

fn refused(state: &AutomationState, reason: String) -> String {
    state.refuse_geyser(reason.clone(), Local::now().naive_local());
    state.wake.notify_one();
    reason
}

const WAITING: &str = "Reading the load to work out what to press…";

async fn geyser_remote(state: &AutomationState) -> Result<GeyserRemote, String> {
    let host = state.saved_config().await.geyser_esp32_host;
    if host.is_empty() {
        return Err("Set the ESP32's address in the geyser settings first".into());
    }
    Ok(GeyserRemote::new(&host))
}

fn button(name: &str) -> Result<Button, String> {
    Button::parse(name).ok_or_else(|| format!("unknown geyser button: {name}"))
}

#[tauri::command]
pub async fn get_geyser_remote(state: State<'_, AutomationState>) -> Result<RemoteStatus, String> {
    geyser_remote(&state).await?.status().await
}

#[tauri::command]
pub async fn get_geyser_jobs(state: State<'_, AutomationState>) -> Result<Vec<Job>, String> {
    Ok(state.geyser_jobs.snapshot())
}

/// Temperature presses: sent in the background, retried when they never
/// reached the ESP32, and checked on its status before any retry when the
/// reply never came. A newer press of the same button replaces the old one.
#[tauri::command]
pub async fn press_geyser_button(state: State<'_, AutomationState>, name: String) -> Result<(), String> {
    let button = match button(&name)? {
        button @ (Button::TempUp | Button::TempDown) => button,
        _ => return Err(format!("{name} isn't a temperature button")),
    };
    let remote = geyser_remote(&state).await?;
    let jobs = state.geyser_jobs.clone();
    let key = button.as_str();
    let id = jobs.begin(key, false, &step_text(Step::Sending));
    tauri::async_runtime::spawn(async move {
        let cancelled = || !jobs.is_current(key, id);
        let end = press_reliably(&remote, button, &MANUAL_PLAN, &cancelled, &mut |step| {
            jobs.update(key, id, JobPhase::Working, step_text(step));
        })
        .await;
        finish_direct(&jobs, key, id, &end);
    });
    Ok(())
}

/// On at a level (`watts`) or off (`None`), worked out and checked like the
/// app's own presses.
#[tauri::command]
pub async fn switch_geyser(state: State<'_, AutomationState>, watts: Option<f64>, minutes: Option<u32>) -> Result<(), String> {
    let config = state.saved_config().await;
    if config.geyser_esp32_host.is_empty() {
        return Err(refused(&state, "Set the ESP32's address in the geyser settings first".into()));
    }
    let minutes = minutes.filter(|_| watts.is_some());
    if minutes.is_some_and(|minutes| !GEYSER_TIMER_MINUTES.contains(&minutes)) {
        return Err(refused(&state, "Set a time between 5 and 180 minutes.".into()));
    }
    let intent = match watts {
        Some(watts) => {
            let level = geyser_levels(&config).into_iter().find(|level| (level - watts).abs() < 1.0);
            GeyserIntent::On(level.ok_or_else(|| refused(&state, format!("{watts:.0} W isn't one of the geyser's levels")))?)
        }
        None => GeyserIntent::Off,
    };
    let geyser = state.status().await.loads.geyser;
    if let Some(reason) = if intent == GeyserIntent::Off { geyser.refuse_off } else { geyser.refuse_on } {
        return Err(refused(&state, reason));
    }
    let key = if intent == GeyserIntent::Off { "off" } else { "on" };
    state.geyser_jobs.begin(key, true, WAITING);
    let request = match (intent, minutes) {
        (GeyserIntent::On(watts), Some(minutes)) => GeyserRequest::For { watts, minutes },
        _ => GeyserRequest::Switch(intent),
    };
    state.queue_geyser(request).await;
    state.loads_touched();
    Ok(())
}

/// Presses one element's button (800 or 1200) through the engine, so the
/// press is remembered and checked on the load.
#[tauri::command]
pub async fn toggle_geyser_element(state: State<'_, AutomationState>, name: String) -> Result<(), String> {
    let config = state.saved_config().await;
    if config.geyser_esp32_host.is_empty() {
        return Err("Set the ESP32's address in the geyser settings first".into());
    }
    let button = match button(&name)? {
        button @ (Button::W800 | Button::W1200) => button,
        _ => return Err(format!("{name} isn't an element button")),
    };
    state.geyser_jobs.begin(button.as_str(), true, WAITING);
    state.queue_geyser(GeyserRequest::Toggle(button)).await;
    state.loads_touched();
    Ok(())
}

const SHOWS_ONLY: &str = "This phone only shows values. Start it from the Mac.";

#[tauri::command]
pub async fn start_timed(
    state: State<'_, AutomationState>,
    battery: State<'_, BatteryState>,
    request: TimedRequest,
) -> Result<TimedControl, String> {
    if state.mirroring_mac.load(Ordering::SeqCst) {
        return Err(SHOWS_ONLY.into());
    }
    let config = state.saved_config().await;
    let has_battery = config.battery_source.reads_battery();
    let soc = if has_battery {
        let reading = battery.resolve_reading(config.battery_source, &config, Utc::now()).await;
        reading.soc.filter(|_| reading.is_live())
    } else {
        None
    };
    let now = Local::now().naive_local();
    let control = state.timed.start(&request, &StartFacts { now, has_battery, soc, min_soc: config.min_soc_percent })?;
    state.wake.notify_one();
    Ok(control)
}

#[tauri::command]
pub async fn stop_timed(state: State<'_, AutomationState>, control: Control) -> Result<(), String> {
    if state.mirroring_mac.load(Ordering::SeqCst) {
        return Err(SHOWS_ONLY.into());
    }
    let config = state.saved_config().await;
    let hand_back = config.enabled
        && !config.dry_run
        && config.battery_source.reads_battery()
        && state.ai_configured()
        && matches!(*state.controller.borrow(), Hold::Clear);
    state.timed.stop(control, Local::now().naive_local(), hand_back);
    state.wake.notify_one();
    Ok(())
}

#[tauri::command]
pub async fn release_mode_hold(state: State<'_, AutomationState>) -> Result<(), String> {
    if state.mirroring_mac.load(Ordering::SeqCst) {
        return Err("This phone only shows values. Do it from the Mac.".into());
    }
    state.release_mode_hold.store(true, Ordering::SeqCst);
    state.set_status(|status| status.family_hold_until = None).await;
    state.wake.notify_one();
    Ok(())
}

#[tauri::command]
pub async fn send_test_notification(notifier: State<'_, Notifier>) -> Result<(), String> {
    notifier.send_test(
        "Solar Hub",
        "Test notification — native banners are working.",
    );
    Ok(())
}

