use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::time::{sleep, timeout, timeout_at, Instant};

use crate::automation::loads::NowKind;
use crate::automation::runner::{write_and_read_back, SettingPort};
use crate::automation::timed::{Control, Run, RunPhase, Setting, TimedBook, SBG_OUTPUT, SOLAR_OUTPUT};
use crate::automation::{AutomationState, GridChargeState};
use crate::geyser::jobs::JobPhase;
use crate::inverter::InverterState;
use crate::one_controller::Hold;

#[cfg(target_os = "macos")]
pub mod macos;

const ASKED_EVENT: &str = "quit://asked";
const CHANGED_EVENT: &str = "quit://changed";
const SHOWN_WAIT: Duration = Duration::from_secs(4);
const FACTS_WAIT: Duration = Duration::from_secs(1);
const SAFE_WAIT: Duration = Duration::from_secs(40);
const ROUNDS: u32 = 3;
const ROUND_GAP: Duration = Duration::from_secs(3);
const LOOK_EVERY: Duration = Duration::from_millis(500);
const HAND_BACK_WAIT: Duration = Duration::from_secs(2);
const CHARGER_SOLAR: u32 = 0;
const CHARGER_UTILITY: u32 = 1;

#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub attending: bool,
    pub automation_on: bool,
    pub runs: Vec<Run>,
    pub mode: Option<u32>,
    pub charger: Option<u32>,
    pub grid_charging: bool,
    pub geyser_on: bool,
    pub probing: bool,
}

impl Facts {
    fn live(&self, control: Control) -> Option<&Run> {
        self.runs.iter().find(|run| run.live() && run.control() == control)
    }

    fn charges_from_grid(&self) -> bool {
        self.attending && (self.grid_charging || self.charger == Some(CHARGER_UTILITY))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Write(Setting, u32),
    GeyserOff,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Action::Write(Setting::ChargerPriority, _) => "Stop charging from the grid",
            Action::Write(Setting::OutputMode, _) => "Set the inverter to Solar",
            Action::Write(Setting::SmartLoad, 1) => "Switch Smart load back on",
            Action::Write(Setting::SmartLoad, _) => "Switch Smart load back off",
            Action::GeyserOff => "Switch the geyser off",
        }
    }
}

fn mode_name(value: u32) -> &'static str {
    match value {
        SOLAR_OUTPUT => "Solar",
        SBG_OUTPUT => "SBG",
        _ => "Utility",
    }
}

fn run_line(run: &Run) -> String {
    let ending = matches!(run.phase, RunPhase::Ending | RunPhase::EndFailed);
    match run.control() {
        Control::GridCharge if ending => "Grid charging still has to be switched off.".into(),
        Control::GridCharge => "Grid charging is running on a timer.".into(),
        Control::OutputMode if ending => "The output mode timer still has to be ended.".into(),
        Control::OutputMode => format!("{} mode is being held on a timer.", mode_name(run.value)),
        Control::SmartLoad if ending => "The Smart load timer still has to be ended.".into(),
        Control::SmartLoad => format!("Smart load is {} on a timer.", if run.value == 1 { "on" } else { "off" }),
    }
}

pub fn unattended(facts: &Facts) -> Vec<String> {
    let mut items: Vec<String> = facts.runs.iter().filter(|run| run.live()).map(run_line).collect();
    if facts.live(Control::GridCharge).is_none() && facts.charges_from_grid() {
        items.push("The inverter is set to charge the battery from the grid.".into());
    }
    let held_on_sbg = facts.live(Control::OutputMode).is_some_and(|run| run.value == SBG_OUTPUT);
    if facts.attending && (facts.automation_on || facts.probing) && facts.mode == Some(SBG_OUTPUT) && !held_on_sbg {
        items.push("The inverter is on SBG, so the house runs from the battery and nothing will switch it back to Solar.".into());
    }
    if facts.attending && facts.geyser_on {
        items.push("The geyser is on.".into());
    }
    items
}

