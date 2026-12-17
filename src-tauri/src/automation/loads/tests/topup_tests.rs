use super::*;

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
    let command = first.geyser_command.expect("the evening top-up starts at 9:30 PM");
    memory.geyser_sent(&command, at(21, 30), Sent::Pressed);
    step(&mut memory, &evening(at(21, 33), 1100.0, config));
    assert!(memory.detector.running(LoadKind::Geyser).is_some());
    memory
}

fn alerts(notify: &[Notice]) -> usize {
    notify.iter().filter(|notice| notice.importance == Importance::Alert).count()
}

#[test]
fn the_evening_top_up_heats_on_the_grid_at_the_low_level_and_says_when_it_ends() {
    let config = night_config();
    let mut memory = running_app();
    let first = step(&mut memory, &evening(at(21, 30), 300.0, &config));
    assert_eq!(first.geyser_command, Some(GeyserCommand { intent: GeyserIntent::On(800.0), buttons: vec![Button::W800] }));
    assert!(first.notify.iter().all(|notice| notice.importance == Importance::Info));
    memory.geyser_sent(first.geyser_command.as_ref().unwrap(), at(21, 30), Sent::Pressed);
    let running = step(&mut memory, &evening(at(21, 33), 1100.0, &config));
    assert_eq!(running.status.geyser.row.phase, LoadPhase::Running);
    let note = running.status.geyser.row.note.unwrap();
    assert!(note.contains("10:45 PM") && note.contains("thermostat"), "{note}");
    assert_eq!(running.next_at, Some(at(21, 34)));
    assert!(running.geyser_command.is_none());
}

#[test]
fn it_runs_even_when_the_water_got_hot_that_day() {
    let config = night_config();
    let mut memory = running_app();
    memory.geyser_heated_at = Some(at(13, 18));
    memory.last_hot_at = Some(at(13, 18));
    memory.geyser_delivered_wh = 3000.0;
    let result = step(&mut memory, &evening(at(21, 30), 300.0, &config));
    assert_eq!(result.geyser_command.map(|command| command.intent), Some(GeyserIntent::On(800.0)));
}

#[test]
fn it_runs_even_on_a_rainy_burst_day() {
    let config = night_config();
    let mut memory = running_app();
    memory.geyser.burst_day = true;
    let result = step(&mut memory, &evening(at(21, 30), 300.0, &config));
    assert_eq!(result.geyser_command.map(|command| command.intent), Some(GeyserIntent::On(800.0)));
}

#[test]
fn with_the_switch_off_the_night_is_exactly_as_before() {
    let config = night_config();
    let mut off = running_app();
    let mut on = running_app();
    let before = step(&mut off, &LoadsInput { topups: TopUpInput::default(), ..evening(at(21, 30), 300.0, &config) });
    assert!(before.geyser_command.is_none());
    assert!(!off.evening_wants_solar(at(21, 30)));
    assert_eq!(off.geyser.topups, topups::TopUps::default());
    assert_eq!(before.status.geyser.row.phase, LoadPhase::Waiting);
    assert!(before.status.geyser.row.note.as_deref().unwrap().starts_with("Not hot today: it heats on the grid"), "the night rule still decides");
    let with = step(&mut on, &evening(at(21, 30), 300.0, &config));
    assert!(with.geyser_command.is_some());
}

#[test]
fn an_inverter_in_sbg_is_switched_to_solar_before_the_geyser_is_pressed() {
    let config = night_config();
    let mut memory = running_app();
    let sbg = LoadsInput { solar_mode: false, ..evening(at(21, 30), 300.0, &config) };
    let waiting = step(&mut memory, &sbg);
    assert!(waiting.geyser_command.is_none());
    assert!(memory.evening_wants_solar(at(21, 31)), "the runner holds Solar mode for the run");
    assert!(waiting.status.geyser.row.note.as_deref().unwrap().contains("Solar first"));
    let solar = step(&mut memory, &evening(at(21, 32), 300.0, &config));
    assert!(solar.geyser_command.is_some(), "only once the reading shows Solar mode");
}

