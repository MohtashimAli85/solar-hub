use super::*;

fn off(sent: &str) -> Option<GeyserRequest> {
    let _ = sent;
    Some(GeyserRequest::Switch(GeyserIntent::Off))
}

fn calm(replay: &mut Replay, now: NaiveDateTime, load: f64, request: Option<GeyserRequest>) -> LoadsStep {
    replay.tick_with(now, load, request, |input| input.geyser_skip_on = Some(input.now.date()))
}

fn calm_run(replay: &mut Replay, readings: &[(u32, u32, u32, f64)]) {
    for (hour, minute, second, load) in readings {
        calm(replay, clock(*hour, *minute, *second), *load, None);
    }
}

fn calm_edit(replay: &mut Replay, now: NaiveDateTime, load: f64, edits: &'static [LoadEdit]) -> LoadsStep {
    replay.tick_with(now, load, None, |input| {
        input.geyser_skip_on = Some(input.now.date());
        input.edits = edits;
    })
}

fn cooking_replay(before: f64) -> Replay {
    let mut replay = Replay::at_800(clock(14, 37, 0));
    replay.memory.hotplate.running = Some(HotplateRun { since: clock(14, 37, 0), base_w: 140.0, believed_at: clock(14, 37, 0), confirmed: true });
    replay.run(&[(14, 55, 0, before), (15, 1, 0, before + 3.0), (15, 5, 20, before)]);
    replay
}

fn pick(watts: f64) -> &'static [LoadEdit] {
    leak(vec![LoadEdit { load: LoadKind::Hotplate, state: EditState::On, watts: Some(watts), kwh: None, soc: None }])
}

fn pressed_buttons(replay: &Replay) -> usize {
    replay.commands.len()
}

#[test]
fn a_clear_fall_a_minute_after_the_off_press_settles_it_even_with_a_hotplate_on() {
    for before in [1709.0, 1628.0] {
        let mut replay = cooking_replay(before);
        let press = calm(&mut replay, clock(15, 7, 57), before + 2.0, off("15:07:57"));
        assert_eq!(press.geyser_command.as_ref().map(|command| command.buttons.clone()), Some(vec![Button::W800]));
        assert_eq!(replay.check(), Some(CheckState::Checking));
        calm(&mut replay, clock(15, 9, 0), 1005.0, None);
        assert_eq!(replay.check(), Some(CheckState::Confirmed), "before {before}: the fall of about the 800 W element settles the Off");
        assert_eq!(replay.running(), None);
        assert_eq!(replay.memory.elements.selected, Some((false, false)));
        assert!(replay.memory.geyser.pending.is_none());
        assert!(!replay.memory.elements.unsure);
        assert_eq!(pressed_buttons(&replay), 1);
    }
}

#[test]
fn a_fall_that_is_not_the_size_of_the_pressed_element_does_not_settle_an_off() {
    let mut replay = cooking_replay(1709.0);
    calm(&mut replay, clock(15, 7, 57), 1711.0, off("x"));
    calm(&mut replay, clock(15, 9, 0), 1400.0, None);
    assert_eq!(replay.check(), Some(CheckState::Checking), "a -309 W step is not an 800 W element going off");
    assert_eq!(replay.running(), Some(800.0));
}

#[test]
fn tapping_off_or_the_element_while_the_off_is_unsettled_sends_nothing_and_says_so() {
    let mut replay = cooking_replay(1709.0);
    calm(&mut replay, clock(15, 7, 57), 1711.0, off("x"));
    let before = replay.commands.len();
    let again = calm(&mut replay, clock(15, 8, 30), 1711.0, off("x"));
    assert!(again.geyser_command.is_none());
    assert!(
        again.notify.iter().any(|notice| notice.body == "Already switching it off (pressed at 3:07 PM). Waiting for the next inverter reading."),
        "{:?}",
        again.notify
    );
    let element = calm(&mut replay, clock(15, 11, 2).min(clock(15, 8, 50)), 1711.0, Some(GeyserRequest::Toggle(Button::W800)));
    assert!(element.geyser_command.is_none());
    assert!(element.notify.iter().any(|notice| notice.body.starts_with("Already switching it off")), "{:?}", element.notify);
    assert_eq!(replay.commands.len(), before, "one press only");
    assert_eq!(replay.check(), Some(CheckState::Checking));
}