pub fn safe_actions(facts: &Facts) -> Vec<Action> {
    let mut actions = Vec::new();
    let timed_grid = facts.live(Control::GridCharge).is_some();
    if timed_grid || facts.charges_from_grid() {
        actions.push(Action::Write(Setting::ChargerPriority, CHARGER_SOLAR));
    }
    let off_solar = facts.attending && facts.mode.is_some_and(|mode| mode != SOLAR_OUTPUT);
    if timed_grid || facts.live(Control::OutputMode).is_some() || off_solar {
        actions.push(Action::Write(Setting::OutputMode, SOLAR_OUTPUT));
    }
    if let Some(run) = facts.live(Control::SmartLoad) {
        actions.extend(run.end_writes(false, false).into_iter().map(|(setting, value)| Action::Write(setting, value)));
    }
    if facts.attending && facts.geyser_on {
        actions.push(Action::GeyserOff);
    }
    actions
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Waiting,
    Working,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QuitStep {
    pub label: String,
    pub state: StepState,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QuitPrompt {
    pub id: u64,
    pub items: Vec<String>,
    pub steps: Vec<QuitStep>,
    pub working: bool,
}

#[derive(Default)]
struct Asking {
    next_id: u64,
    shown: u64,
    prompt: Option<QuitPrompt>,
}

fn steps(actions: &[Action]) -> Vec<QuitStep> {
    actions.iter().map(|action| QuitStep { label: action.label().into(), state: StepState::Waiting, note: None }).collect()
}

#[derive(Default)]
pub struct QuitGate {
    asking: Mutex<Asking>,
}

impl QuitGate {
    fn lock(&self) -> MutexGuard<'_, Asking> {
        self.asking.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn current(&self) -> Option<QuitPrompt> {
        self.lock().prompt.clone()
    }

    pub fn working(&self) -> bool {
        self.lock().prompt.as_ref().is_some_and(|prompt| prompt.working)
    }

    pub fn ask(&self, items: Vec<String>, actions: Vec<Action>) -> QuitPrompt {
        let mut asking = self.lock();
        asking.next_id += 1;
        let prompt = QuitPrompt { id: asking.next_id, items, steps: steps(&actions), working: false };
        asking.prompt = Some(prompt.clone());
        prompt
    }

    pub fn shown(&self, id: u64) {
        let mut asking = self.lock();
        asking.shown = asking.shown.max(id);
    }

    pub fn unanswered(&self, id: u64) -> bool {
        let asking = self.lock();
        asking.shown < id && asking.prompt.as_ref().is_some_and(|prompt| prompt.id == id && !prompt.working)
    }

    pub fn stay(&self) {
        let mut asking = self.lock();
        if asking.prompt.as_ref().is_some_and(|prompt| !prompt.working) {
            asking.prompt = None;
        }
    }

    fn begin_work(&self) -> bool {
        let mut asking = self.lock();
        let Some(prompt) = asking.prompt.as_mut().filter(|prompt| !prompt.working) else { return false };
        prompt.working = true;
        true
    }

    fn plan(&self, actions: &[Action]) -> Option<QuitPrompt> {
        let mut asking = self.lock();
        let prompt = asking.prompt.as_mut()?;
        prompt.steps = steps(actions);
        Some(prompt.clone())
    }

    fn step(&self, index: usize, state: StepState, note: Option<String>) -> Option<QuitPrompt> {
        let mut asking = self.lock();
        let prompt = asking.prompt.as_mut()?;
        let step = prompt.steps.get_mut(index)?;
        step.state = state;
        step.note = note;
        Some(prompt.clone())
    }

    fn finish_work(&self) -> Option<QuitPrompt> {
        let mut asking = self.lock();
        let prompt = asking.prompt.as_mut()?;
        prompt.working = false;
        Some(prompt.clone())
    }
}

async fn read_facts(automation: &AutomationState) -> Facts {
    let runs = automation.timed.runs();
    let seen = automation.timed.last_seen();
    let switching = automation.pending_mode().map(|pending| pending.mode);
    let attending = matches!(*automation.controller.borrow(), Hold::Clear);
    let read = async { (automation.saved_config().await, automation.status.lock().await.clone()) };
    let (config, status) = timeout(FACTS_WAIT, read).await.ok().unzip();
    let remote = config.as_ref().is_some_and(|config| !config.geyser_esp32_host.is_empty());
    let probing = automation.timed.probing();
    Facts {
        attending,
        automation_on: config.is_some_and(|config| config.enabled && !config.dry_run),
        runs,
        mode: if probing || switching == Some(SBG_OUTPUT) { Some(SBG_OUTPUT) } else { seen.mode },
        charger: seen.charger,
        grid_charging: status
            .as_ref()
            .is_some_and(|status| status.grid_charge.state == GridChargeState::Charging && !status.grid_charge.simulated),
        geyser_on: remote && status.is_some_and(|status| status.loads.geyser.now.kind == NowKind::On),
        probing,
    }
}

#[cfg_attr(target_os = "android", allow(unused_variables))]
fn bring_forward(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app.show();
    #[cfg(not(target_os = "android"))]
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn hold(app: &AppHandle) -> bool {
    let Some(gate) = app.try_state::<QuitGate>() else { return false };
    if !cfg!(feature = "e2e") && app.get_webview_window("main").is_none() {
        return false;
    }
    if gate.working() {
        bring_forward(app);
        return true;
    }
    let Some(automation) = app.try_state::<AutomationState>() else { return false };
    let facts = tauri::async_runtime::block_on(read_facts(&automation));
    let items = unattended(&facts);
    if items.is_empty() {
        return false;
    }
    tracing::info!("quit held: {}", items.join(" "));
    let prompt = gate.ask(items, safe_actions(&facts));
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        bring_forward(&app);
        let id = prompt.id;
        if let Err(error) = app.emit_to("main", ASKED_EVENT, prompt) {
            tracing::warn!("could not ask before quitting: {error}");
        }
        sleep(SHOWN_WAIT).await;
        if app.state::<QuitGate>().unanswered(id) {
            tracing::warn!("the window didn't show the quit question, so the app quits");
            app.exit(0);
        }
    });
    true
}

async fn write_safe(
    port: &dyn SettingPort,
    book: &TimedBook,
    mut pending: Vec<(usize, Setting, u32)>,
    deadline: Instant,
    mut report: impl FnMut(usize, StepState),
) -> Vec<usize> {
    for round in 0..ROUNDS {
        if round > 0 {
            sleep(ROUND_GAP).await;
        }
        let mut left = Vec::new();
        for &(index, setting, value) in &pending {
            report(index, StepState::Working);
            let written = timeout_at(deadline, write_and_read_back(port, setting, value)).await.unwrap_or(false);
            if written {
                book.wrote(setting, value);
                report(index, StepState::Done);
            } else {
                left.push((index, setting, value));
            }
        }
        pending = left;
        if pending.is_empty() || Instant::now() >= deadline {
            break;
        }
    }
    pending
        .into_iter()
        .map(|(index, ..)| {
            report(index, StepState::Failed);
            index
        })
        .collect()
}

/// The load takes minutes to confirm an off, so a press the remote took counts.
async fn geyser_off(app: &AppHandle, deadline: Instant) -> Result<Option<String>, String> {
    let state = app.state::<AutomationState>();
    crate::automation::commands::switch_geyser(state.clone(), None, None).await?;
    loop {
        let job = state.geyser_jobs.snapshot().into_iter().find(|job| job.key == "off");
        let pressed = state.geyser_jobs.awaiting_check().iter().any(|(key, ..)| key == "off");
        let off = state.status().await.loads.geyser.now.kind == NowKind::Off;
        match job {
            Some(job) if job.phase == JobPhase::Done => return Ok(None),
            Some(job) if job.phase == JobPhase::Failed => return Err(job.message),
            _ if pressed => return Ok(Some("Pressed. The load takes a few minutes to show it.".into())),
            Some(job) if job.phase == JobPhase::Note => return if off { Ok(None) } else { Err(job.message) },
            None if off => return Ok(None),
            _ => {}
        }
        if Instant::now() >= deadline {
            return Err("Couldn't confirm that the geyser is off.".into());
        }
        sleep(LOOK_EVERY).await;
    }
}

fn tell(app: &AppHandle, prompt: Option<QuitPrompt>) {
    let Some(prompt) = prompt else { return };
    if let Err(error) = app.emit_to("main", CHANGED_EVENT, prompt) {
        tracing::warn!("could not show the progress before quitting: {error}");
    }
}

#[tauri::command]
pub fn get_quit_prompt(gate: State<'_, QuitGate>) -> Option<QuitPrompt> {
    gate.current()
}

#[tauri::command]
pub fn quit_dialog_shown(gate: State<'_, QuitGate>, id: u64) {
    gate.shown(id);
}

#[tauri::command]
pub fn stay_open(gate: State<'_, QuitGate>) {
    gate.stay();
}

#[tauri::command]
pub fn quit_anyway(app: AppHandle) {
    app.exit(0);
}

fn forget_written_modes(app: &AppHandle, automation: &AutomationState) {
    automation.set_pending_mode(None);
    if let Err(error) = automation.history.save_wanted_mode(None) {
        tracing::warn!("could not forget the mode being switched to: {error}");
    }
    let Some(saved) = crate::storage::load_saved_modes(app) else { return };
    if let Err(error) = crate::storage::save_saved_modes(app, &saved.unwritten()) {
        tracing::warn!("could not forget the modes the app set: {error}");
    }
}

#[tauri::command]
pub async fn make_safe_and_quit(
    app: AppHandle,
    gate: State<'_, QuitGate>,
    automation: State<'_, AutomationState>,
    inverter: State<'_, InverterState>,
) -> Result<Option<QuitPrompt>, String> {
    if !gate.begin_work() {
        return Ok(gate.current());
    }
    let book = automation.timed.clone();
    book.set_quitting(true);
    let actions = safe_actions(&read_facts(&automation).await);
    tell(&app, gate.plan(&actions));
    book.make_safe(chrono::Local::now().naive_local());
    let deadline = Instant::now() + SAFE_WAIT;
    let writes: Vec<(usize, Setting, u32)> = actions
        .iter()
        .enumerate()
        .filter_map(|(index, action)| match *action {
            Action::Write(setting, value) => Some((index, setting, value)),
            Action::GeyserOff => None,
        })
        .collect();
    let client = inverter.solar_client();
    let inverter_part = write_safe(&client, &book, writes, deadline, |index, state| {
        let note = (state == StepState::Failed).then(|| "The inverter didn't confirm it.".to_string());
        tell(&app, gate.step(index, state, note));
    });
    let geyser_part = async {
        let Some(index) = actions.iter().position(|action| *action == Action::GeyserOff) else { return true };
        tell(&app, gate.step(index, StepState::Working, None));
        let ended = timeout_at(deadline, geyser_off(&app, deadline))
            .await
            .unwrap_or_else(|_| Err("Couldn't confirm that the geyser is off.".into()));
        let done = ended.is_ok();
        let (state, note) = match ended {
            Ok(note) => (StepState::Done, note),
            Err(reason) => (StepState::Failed, Some(reason)),
        };
        tell(&app, gate.step(index, state, note));
        done
    };
    let (failed, geyser_done) = tokio::join!(inverter_part, geyser_part);
    if !failed.iter().any(|index| matches!(actions[*index], Action::Write(Setting::OutputMode, _))) {
        forget_written_modes(&app, &automation);
        book.hand_back_on_quit();
    }
    if failed.is_empty() && geyser_done {
        tracing::info!("made safe, quitting");
        automation.wake.notify_one();
        sleep(HAND_BACK_WAIT).await;
        app.exit(0);
    } else {
        tracing::warn!("could not make everything safe before quitting");
        book.set_quitting(false);
        automation.wake.notify_one();
    }
    let prompt = gate.finish_work();
    tell(&app, prompt.clone());
    Ok(prompt)
}

#[cfg(test)]
mod tests;