#[test]
fn the_solar_hold_is_wanted_only_while_the_run_can_happen() {
    let config = night_config();
    let mut memory = running_app();
    step(&mut memory, &evening(at(21, 29), 300.0, &config));
    assert!(!memory.evening_wants_solar(at(21, 29)));
    step(&mut memory, &evening(at(21, 31), 300.0, &config));
    assert!(memory.evening_wants_solar(at(21, 31)));
    assert!(!memory.evening_wants_solar(at(21, 40)), "a stale answer is not trusted");
    let mut down = running_app();
    step(&mut down, &LoadsInput { remote_ready: false, ..evening(at(21, 31), 300.0, &config) });
    assert!(!down.evening_wants_solar(at(21, 31)), "no hold when the ESP32 can't be reached");
}

#[test]
fn a_lost_grid_presses_the_geyser_off_at_once() {
    let config = night_config();
    let mut memory = started(&config);
    let lost = step(&mut memory, &LoadsInput { grid_on: Some(false), ..evening(at(21, 35), 1100.0, &config) });
    let command = lost.geyser_command.expect("off at once, inside the press gap");
    assert_eq!(command, GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] });
    assert!(lost.status.geyser.row.note.as_deref().unwrap().contains("grid is off"));
}

#[test]
fn a_battery_seen_carrying_the_geyser_presses_it_off_at_once() {
    let config = night_config();
    let mut memory = started(&config);
    let carried = step(&mut memory, &LoadsInput { battery_w: Some(-900.0), ..evening(at(21, 35), 1100.0, &config) });
    assert_eq!(carried.geyser_command.map(|command| command.intent), Some(GeyserIntent::Off));
    let mut sbg = started(&config);
    let mode = step(&mut sbg, &LoadsInput { solar_mode: false, ..evening(at(21, 35), 1100.0, &config) });
    assert_eq!(mode.geyser_command.map(|command| command.intent), Some(GeyserIntent::Off));
    let mut settling = started(&config);
    let probe = step(
        &mut settling,
        &LoadsInput { solar_mode: false, topups: TopUpInput { evening: true, mode_settling: true, ..TopUpInput::default() }, ..evening(at(21, 35), 1100.0, &config) },
    );
    assert!(probe.geyser_command.is_none(), "a mode reading that lags a write the app made is not trusted");
}

#[test]
fn a_thermostat_cut_ends_the_run_and_switches_the_elements_off_quietly() {
    let config = night_config();
    let mut memory = started(&config);
    let cut = step(&mut memory, &evening(at(22, 10), 300.0, &config));
    assert!(cut.notify.iter().any(|notice| notice.body.starts_with("Evening top-up done")));
    assert_eq!(alerts(&cut.notify), 0);
    let off = cut.geyser_command.expect("the idle element is switched off");
    assert_eq!(off, GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] });
    assert!(memory.take_quiet_press(), "no battery probe for an element that isn't drawing");
    memory.geyser_sent(&off, at(22, 10), Sent::Pressed);
    let later = step(&mut memory, &evening(at(22, 20), 300.0, &config));
    assert!(later.geyser_command.is_none(), "done for the night: it doesn't start again");
    assert_eq!(memory.geyser.night_done, Some(at(0, 0).date() + Duration::days(1)));
}

#[test]
fn a_smart_load_cut_then_power_back_carries_on_and_ends_on_time() {
    let config = night_config();
    let mut memory = started(&config);
    let cut = step(&mut memory, &LoadsInput { remote_ready: false, ..evening(at(21, 40), 300.0, &config) });
    assert!(cut.geyser_command.is_none());
    assert_eq!(alerts(&cut.notify), 0, "the idle-geyser alert waits while the run is valid");
    assert!(cut.notify.iter().any(|notice| notice.body.contains("lost power")));
    assert!(memory.evening_wants_solar(at(21, 40)), "Solar mode stays held so the geyser resumes on the grid");
    let waiting = step(&mut memory, &LoadsInput { remote_ready: false, ..evening(at(21, 45), 300.0, &config) });
    assert_eq!(alerts(&waiting.notify), 0);
    let back = step(&mut memory, &evening(at(21, 50), 1100.0, &config));
    assert!(back.geyser_command.is_none(), "the run is still valid, so it is left running");
    let late = step(&mut memory, &evening(at(22, 40), 1100.0, &config));
    assert_eq!(late.geyser_command.map(|command| command.intent), Some(GeyserIntent::Off), "less than 10 minutes left after a cut");
}