#[test]
fn an_opposite_tap_goes_through_worked_out_from_where_the_pending_press_is_heading() {
    let mut replay = cooking_replay(1709.0);
    calm(&mut replay, clock(15, 7, 57), 1711.0, off("x"));
    let on = calm(&mut replay, clock(15, 8, 30), 1711.0, Some(GeyserRequest::Switch(GeyserIntent::On(800.0))));
    assert_eq!(on.geyser_command, Some(GeyserCommand { intent: GeyserIntent::On(800.0), buttons: vec![Button::W800] }), "from off, 800 W is one press of the 800 button");
    assert_eq!(replay.memory.geyser.pending.map(|(intent, _, _)| intent), Some(GeyserIntent::On(800.0)));

    let mut by_element = Replay::at_800(clock(14, 37, 0));
    by_element.run(&[(14, 55, 0, 1109.0), (15, 1, 0, 1111.0), (15, 5, 20, 1109.0)]);
    calm(&mut by_element, clock(15, 7, 57), 1711.0, off("x"));
    let element = calm(&mut by_element, clock(15, 8, 30), 1711.0, Some(GeyserRequest::Toggle(Button::W1200)));
    assert_eq!(element.geyser_command, Some(GeyserCommand { intent: GeyserIntent::On(1200.0), buttons: vec![Button::W1200] }), "the geyser is heading for off, so 1200 W is an On");
}

#[test]
fn an_on_press_unsettled_blocks_the_same_direction_tap_only() {
    let mut replay = Replay::at_800(clock(11, 0, 0));
    replay.memory.detector.running.clear();
    replay.memory.elements.set((false, false), clock(11, 0, 0), "off".into());
    calm_run(&mut replay, &[(11, 1, 0, 300.0), (11, 2, 0, 301.0)]);
    let on = calm(&mut replay, clock(11, 3, 0), 301.0, Some(GeyserRequest::Switch(GeyserIntent::On(800.0))));
    assert!(on.geyser_command.is_some(), "{:?}", on.notify);
    let same = calm(&mut replay, clock(11, 3, 40), 301.0, Some(GeyserRequest::Toggle(Button::W800)));
    assert!(same.geyser_command.is_none());
    assert!(same.notify.iter().any(|notice| notice.body.starts_with("Already switching it on (pressed at 11:03 AM)")), "{:?}", same.notify);
    let add = calm(&mut replay, clock(11, 3, 50), 301.0, Some(GeyserRequest::Toggle(Button::W1200)));
    assert_eq!(add.geyser_command, Some(GeyserCommand { intent: GeyserIntent::On(2000.0), buttons: vec![Button::W1200] }));
}

fn after_a_muddy_reading(before: f64) -> Replay {
    let mut replay = cooking_replay(before);
    calm(&mut replay, clock(15, 7, 57), before + 2.0, off("x"));
    calm(&mut replay, clock(15, 9, 57), before - 309.0, None);
    assert_eq!(replay.check(), Some(CheckState::Checking), "a -311 W step is not an 800 W element going off");
    replay
}

#[test]
fn an_off_or_element_tap_after_a_muddy_reading_still_sends_nothing_and_says_so() {
    let mut replay = after_a_muddy_reading(1709.0);
    let before = replay.commands.len();
    let again = calm(&mut replay, clock(15, 10, 10), 1400.0, off("x"));
    assert!(again.geyser_command.is_none());
    assert!(
        again.notify.iter().any(|notice| notice.body == "Already switching it off (pressed at 3:07 PM). Waiting for the next inverter reading."),
        "{:?}",
        again.notify
    );
    let element = calm(&mut replay, clock(15, 10, 20), 1400.0, Some(GeyserRequest::Toggle(Button::W800)));
    assert!(element.geyser_command.is_none());
    assert!(element.notify.iter().any(|notice| notice.body.starts_with("Already switching it off")), "{:?}", element.notify);
    assert_eq!(replay.commands.len(), before);
    assert_eq!(replay.check(), Some(CheckState::Checking));
}

