use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::{NaiveDate, NaiveDateTime};
use futures_util::future::BoxFuture;

use super::*;
use crate::automation::timed::{StartFacts, TimedRequest};

struct Port {
    refuse: Option<Setting>,
    fail_first: AtomicUsize,
}

impl SettingPort for Port {
    fn write_setting(&self, setting: Setting, value: u32) -> BoxFuture<'_, Result<Option<u32>, String>> {
        let failing = self.fail_first.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1)).is_ok();
        let result = if failing || self.refuse == Some(setting) { Err("offline".into()) } else { Ok(Some(value)) };
        Box::pin(async move { result })
    }
}

fn now() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 26).unwrap().and_hms_opt(21, 0, 0).unwrap()
}

fn book_with(control: Control, value: &str) -> TimedBook {
    let book = TimedBook::default();
    let request = TimedRequest { control, value: value.into(), minutes: Some(60), soc: None };
    book.start(&request, &StartFacts { now: now(), has_battery: true, soc: Some(60.0), min_soc: 20.0 }).unwrap();
    for mut run in book.runs() {
        run.phase = RunPhase::Running;
        run.wrote = true;
        run.before = Some(match control {
            Control::SmartLoad => 0,
            _ => SBG_OUTPUT,
        });
        book.commit(&run);
    }
    book
}

fn at_home() -> Facts {
    Facts { attending: true, automation_on: true, mode: Some(SOLAR_OUTPUT), charger: Some(CHARGER_SOLAR), ..Facts::default() }
}

#[test]
fn nothing_on_means_no_question() {
    assert!(unattended(&at_home()).is_empty());
    assert!(unattended(&Facts::default()).is_empty());
    let sbg_by_choice = Facts { automation_on: false, mode: Some(SBG_OUTPUT), ..at_home() };
    assert!(unattended(&sbg_by_choice).is_empty());
}

#[test]
fn each_thing_left_on_is_named_and_has_its_step() {
    let facts = Facts { mode: Some(SBG_OUTPUT), charger: Some(CHARGER_UTILITY), geyser_on: true, ..at_home() };
    assert_eq!(unattended(&facts).len(), 3);
    assert_eq!(
        safe_actions(&facts),
        vec![Action::Write(Setting::ChargerPriority, 0), Action::Write(Setting::OutputMode, 0), Action::GeyserOff]
    );
}

#[test]
fn another_solar_hub_in_charge_leaves_only_this_apps_timers() {
    let facts = Facts { attending: false, mode: Some(SBG_OUTPUT), charger: Some(CHARGER_UTILITY), geyser_on: true, ..at_home() };
    assert!(unattended(&facts).is_empty());

    let runs = book_with(Control::SmartLoad, "on").runs();
    let timed = Facts { runs, ..facts };
    assert_eq!(unattended(&timed), vec!["Smart load is on on a timer."]);
    assert_eq!(safe_actions(&timed), vec![Action::Write(Setting::SmartLoad, 0)]);
}

#[test]
fn a_held_mode_is_named_once() {
    let runs = book_with(Control::OutputMode, "1").runs();
    let facts = Facts { runs, mode: Some(SBG_OUTPUT), ..at_home() };
    assert_eq!(unattended(&facts), vec!["SBG mode is being held on a timer."]);
    assert_eq!(safe_actions(&facts), vec![Action::Write(Setting::OutputMode, 0)]);
}

#[test]
fn a_question_nobody_is_shown_goes_unanswered_and_a_newer_one_replaces_it() {
    let gate = QuitGate::default();
    let first = gate.ask(vec!["The geyser is on.".into()], vec![Action::GeyserOff]);
    assert!(gate.unanswered(first.id));
    gate.shown(first.id);
    assert!(!gate.unanswered(first.id));

    let second = gate.ask(first.items.clone(), vec![Action::GeyserOff]);
    assert!(!gate.unanswered(first.id));
    assert!(gate.unanswered(second.id));
    gate.stay();
    assert!(!gate.unanswered(second.id));
    assert!(gate.current().is_none());
}

#[test]
fn working_holds_the_question_until_it_is_done() {
    let gate = QuitGate::default();
    let prompt = gate.ask(Vec::new(), vec![Action::GeyserOff]);
    assert!(gate.begin_work());
    assert!(!gate.begin_work());
    gate.stay();
    assert!(gate.working());
    assert!(!gate.unanswered(prompt.id));
    assert_eq!(gate.plan(&[Action::Write(Setting::OutputMode, 0), Action::GeyserOff]).unwrap().steps.len(), 2);
    let failed = gate.step(0, StepState::Failed, Some("no answer".into())).unwrap();
    assert_eq!(failed.steps[0].state, StepState::Failed);
    assert!(!gate.finish_work().unwrap().working);
}

async fn write(port: Port, book: &TimedBook) -> (Vec<usize>, Vec<(usize, StepState)>) {
    let mut states = Vec::new();
    let writes = vec![(0, Setting::ChargerPriority, 0), (1, Setting::OutputMode, 0)];
    let deadline = Instant::now() + SAFE_WAIT;
    let failed = write_safe(&port, book, writes, deadline, |index, state| states.push((index, state))).await;
    (failed, states)
}

#[tokio::test(start_paused = true)]
async fn verified_writes_end_the_timers() {
    let book = book_with(Control::GridCharge, "1");
    book.set_quitting(true);
    book.make_safe(now());
    let (failed, states) = write(Port { refuse: None, fail_first: AtomicUsize::new(1) }, &book).await;
    assert!(failed.is_empty());
    assert_eq!(states.last(), Some(&(0, StepState::Done)));
    assert!(!book.active());
}

#[tokio::test(start_paused = true)]
async fn a_setting_that_never_takes_is_reported_and_stays_to_be_ended() {
    let book = book_with(Control::GridCharge, "1");
    book.make_safe(now());
    let (failed, states) = write(Port { refuse: Some(Setting::ChargerPriority), fail_first: AtomicUsize::new(0) }, &book).await;
    assert_eq!(failed, vec![0]);
    assert_eq!(states.last(), Some(&(0, StepState::Failed)));
    assert!(book.holds_charger());
    assert_eq!(book.runs()[0].writes, vec![(Setting::ChargerPriority, 0)]);
}

#[test]
fn making_safe_never_puts_an_earlier_sbg_back() {
    let book = book_with(Control::OutputMode, "0");
    book.make_safe(now());
    assert_eq!(book.runs()[0].writes, vec![(Setting::OutputMode, 0)]);
}

#[tokio::test]
async fn a_geyser_check_counts_as_sbg_when_quitting() {
    let dir = std::env::temp_dir().join(format!("solar-hub-quit-{}", uuid::Uuid::new_v4()));
    let state = AutomationState::new(Default::default(), crate::automation::history::HistoryStore::new(dir.clone()), Default::default());
    state.timed.saw(Some(SOLAR_OUTPUT), None);
    state.timed.set_probing(true);
    let facts = read_facts(&state).await;
    assert_eq!(unattended(&facts).len(), 1);
    assert_eq!(safe_actions(&facts), vec![Action::Write(Setting::OutputMode, SOLAR_OUTPUT)]);
    let _ = std::fs::remove_dir_all(dir);
}