#[test]
fn power_back_after_the_window_switches_the_resumed_geyser_off() {
    let config = night_config();
    let mut memory = started(&config);
    step(&mut memory, &LoadsInput { remote_ready: false, ..evening(at(21, 40), 300.0, &config) });
    let back = step(&mut memory, &evening(at(23, 10), 1100.0, &config));
    assert_eq!(back.geyser_command.map(|command| command.intent), Some(GeyserIntent::Off));
}

#[test]
fn it_ends_at_a_quarter_to_eleven() {
    let config = night_config();
    let mut memory = started(&config);
    let running = step(&mut memory, &evening(at(22, 44), 1100.0, &config));
    assert!(running.geyser_command.is_none());
    let over = step(&mut memory, &evening(at(22, 45), 1100.0, &config));
    assert_eq!(over.geyser_command.map(|command| command.intent), Some(GeyserIntent::Off));
    let mut fifteen = running_app();
    assert!(step(&mut fifteen, &evening(at(22, 30), 300.0, &config)).geyser_command.is_some(), "15 minutes is enough to start");
    let mut late = running_app();
    let none = step(&mut late, &evening(at(22, 40), 300.0, &config));
    assert!(none.geyser_command.is_none(), "less than ten minutes is too little to start");
    assert_eq!(none.status.geyser.row.phase, LoadPhase::Waiting);
}

#[test]
fn a_user_mode_hold_means_no_run_and_the_note_says_why() {
    let config = night_config();
    let mut memory = running_app();
    let held = step(&mut memory, &LoadsInput { topups: TopUpInput { evening: true, mode_hold: true, ..TopUpInput::default() }, ..evening(at(21, 30), 300.0, &config) });
    assert!(held.geyser_command.is_none());
    assert!(held.status.geyser.row.note.as_deref().unwrap().contains("took over the inverter's mode"));
    let after = step(&mut memory, &evening(at(21, 50), 300.0, &config));
    assert!(after.geyser_command.is_none(), "it stays off for the night once the family took the mode");
    let mut running = started(&config);
    let stop = step(&mut running, &LoadsInput { topups: TopUpInput { evening: true, mode_hold: true, ..TopUpInput::default() }, ..evening(at(21, 40), 1100.0, &config) });
    assert_eq!(stop.geyser_command.map(|command| command.intent), Some(GeyserIntent::Off));
}

#[test]
fn a_dry_run_never_presses_or_holds_the_mode() {
    let config = AutomationConfig { dry_run: true, ..night_config() };
    let mut memory = running_app();
    let result = step(&mut memory, &LoadsInput { remote_ready: false, ..evening(at(21, 30), 300.0, &config) });
    assert!(result.geyser_command.is_none());
    assert!(!memory.evening_wants_solar(at(21, 30)));
}

#[test]
fn without_an_ai_provider_the_evening_run_neither_presses_nor_holds_the_mode() {
    let config = night_config();
    let mut memory = running_app();
    let result = step(&mut memory, &LoadsInput { automatic: false, ..evening(at(21, 30), 300.0, &config) });
    assert!(result.geyser_command.is_none());
    assert!(!memory.evening_wants_solar(at(21, 30)));
}

#[test]
fn not_today_skips_the_evening_top_up() {
    let config = night_config();
    let mut memory = running_app();
    let skipped = step(&mut memory, &LoadsInput { geyser_skip_on: Some(at(21, 30).date()), ..evening(at(21, 30), 300.0, &config) });
    assert!(skipped.geyser_command.is_none());
    assert!(!memory.evening_wants_solar(at(21, 31)));
}