#[test]
fn an_on_or_element_tap_after_a_muddy_reading_still_says_already_switching_on() {
    let mut replay = Replay::at_800(clock(11, 0, 0));
    replay.memory.detector.running.clear();
    replay.memory.elements.set((false, false), clock(11, 0, 0), "off".into());
    calm_run(&mut replay, &[(11, 1, 0, 300.0), (11, 2, 0, 301.0)]);
    let on = calm(&mut replay, clock(11, 3, 0), 301.0, Some(GeyserRequest::Switch(GeyserIntent::On(800.0))));
    assert!(on.geyser_command.is_some(), "{:?}", on.notify);
    calm(&mut replay, clock(11, 5, 0), 600.0, None);
    assert_eq!(replay.check(), Some(CheckState::Checking));
    let before = replay.commands.len();
    let again = calm(&mut replay, clock(11, 5, 30), 600.0, Some(GeyserRequest::Switch(GeyserIntent::On(800.0))));
    assert!(again.geyser_command.is_none());
    assert!(again.notify.iter().any(|notice| notice.body.starts_with("Already switching it on (pressed at 11:03 AM)")), "{:?}", again.notify);
    let element = calm(&mut replay, clock(11, 5, 40), 600.0, Some(GeyserRequest::Toggle(Button::W800)));
    assert!(element.geyser_command.is_none());
    assert!(element.notify.iter().any(|notice| notice.body.starts_with("Already switching it on")), "{:?}", element.notify);
    assert_eq!(replay.commands.len(), before);
}

#[test]
fn an_opposite_tap_after_a_muddy_reading_still_goes_through_from_the_heading() {
    let mut replay = after_a_muddy_reading(1709.0);
    let on = calm(&mut replay, clock(15, 10, 10), 1400.0, Some(GeyserRequest::Switch(GeyserIntent::On(800.0))));
    assert_eq!(on.geyser_command, Some(GeyserCommand { intent: GeyserIntent::On(800.0), buttons: vec![Button::W800] }));

    let mut by_element = after_a_muddy_reading(1109.0);
    let element = calm(&mut by_element, clock(15, 10, 10), 800.0, Some(GeyserRequest::Toggle(Button::W1200)));
    assert_eq!(element.geyser_command, Some(GeyserCommand { intent: GeyserIntent::On(1200.0), buttons: vec![Button::W1200] }), "{:?}", element.notify);
}

#[test]
fn after_the_ten_minute_deadline_the_unknown_level_rule_lets_the_tap_through() {
    let mut replay = after_a_muddy_reading(1709.0);
    calm(&mut replay, clock(15, 18, 30), 1400.0, None);
    assert_eq!(replay.check(), Some(CheckState::NotConfirmed));
    assert!(replay.memory.geyser.pending.is_none());
    let tap = calm(&mut replay, clock(15, 18, 50), 1400.0, off("x"));
    assert!(tap.geyser_command.is_none(), "on or off can't be promised while the level is unknown");
    assert!(tap.notify.iter().any(|notice| notice.body.contains("say what the geyser is doing")), "{:?}", tap.notify);
    let element = calm(&mut replay, clock(15, 19, 10), 1400.0, Some(GeyserRequest::Toggle(Button::W800)));
    assert!(element.geyser_command.is_some(), "one element's button still goes through: {:?}", element.notify);
}

#[test]
fn only_an_element_button_goes_through_when_the_level_is_unknown_even_after_an_unsettled_press() {
    let mut replay = cooking_replay(1709.0);
    calm(&mut replay, clock(15, 7, 57), 1711.0, off("x"));
    replay.memory.geyser.unknown = true;
    let tap = calm(&mut replay, clock(15, 8, 30), 1711.0, off("x"));
    assert!(tap.geyser_command.is_none(), "{:?}", tap.notify);
    let element = calm(&mut replay, clock(15, 8, 50), 1711.0, Some(GeyserRequest::Toggle(Button::W800)));
    assert!(element.geyser_command.is_some(), "{:?}", element.notify);
}

