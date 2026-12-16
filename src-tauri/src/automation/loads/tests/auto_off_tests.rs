use super::*;
use crate::geyser::lease::{Action, Fired, Input, Lease, Mask, Outcome};
use crate::geyser::RemoteStatus;

fn night_config() -> AutomationConfig {
    AutomationConfig { enabled: true, dry_run: false, geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() }
}

fn evening(now: NaiveDateTime, load: f64, config: &AutomationConfig) -> LoadsInput<'_> {
    let mut night = input(now, 80.0, 0.0, load, None, config);
    night.daytime = false;
    night.remote_ready = true;
    night.solar_mode = true;
    night.battery_w = Some(20.0);
    night.topups = TopUpInput { evening: true, ..TopUpInput::default() };
    night
}

fn started(config: &AutomationConfig) -> LoadsMemory {
    let mut memory = running_app();
    let first = step(&mut memory, &evening(at(21, 30), 300.0, config));
    memory.geyser_sent(first.geyser_command.as_ref().expect("the evening run starts"), at(21, 30), Sent::Pressed);
    step(&mut memory, &evening(at(21, 33), 1100.0, config));
    memory
}

fn alerts(notify: &[Notice]) -> usize {
    notify.iter().filter(|notice| notice.importance == Importance::Alert).count()
}

fn fired(outcome: Outcome, mask: Mask, minute: u32) -> Fired {
    Fired { outcome, mask, at: at(21, minute), age_known: true }
}

fn board(armed: &str) -> RemoteStatus {
    RemoteStatus { auto_off_supported: true, auto_off_armed: !armed.is_empty(), auto_off_buttons: armed.into(), auto_off_s_left: Some(1100), ..RemoteStatus::default() }
}

fn plan(memory: &LoadsMemory, now: NaiveDateTime, board: &RemoteStatus, config: &AutomationConfig) -> Option<Action> {
    Lease::default()
        .plan(&Input { now, night: true, board: Some(board), belief: memory.lease_belief(now, config), own_pressed: Mask::NONE, evening_run: false })
        .action
}

const LOW: Mask = Mask::of(true, false);

#[test]
fn the_lease_waits_for_the_press_check_and_follows_it() {
    let config = night_config();
    let mut memory = running_app();
    let first = step(&mut memory, &evening(at(21, 30), 300.0, &config));
    memory.geyser_sent(first.geyser_command.as_ref().unwrap(), at(21, 30), Sent::Pressed);
    let pressed = memory.lease_belief(at(21, 30), &config);
    assert!(pressed.sure && pressed.pending && !pressed.confirmed, "{pressed:?}");
    assert_eq!(plan(&memory, at(21, 30), &board(""), &config), None, "not armed on a press nobody has checked");
    step(&mut memory, &evening(at(21, 33), 1100.0, &config));
    let confirmed = memory.lease_belief(at(21, 33), &config);
    assert!(confirmed.sure && confirmed.confirmed && !confirmed.pending && confirmed.drawing, "{confirmed:?}");
    assert_eq!(plan(&memory, at(21, 33), &board(""), &config), Some(Action::Arm { mask: LOW, minutes: 20 }));
}

#[test]
fn a_two_button_press_is_armed_only_after_the_load_confirms_both() {
    let config = night_config();
    let mut memory = running_app();
    step(&mut memory, &evening(at(21, 29), 300.0, &config));
    let both = GeyserCommand { intent: GeyserIntent::On(2000.0), buttons: vec![Button::W800, Button::W1200] };
    memory.geyser_sent(&both, at(21, 30), Sent::Pressed);
    assert_eq!(plan(&memory, at(21, 31), &board("800"), &config), None, "the board kept 800, the press may have added 1200: nothing grows yet");
    assert_eq!(plan(&memory, at(21, 31), &board(""), &config), None);
    step(&mut memory, &evening(at(21, 33), 2300.0, &config));
    let confirmed = memory.lease_belief(at(21, 33), &config);
    assert!(confirmed.confirmed, "{confirmed:?}");
    assert_eq!(plan(&memory, at(21, 33), &board(""), &config), Some(Action::Arm { mask: Mask::of(true, true), minutes: 20 }));
}

#[test]
fn an_unchecked_second_press_adds_nothing_and_an_off_press_takes_its_element_out() {
    let config = night_config();
    let mut memory = started(&config);
    let more = GeyserCommand { intent: GeyserIntent::On(2000.0), buttons: vec![Button::W1200] };
    memory.geyser_sent(&more, at(21, 40), Sent::Pressed);
    assert_eq!(plan(&memory, at(21, 40), &board("800"), &config), None, "800 stays leased, 1200 waits for its check");
    memory.geyser_sent(&GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] }, at(21, 41), Sent::Pressed);
    assert_eq!(plan(&memory, at(21, 41), &board("800"), &config), Some(Action::Cancel), "800 is believed off now and 1200 is not yet checked: nothing stays leased");
}