#[test]
fn the_night_rule_and_the_evening_run_do_not_fight() {
    let config = night_config();
    let mut memory = running_app();
    let morning = at(21, 30).date() + Duration::days(1);
    memory.geyser.night_for = Some(morning);
    let first = step(&mut memory, &evening(at(21, 30), 300.0, &config));
    let command = first.geyser_command.expect("the evening run starts instead of waiting for the night rule");
    assert_eq!(first.status.geyser.row.phase, LoadPhase::Ready);
    memory.geyser_sent(&command, at(21, 30), Sent::Pressed);
    let running = step(&mut memory, &evening(at(21, 33), 1100.0, &config));
    assert_eq!(running.status.geyser.row.phase, LoadPhase::Running);
    assert!(running.geyser_command.is_none(), "the night rule's 'off until its start' does not switch the run off");
    let cut = step(&mut memory, &evening(at(22, 0), 300.0, &config));
    assert!(cut.geyser_command.is_some());
    assert_eq!(memory.geyser.night_done, Some(morning), "the heat counts for the night rule, so it doesn't heat again before morning");
}

#[test]
fn an_unsure_level_is_resolved_with_the_night_battery_check_before_anything_else() {
    let config = night_config();
    let mut memory = running_app();
    memory.elements.unsure = true;
    memory.geyser.unknown = true;
    let probe = TopUpInput { evening: true, night_probe: true, ..TopUpInput::default() };
    let first = step(&mut memory, &LoadsInput { topups: probe, ..evening(at(21, 30), 300.0, &config) });
    assert_eq!(first.geyser_command, Some(GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] }), "one element, read on the battery");
    assert!(memory.take_resolving_press());
    memory.geyser_sent(first.geyser_command.as_ref().unwrap(), at(21, 30), Sent::Pressed);
    let command = first.geyser_command.unwrap();
    let (undo, _) = memory.geyser_battery_checked(&command, BatteryCheck { before_w: 400.0, after_w: 1200.0 }, false, at(21, 31), &config);
    let undo = undo.expect("a rise means the press switched an element on, so it is pressed again");
    assert_eq!(undo, GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] });
    memory.geyser_sent(&undo, at(21, 31), Sent::Pressed);
    memory.geyser_battery_checked(&undo, BatteryCheck { before_w: 1200.0, after_w: 400.0 }, true, at(21, 32), &config);
    assert_eq!(memory.elements.selected, Some((false, false)));
    let wait = step(&mut memory, &LoadsInput { topups: probe, ..evening(at(21, 33), 300.0, &config) });
    assert!(wait.geyser_command.is_none(), "5 minutes between presses");
    let second = step(&mut memory, &LoadsInput { topups: probe, ..evening(at(21, 36), 300.0, &config) });
    assert_eq!(second.geyser_command.as_ref().map(|command| command.buttons.clone()), Some(vec![Button::W1200]), "{:?} {:?}", second.notify.iter().map(|n| &n.body).collect::<Vec<_>>(), memory.geyser.resolve);
    assert!(!memory.geyser.unknown || memory.geyser.resolve.is_some());
}

#[test]
fn an_unknown_level_that_cannot_be_measured_raises_one_alert_and_never_toggles_blindly() {
    let config = night_config();
    let mut memory = running_app();
    memory.geyser.unknown = true;
    memory.elements.unsure = true;
    let blind = LoadsInput { topups: TopUpInput { evening: true, night_probe: false, ..TopUpInput::default() }, ..evening(at(19, 0), 300.0, &config) };
    let first = step(&mut memory, &blind);
    assert!(first.geyser_command.is_none());
    assert_eq!(alerts(&first.notify), 1);
    assert!(first.notify.iter().any(|notice| notice.body.contains("panel")));
    let again = step(&mut memory, &LoadsInput { now: at(19, 10), ..blind });
    assert!(again.geyser_command.is_none());
    assert_eq!(alerts(&again.notify), 0, "the same night is told once");
    let unmeasurable = {
        let mut memory = running_app();
        memory.geyser.unknown = true;
        memory.elements.unsure = true;
        step(&mut memory, &evening(at(19, 0), 300.0, &config));
        memory.resolve_unmeasurable(at(19, 0)).to_string()
    };
    assert!(unmeasurable.contains("tap Change"));
}