#[test]
fn the_hotplate_pick_sticks_and_settles_an_unsettled_off() {
    let mut replay = cooking_replay(1709.0);
    calm(&mut replay, clock(15, 7, 57), 1711.0, off("x"));
    let first = calm_edit(&mut replay, clock(15, 11, 9), 1005.0, pick(1000.0));
    assert_eq!(replay.check(), Some(CheckState::Confirmed), "{:?}", first.notify);
    assert_eq!(replay.running(), None, "a 1000 W hotplate in a 1005 W house leaves no room for the geyser");
    assert_eq!(replay.memory.elements.selected, Some((false, false)));
    assert!(replay.memory.geyser.pending.is_none());
    assert_eq!(first.status.hotplate.row.running_w, Some(1000.0));
    for (minute, second, load) in [(11, 20, 1005.0), (11, 40, 1040.0), (12, 10, 1012.0)] {
        let result = calm(&mut replay, clock(15, minute, second), load, None);
        assert_eq!(result.status.hotplate.row.running_w, Some(1000.0), "{minute}:{second} the pick stays");
    }
    let later = calm(&mut replay, clock(15, 14, 0), 1709.0, None);
    assert_ne!(later.status.hotplate.row.running_w, Some(1000.0), "a later reading that really differs releases the pick");
    assert_eq!(replay.commands.len(), 1);
}

#[test]
fn a_pick_that_cannot_be_true_with_the_load_is_kept_and_the_geyser_is_marked_unsure() {
    let mut replay = Replay::at_800(clock(14, 37, 0));
    replay.run(&[(14, 55, 0, 1250.0), (15, 1, 0, 1252.0)]);
    let result = calm_edit(&mut replay, clock(15, 5, 0), 1255.0, pick(1800.0));
    assert!(replay.memory.elements.unsure, "{:?}", result.notify);
    assert_eq!(result.status.hotplate.row.running_w, Some(1800.0));
    assert!(result.status.geyser.elements.as_ref().is_some_and(|elements| elements.unsure));
}

#[test]
fn a_step_that_fits_the_pressed_element_is_the_geyser_and_not_the_water_motor() {
    let mut replay = Replay::at_800(clock(14, 37, 0));
    replay.memory.detector.running.clear();
    replay.memory.elements.set((false, false), clock(14, 37, 0), "off".into());
    calm_run(&mut replay, &[(14, 50, 0, 305.0), (14, 55, 0, 301.0)]);
    calm(&mut replay, clock(14, 57, 0), 303.0, Some(GeyserRequest::Switch(GeyserIntent::On(800.0))));
    calm(&mut replay, clock(14, 59, 20), 1010.0, None);
    assert_eq!(replay.running(), Some(800.0), "+707 W after pressing the 800 button is the geyser");
    assert!(replay.memory.detector.running(LoadKind::Water).is_none());
}

#[test]
fn a_step_the_press_could_not_have_caused_still_goes_to_the_other_loads() {
    let mut replay = Replay::at_800(clock(14, 37, 0));
    replay.memory.detector.running.clear();
    replay.memory.elements.set((false, false), clock(14, 37, 0), "off".into());
    calm_run(&mut replay, &[(14, 50, 0, 305.0), (14, 55, 0, 301.0)]);
    calm(&mut replay, clock(14, 57, 0), 303.0, Some(GeyserRequest::Switch(GeyserIntent::On(800.0))));
    calm(&mut replay, clock(14, 59, 20), 1960.0, None);
    assert!(replay.memory.detector.running(LoadKind::Geyser).is_none_or(|running| running.watts != 800.0 || replay.memory.detector.running(LoadKind::Water).is_some()));
}

#[test]
fn the_whole_17_december_afternoon_ends_with_one_press_and_a_geyser_the_app_knows_is_off() {
    let mut replay = cooking_replay(1709.0);
    calm(&mut replay, clock(15, 7, 57), 1711.0, off("x"));
    let tap = calm(&mut replay, clock(15, 11, 2), 1711.0, Some(GeyserRequest::Toggle(Button::W800)));
    assert!(tap.geyser_command.is_none(), "the user's tap during the check sends nothing");
    calm_edit(&mut replay, clock(15, 11, 9), 1005.0, pick(1000.0));
    assert_eq!(replay.check(), Some(CheckState::Confirmed));
    calm(&mut replay, clock(15, 12, 21), 1709.0, None);
    assert!(replay.memory.detector.running(LoadKind::Geyser).is_none(), "nobody pressed the geyser on: +704 W is not proof it came back {:?}", replay.memory.detector.running);
    calm(&mut replay, clock(15, 15, 16), 994.0, None);
    assert_eq!(replay.commands.len(), 1, "one press only");
    assert_eq!(replay.memory.elements.selected, Some((false, false)));
    assert_eq!(replay.running(), None);
    let belief = replay.memory.lease_belief(clock(15, 15, 20), replay.config);
    assert!(belief.selected.is_empty(), "no lease is armed for an element the app knows is off");
}