#[test]
fn the_night_undo_path_never_leaves_a_lease_on_an_element_the_press_switched() {
    let config = night_config();
    let mut memory = running_app();
    memory.elements.unsure = true;
    memory.geyser.unknown = true;
    let probe = TopUpInput { evening: true, night_probe: true, ..TopUpInput::default() };
    let first = step(&mut memory, &LoadsInput { topups: probe, ..evening(at(21, 30), 300.0, &config) });
    let command = first.geyser_command.unwrap();
    memory.geyser_sent(&command, at(21, 30), Sent::Pressed);
    assert_eq!(plan(&memory, at(21, 30), &board("800,1200"), &config), Some(Action::Cancel), "unsure: cancelled");
    let (undo, _) = memory.geyser_battery_checked(&command, BatteryCheck { before_w: 400.0, after_w: 1200.0 }, false, at(21, 31), &config);
    let undo = undo.expect("the press switched an element on, so it is pressed again");
    assert_eq!(plan(&memory, at(21, 31), &board("800"), &config), Some(Action::Cancel));
    memory.geyser_sent(&undo, at(21, 31), Sent::Pressed);
    assert_eq!(plan(&memory, at(21, 31), &board("800"), &config), Some(Action::Cancel));
    memory.geyser_battery_checked(&undo, BatteryCheck { before_w: 1200.0, after_w: 400.0 }, true, at(21, 32), &config);
    let after = memory.lease_belief(at(21, 32), &config);
    assert!(after.selected.is_empty(), "believed off: {after:?}");
    assert_eq!(plan(&memory, at(21, 32), &board("800"), &config), Some(Action::Cancel));
    assert_eq!(plan(&memory, at(21, 32), &board(""), &config), None);
}

#[test]
fn a_press_on_a_battery_that_shows_it_confirms_and_arms() {
    let config = night_config();
    let mut memory = running_app();
    let on = GeyserCommand { intent: GeyserIntent::On(800.0), buttons: vec![Button::W800] };
    memory.geyser_sent(&on, at(21, 30), Sent::Pressed);
    memory.geyser_battery_checked(&on, BatteryCheck { before_w: 400.0, after_w: 1200.0 }, false, at(21, 31), &config);
    assert_eq!(plan(&memory, at(21, 31), &board(""), &config), Some(Action::Arm { mask: LOW, minutes: 20 }));
}

#[test]
fn a_remote_press_the_app_heard_stops_the_lease_growing_until_it_is_checked() {
    let config = night_config();
    let mut memory = started(&config);
    let mut heard = evening(at(21, 40), 1100.0, &config);
    heard.geyser_heard_at = Some(at(21, 39));
    heard.geyser_heard_button = Some(Button::W1200);
    step(&mut memory, &heard);
    let belief = memory.lease_belief(at(21, 40), &config);
    assert!(!belief.confirmed, "{belief:?}");
}

#[test]
fn a_firing_switches_the_believed_elements_off_without_a_hot_mark_or_a_blind_retry() {
    let config = night_config();
    let mut memory = started(&config);
    let notified = step(&mut memory, &LoadsInput { auto_off: Some(fired(Outcome::Pressed, LOW, 40)), ..evening(at(21, 41), 300.0, &config) });
    assert_eq!(memory.elements.selected, Some((false, false)));
    assert!(!memory.elements.unsure);
    let told: Vec<_> = notified.notify.iter().filter(|notice| notice.body.contains("safety timer")).collect();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].importance, Importance::Info);
    assert!(told[0].body.contains("9:40 PM") && told[0].body.contains("800 W"), "{}", told[0].body);
    let bodies: Vec<_> = notified.notify.iter().map(|notice| notice.body.as_str()).collect();
    assert!(bodies.iter().all(|body| !body.starts_with("Evening top-up done") && !body.starts_with("Hot:") && !body.starts_with("Topped up")), "{bodies:?}");
    assert!(memory.last_hot_at.is_none() && !memory.geyser.topups.evening.done && memory.geyser.night_done.is_none());
    assert_eq!(alerts(&notified.notify), 0);
    assert!(memory.geyser.pending.is_none(), "nothing is pressed to undo it");
    assert_eq!(notified.geyser_command.map(|command| command.intent), Some(GeyserIntent::On(800.0)), "the run is still valid, so the normal rules start it again");
}

#[test]
fn a_firing_seen_a_few_minutes_after_the_load_dropped_is_still_not_a_thermostat_cut() {
    let config = night_config();
    let mut memory = started(&config);
    step(&mut memory, &LoadsInput { auto_off: Some(fired(Outcome::Pressed, LOW, 40)), ..evening(at(21, 41), 1100.0, &config) });
    let dropped = step(&mut memory, &evening(at(21, 44), 300.0, &config));
    assert_eq!(memory.elements.selected, Some((false, false)));
    assert!(dropped.notify.iter().all(|notice| !notice.body.starts_with("Evening top-up done")));
    assert!(!memory.geyser.topups.evening.done && memory.last_hot_at.is_none());
}

#[test]
fn a_firing_for_an_element_the_app_thought_was_off_leaves_the_level_unsure() {
    let config = night_config();
    let mut memory = started(&config);
    step(&mut memory, &LoadsInput { auto_off: Some(fired(Outcome::Pressed, Mask::of(false, true), 40)), ..evening(at(21, 41), 300.0, &config) });
    assert!(memory.elements.unsure, "that press may have switched 1200 on");
    assert_eq!(memory.elements.selected, Some((true, false)));
}

#[test]
fn an_interrupted_firing_makes_the_level_unsure_and_the_evening_run_waits_to_resolve_it() {
    let config = night_config();
    let mut memory = started(&config);
    let told = step(&mut memory, &LoadsInput { auto_off: Some(Fired { age_known: false, ..fired(Outcome::Interrupted, LOW, 40) }), ..evening(at(21, 41), 300.0, &config) });
    assert!(memory.elements.unsure);
    assert!(told.notify.iter().any(|notice| notice.importance == Importance::Info && notice.body.contains("restarted")));
    assert!(told.geyser_command.as_ref().is_none_or(|command| command.intent == GeyserIntent::Off), "nothing is switched on while the level is unsure");
    assert_eq!(told.status.geyser.row.phase, LoadPhase::Waiting);
    assert_eq!(plan(&memory, at(21, 41), &board("800"), &config), Some(Action::Cancel));
}