#[test]
fn an_unsure_level_waits_the_evening_run_until_it_is_known() {
    let config = night_config();
    let mut memory = running_app();
    memory.elements.unsure = true;
    let waiting = step(&mut memory, &evening(at(21, 30), 300.0, &config));
    assert_eq!(waiting.status.geyser.row.phase, LoadPhase::Waiting);
    assert!(waiting.geyser_command.as_ref().is_none_or(|command| command.intent == GeyserIntent::Off), "nothing is switched on while the level is unsure");
}

fn hot_day(config: &AutomationConfig, sun: &Forecast) -> LoadsMemory {
    let mut memory = running_app();
    step(&mut memory, &auto_input(at(11, 30), 300.0, sun, config));
    memory.geyser_heated_at = Some(at(11, 33));
    memory.geyser_delivered_wh = 2700.0;
    memory.geyser.reheated_at = Some(at(13, 45));
    memory
}

fn sun_config() -> AutomationConfig {
    AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() }
}

fn late_sun<'a>(now: NaiveDateTime, load: f64, sun: &'a Forecast, config: &'a AutomationConfig) -> LoadsInput<'a> {
    let mut late = auto_input(now, load, sun, config);
    late.topups = TopUpInput { sun: true, ..TopUpInput::default() };
    late
}

#[test]
fn the_late_sun_top_up_runs_after_the_first_reheat() {
    let config = sun_config();
    let sun = sunny(800.0);
    let mut memory = hot_day(&config, &sun);
    let before = step(&mut memory, &late_sun(at(15, 10), 320.0, &sun, &config));
    assert!(before.geyser_command.is_none(), "not before 3:15 PM");
    let on = step(&mut memory, &late_sun(at(15, 20), 320.0, &sun, &config));
    let command = on.geyser_command.clone().unwrap_or_else(|| panic!("{}", on.log.as_ref().unwrap()));
    assert_eq!(command.intent, GeyserIntent::On(800.0));
    assert!(on.notify.iter().all(|notice| notice.importance == Importance::Info));
    memory.geyser_sent(&command, at(15, 20), Sent::Pressed);
    let running = step(&mut memory, &late_sun(at(15, 24), 1120.0, &sun, &config));
    assert_eq!(running.status.geyser.row.phase, LoadPhase::Running);
    assert!(running.status.geyser.row.note.as_deref().unwrap().contains("4:45 PM"));
    let still = step(&mut memory, &late_sun(at(15, 40), 1125.0, &sun, &config));
    assert!(still.geyser_command.is_none());
}

#[test]
fn the_late_sun_top_up_is_off_without_its_switch() {
    let config = sun_config();
    let sun = sunny(800.0);
    let mut memory = hot_day(&config, &sun);
    let result = step(&mut memory, &auto_input(at(15, 20), 320.0, &sun, &config));
    assert!(result.geyser_command.is_none());
    assert_eq!(result.status.geyser.row.phase, LoadPhase::Done);
    assert!(!result.status.geyser.row.note.as_deref().unwrap().contains("From 3:15 PM"));
}

#[test]
fn the_late_sun_top_up_waits_on_weak_sun() {
    let config = sun_config();
    let weak = sunny(150.0);
    let mut memory = hot_day(&config, &weak);
    let result = step(&mut memory, &late_sun(at(15, 20), 320.0, &weak, &config));
    assert!(result.geyser_command.is_none(), "{:?}", result.geyser_command);
}

#[test]
fn the_late_sun_top_up_needs_a_full_battery() {
    let config = sun_config();
    let sun = sunny(800.0);
    let mut memory = hot_day(&config, &sun);
    let mut half = late_sun(at(15, 20), 320.0, &sun, &config);
    half.soc = Some(60.0);
    half.charge_a = Some(5.0);
    assert!(step(&mut memory, &half).geyser_command.is_none());
}