#[test]
fn an_off_confirmed_after_the_elements_were_last_seen_never_arms_the_lease() {
    let mut replay = Replay::at_800(clock(14, 37, 0));
    replay.memory.elements.set((true, false), clock(15, 11, 9), "the load shows it drawing about 800 W".into());
    replay.memory.geyser.check = Some(GeyserCheck {
        action: "Off".into(),
        sent_at: clock(15, 7, 57),
        state: CheckState::Confirmed,
        checked_at: Some(clock(15, 15, 20)),
        note: "Confirmed".into(),
    });
    let belief = replay.memory.lease_belief(clock(15, 16, 0), replay.config);
    assert!(belief.selected.is_empty() && !belief.sure);
}

#[test]
fn a_saved_state_with_off_confirmed_after_the_elements_loads_as_off_and_unsure() {
    let mut replay = Replay::at_800(clock(14, 37, 0));
    replay.memory.elements.set((true, false), clock(15, 11, 9), "the load shows it drawing about 800 W".into());
    replay.memory.geyser.check = Some(GeyserCheck {
        action: "Off".into(),
        sent_at: clock(15, 7, 57),
        state: CheckState::Confirmed,
        checked_at: Some(clock(15, 15, 20)),
        note: "Confirmed".into(),
    });
    let saved = serde_json::to_string(&replay.memory.saved_day(clock(15, 20, 0)).unwrap()).unwrap();
    let mut memory = running_app();
    assert!(memory.restore_day(serde_json::from_str(&saved).unwrap(), clock(15, 22, 0)));
    assert_eq!(memory.elements.selected, Some((false, false)));
    assert!(memory.elements.unsure);
    let belief = memory.lease_belief(clock(15, 22, 0), replay.config);
    assert!(belief.selected.is_empty() && !belief.sure);
}

#[test]
fn a_confirmed_off_always_leaves_the_elements_off_even_if_something_re_stamped_them() {
    let mut replay = cooking_replay(1709.0);
    calm(&mut replay, clock(15, 7, 57), 1711.0, off("x"));
    replay.memory.elements.set((true, false), clock(15, 11, 9), "the load shows it drawing about 800 W".into());
    replay.memory.geyser.judge = None;
    calm(&mut replay, clock(15, 15, 16), 994.0, None);
    calm(&mut replay, clock(15, 17, 20), 995.0, None);
    println!("{:?} {:?} {:?}", replay.memory.geyser.pending, replay.memory.geyser.check, replay.memory.detector.running);
    assert_eq!(replay.check(), Some(CheckState::Confirmed));
    assert_eq!(replay.memory.elements.selected, Some((false, false)));
}

#[test]
fn a_fall_with_no_press_after_plenty_of_energy_is_the_thermostat_and_after_little_it_is_unsure() {
    for (delivered, hot) in [(4600.0, true), (400.0, false)] {
        let mut replay = Replay::at_800(clock(14, 37, 0));
        replay.memory.geyser_delivered_wh = delivered;
        calm_run(&mut replay, &[(15, 1, 0, 1100.0), (15, 3, 0, 1102.0), (15, 5, 0, 1101.0)]);
        let result = calm(&mut replay, clock(15, 7, 0), 300.0, None);
        assert_eq!(replay.running(), None, "{delivered}");
        assert_eq!(replay.memory.geyser_heated_at.is_some(), hot, "{delivered}: {:?}", result.notify);
        assert_eq!(replay.memory.elements.unsure, !hot, "{delivered}");
    }
}


#[test]
fn a_hotplate_pick_that_fits_the_load_never_restamps_the_elements_while_a_card_press_is_unsettled() {
    let mut replay = cooking_replay(1709.0);
    calm(&mut replay, clock(15, 7, 57), 1711.0, Some(GeyserRequest::Toggle(Button::W800)));
    assert!(replay.memory.elements.unsure);
    let stamped = replay.memory.elements.at;
    calm_edit(&mut replay, clock(15, 8, 20), 1711.0, pick(600.0));
    assert!(replay.memory.elements.unsure, "the press is still unsettled");
    assert_eq!(replay.memory.elements.at, stamped);
    assert_eq!(replay.check(), Some(CheckState::Checking));
}