#[test]
fn the_late_sun_top_up_stops_when_the_sun_fades_and_does_not_flap() {
    let config = sun_config();
    let sun = sunny(800.0);
    let dim = sunny(80.0);
    let mut memory = hot_day(&config, &sun);
    let on = step(&mut memory, &late_sun(at(15, 20), 320.0, &sun, &config)).geyser_command.unwrap();
    memory.geyser_sent(&on, at(15, 20), Sent::Pressed);
    step(&mut memory, &late_sun(at(15, 24), 1120.0, &sun, &config));
    let first_weak = step(&mut memory, &late_sun(at(15, 40), 1120.0, &dim, &config));
    assert!(first_weak.geyser_command.is_none(), "one weak reading is not a trend");
    let stop = step(&mut memory, &late_sun(at(15, 44), 1120.0, &dim, &config));
    assert_eq!(stop.geyser_command.as_ref().map(|command| command.intent), Some(GeyserIntent::Off), "{:?}", stop.status.geyser.row.note);
    memory.geyser_sent(stop.geyser_command.as_ref().unwrap(), at(15, 44), Sent::Pressed);
    step(&mut memory, &late_sun(at(15, 50), 320.0, &dim, &config));
    for (hour, minute) in [(16, 0), (16, 10), (16, 20)] {
        let again = step(&mut memory, &late_sun(at(hour, minute), 320.0, &sun, &config));
        assert!(again.geyser_command.is_none(), "no restart once it has stopped for the day");
    }
}

#[test]
fn the_late_sun_top_up_ends_at_the_window_end_and_when_the_thermostat_cuts_out() {
    let config = sun_config();
    let sun = sunny(800.0);
    let mut memory = hot_day(&config, &sun);
    let on = step(&mut memory, &late_sun(at(15, 20), 320.0, &sun, &config)).geyser_command.unwrap();
    memory.geyser_sent(&on, at(15, 20), Sent::Pressed);
    step(&mut memory, &late_sun(at(15, 24), 1120.0, &sun, &config));
    let cut = step(&mut memory, &late_sun(at(15, 50), 320.0, &sun, &config));
    assert!(cut.notify.iter().any(|notice| notice.body.starts_with("Late top-up done")));
    let off = cut.geyser_command.expect("the idle element goes off");
    assert_eq!(off.intent, GeyserIntent::Off);
    memory.geyser_sent(&off, at(15, 50), Sent::Pressed);
    assert!(step(&mut memory, &late_sun(at(16, 10), 320.0, &sun, &config)).geyser_command.is_none());

    let mut window = hot_day(&config, &sun);
    let on = step(&mut window, &late_sun(at(15, 20), 320.0, &sun, &config)).geyser_command.unwrap();
    window.geyser_sent(&on, at(15, 20), Sent::Pressed);
    step(&mut window, &late_sun(at(15, 24), 1120.0, &sun, &config));
    let end = step(&mut window, &late_sun(at(16, 46), 1120.0, &sun, &config));
    assert_eq!(end.geyser_command.map(|command| command.intent), Some(GeyserIntent::Off));
}

#[test]
fn the_late_sun_top_up_leaves_a_geyser_already_running_at_a_quarter_past_three() {
    let config = sun_config();
    let sun = sunny(800.0);
    let mut memory = hot_day(&config, &sun);
    memory.detector.running.insert(LoadKind::Geyser, Running { watts: 800.0, since: at(15, 5) });
    let mut running = step(&mut memory, &late_sun(at(15, 16), 1120.0, &sun, &config));
    assert!(running.geyser_command.is_none());
    memory.detector.running.remove(&LoadKind::Geyser);
    running = step(&mut memory, &late_sun(at(15, 40), 320.0, &sun, &config));
    assert!(running.geyser_command.is_none(), "it declined for the day");
}

#[test]
fn not_today_skips_the_late_sun_top_up() {
    let config = sun_config();
    let sun = sunny(800.0);
    let mut memory = hot_day(&config, &sun);
    let skipped = step(&mut memory, &LoadsInput { geyser_skip_on: Some(at(15, 20).date()), ..late_sun(at(15, 20), 320.0, &sun, &config) });
    assert!(skipped.geyser_command.is_none());
}

#[test]
fn the_top_up_settings_default_on_fresh_installs_and_off_for_existing_ones() {
    assert_eq!(GeyserTopups::first_run(false), GeyserTopups { sun: true, evening: false });
    assert_eq!(GeyserTopups::first_run(true), GeyserTopups { sun: false, evening: false });
}

#[test]
fn the_saved_day_keeps_the_top_up_state_across_a_restart() {
    let config = night_config();
    let memory = started(&config);
    let saved = memory.saved_day(at(21, 40)).unwrap();
    let json = serde_json::to_value(&saved).unwrap();
    let back: SavedDay = serde_json::from_value(json).unwrap();
    let mut restored = LoadsMemory::default();
    assert!(restored.restore_day(back, at(21, 45)));
    assert_eq!(restored.geyser.topups, memory.geyser.topups);
    let old: SavedDay = serde_json::from_value(serde_json::json!({ "day": at(21, 40).date(), "at": at(21, 40) })).unwrap();
    assert!(LoadsMemory::default().restore_day(old, at(21, 45)), "a day saved before the top-ups existed still reads");
}

#[test]
fn an_unknown_grid_reading_waits_and_says_so() {
    let config = night_config();
    let mut memory = running_app();
    let unknown = step(&mut memory, &LoadsInput { grid_on: None, ..evening(at(21, 30), 300.0, &config) });
    assert!(unknown.geyser_command.is_none());
    assert_eq!(unknown.status.geyser.row.phase, LoadPhase::Waiting);
    assert!(unknown.status.geyser.row.note.as_deref().unwrap().contains("can't read whether the grid is on"));
    let known = step(&mut memory, &evening(at(21, 31), 300.0, &config));
    assert_eq!(known.geyser_command.map(|command| command.intent), Some(GeyserIntent::On(800.0)), "starts the moment the grid is known to be on");
}

#[test]
fn one_missed_grid_reading_does_not_press_a_running_geyser_off() {
    let config = night_config();
    let mut memory = started(&config);
    let missed = step(&mut memory, &LoadsInput { grid_on: None, ..evening(at(21, 35), 1100.0, &config) });
    assert!(missed.geyser_command.is_none());
    assert_eq!(missed.status.geyser.row.phase, LoadPhase::Running);
    let back = step(&mut memory, &evening(at(21, 36), 1100.0, &config));
    assert!(back.geyser_command.is_none());
    let again = step(&mut memory, &LoadsInput { grid_on: None, ..evening(at(21, 41), 1100.0, &config) });
    assert!(again.geyser_command.is_none(), "the missing-reading clock started over");
    let still = step(&mut memory, &LoadsInput { grid_on: None, ..evening(at(21, 45), 1100.0, &config) });
    assert!(still.geyser_command.is_none(), "four minutes is not five");
}

#[test]
fn five_minutes_without_a_grid_reading_presses_a_running_geyser_off() {
    let config = night_config();
    let mut memory = started(&config);
    for minute in [35, 37, 39] {
        let waiting = step(&mut memory, &LoadsInput { grid_on: None, ..evening(at(21, minute), 1100.0, &config) });
        assert!(waiting.geyser_command.is_none(), "{minute}");
    }
    let off = step(&mut memory, &LoadsInput { grid_on: None, ..evening(at(21, 40), 1100.0, &config) });
    assert_eq!(off.geyser_command, Some(GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] }));
    assert!(off.status.geyser.row.note.as_deref().unwrap().contains("can't be read"));
    assert_eq!(alerts(&off.notify), 0);
}

#[test]
fn a_cut_run_is_not_called_done_on_an_unknown_grid() {
    let config = night_config();
    let mut unknown = started(&config);
    step(&mut unknown, &LoadsInput { remote_ready: false, ..evening(at(21, 40), 300.0, &config) });
    step(&mut unknown, &LoadsInput { grid_on: None, ..evening(at(21, 45), 300.0, &config) });
    step(&mut unknown, &LoadsInput { grid_on: None, ..evening(at(21, 49), 300.0, &config) });
    assert!(!unknown.geyser.topups.evening.done, "power back is only taken from a grid known to be on");
    let mut known = started(&config);
    step(&mut known, &LoadsInput { remote_ready: false, ..evening(at(21, 40), 300.0, &config) });
    step(&mut known, &evening(at(21, 45), 300.0, &config));
    step(&mut known, &evening(at(21, 49), 300.0, &config));
    assert!(known.geyser.topups.evening.done);
}
