use super::*;

#[rustfmt::skip]
const DEC30: &[(u32, u32, f64)] = &[
    (11, 28, 1608.0), (11, 32, 2534.0), (11, 35, 1342.0), (11, 39, 1638.0), (11, 43, 2627.0), (11, 46, 1583.0), (11, 57, 1570.0), (12, 3, 1253.0),
    (12, 6, 2363.0), (12, 8, 2175.0), (12, 19, 2147.0), (12, 21, 2308.0), (12, 25, 1679.0), (12, 28, 1893.0), (12, 34, 2010.0), (12, 44, 1915.0),
    (12, 56, 390.0), (13, 7, 982.0), (13, 12, 1589.0), (13, 13, 252.0), (13, 23, 385.0), (13, 28, 540.0), (13, 33, 1702.0), (13, 44, 378.0),
    (13, 55, 325.0), (14, 5, 313.0), (14, 10, 1637.0), (14, 16, 355.0), (14, 26, 343.0), (14, 37, 333.0), (14, 47, 323.0), (14, 57, 332.0),
    (15, 3, 1767.0), (15, 8, 400.0), (15, 18, 415.0), (15, 23, 1748.0), (15, 34, 1706.0), (15, 44, 1712.0), (15, 54, 1668.0), (16, 6, 1602.0),
    (16, 16, 1614.0), (16, 21, 400.0), (16, 23, 1671.0), (16, 28, 396.0), (16, 33, 206.0), (16, 38, 1501.0), (16, 50, 145.0), (16, 56, 1448.0),
    (17, 1, 140.0), (17, 11, 142.0), (17, 21, 141.0), (17, 24, 1396.0), (17, 25, 142.0), (17, 36, 285.0), (17, 46, 223.0), (18, 1, 220.0),
    (18, 11, 211.0), (18, 21, 157.0), (18, 36, 220.0), (18, 46, 231.0), (18, 51, 1392.0), (18, 56, 156.0), (19, 6, 157.0), (19, 16, 158.0),
    (19, 26, 172.0), (19, 37, 595.0), (19, 47, 605.0), (20, 1, 500.0), (20, 6, 311.0), (20, 16, 310.0), (20, 27, 312.0), (20, 32, 1586.0),
    (20, 35, 312.0), (20, 46, 315.0), (20, 57, 350.0), (21, 6, 1540.0), (21, 9, 302.0), (21, 19, 344.0), (21, 29, 1568.0), (21, 32, 351.0),
    (21, 42, 287.0), (21, 53, 315.0), (21, 57, 150.0), (21, 59, 1439.0), (22, 8, 165.0), (22, 13, 1432.0), (22, 14, 134.0), (22, 25, 130.0),
    (22, 36, 1475.0), (22, 38, 142.0), (22, 41, 1475.0), (22, 49, 69.0), (22, 58, 1453.0), (23, 1, 68.0), (23, 11, 75.0), (23, 22, 133.0),
    (23, 32, 1473.0), (23, 34, 127.0), (23, 46, 102.0), (23, 57, 100.0),
];

fn usual(hour: u32) -> Option<f64> {
    let watts = match hour {
        11 => 100.0,
        12 => 159.0,
        13 => 256.0,
        14 => 266.0,
        15 => 191.0,
        16 => 144.0,
        17 => 135.0,
        18 => 131.0,
        19 => 152.0,
        _ => 0.0,
    };
    Some(watts)
}

fn quiet_house(_: u32) -> Option<f64> {
    Some(300.0)
}

fn known() -> &'static [Appliance] {
    leak(vec![
        Appliance { name: "Kettle".into(), watts: 1050.0, minutes: Some(4.0) },
        Appliance { name: "Iron".into(), watts: 700.0, minutes: None },
    ])
}

fn settings() -> &'static AutomationConfig {
    leak(AutomationConfig { enabled: true, water_motor_watts: 750.0, ..rules_config() })
}

fn reading(now: NaiveDateTime, load: f64, config: &'static AutomationConfig) -> LoadsInput<'static> {
    let night = now.date() > at(0, 0).date() || now.hour() >= 17;
    let mut input = day_at(now, if night { 80.0 } else { 95.0 }, if night { 0.0 } else { 1400.0 }, load, leak(sunny(800.0)), config);
    input.daytime = !night;
    input.sunset = at(17, 0);
    input.typical_load = &quiet_house;
    input.appliances = known();
    input
}

fn step_at(memory: &mut LoadsMemory, now: NaiveDateTime, load: f64, config: &'static AutomationConfig) -> LoadsStep {
    step(memory, &reading(now, load, config))
}

fn evening_asks(steps: &[LoadsStep]) -> Vec<String> {
    steps
        .iter()
        .flat_map(|step| step.notify.iter())
        .filter(|notice| notice.importance == Importance::Action && notice.body.starts_with("Is the geyser on?"))
        .map(|notice| notice.body.clone())
        .collect()
}

#[test]
fn the_30_december_day_never_reads_the_running_geyser_as_off_or_hot() {
    let config = settings();
    let mut memory = running_app();
    memory.elements.set((true, false), at(11, 28), "the load shows it drawing about 800 W".into());
    memory.detector.running.insert(LoadKind::Geyser, Running { watts: 800.0, since: at(10, 45) });
    memory.new_day(at(0, 0).date());
    memory.geyser_delivered_wh = 2100.0;
    let press = GeyserCommand { intent: GeyserIntent::On(1200.0), buttons: vec![Button::W1200, Button::W800] };
    let mut evening = Vec::new();
    for &(hour, minute, load) in DEC30 {
        let now = at(hour, minute);
        let pressing = (hour, minute) > (12, 3);
        let mut input = reading(now, load, config);
        input.typical_load = &usual;
        input.remote_ready = pressing;
        let unsure_before = memory.geyser_unsure();
        let result = step(&mut memory, &input);
        if (hour, minute) == (12, 3) {
            memory.geyser_sent(&press, now, Sent::Pressed);
        }
        let clock = format!("{hour}:{minute:02}");
        if pressing {
            assert!(result.geyser_command.is_none(), "{clock} {:?}", result.geyser_command);
            assert!(result.status.geyser.now.kind != NowKind::Off && !result.status.geyser.now.hot, "{clock} {:?}", result.status.geyser.now);
            assert_eq!(memory.geyser_heated_at, None, "{clock}");
        }
        assert!(!unsure_before || result.geyser_command.is_none(), "{clock} no press while unsure");
        assert!(hour < 12 || !result.status.others.iter().any(|other| other.name == "Kettle"), "{clock} {:?}", result.status.others);
        if hour >= 17 {
            assert_ne!(result.status.geyser.now.kind, NowKind::Off, "{clock}");
            evening.push(result);
        }
    }
    let asked = evening_asks(&evening);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].ends_with("Say on the Devices page, or switch it off at its panel."), "{asked:?}");
    assert_eq!(evening.iter().flat_map(|step| step.notify.iter()).filter(|notice| notice.importance == Importance::Action).count(), 1);
}

fn at_800(config: &'static AutomationConfig) -> LoadsMemory {
    let mut memory = running_app();
    memory.elements.set((true, false), at(11, 0), "on".into());
    memory.detector.running.insert(LoadKind::Geyser, Running { watts: 800.0, since: at(11, 0) });
    memory.new_day(at(0, 0).date());
    memory.geyser_delivered_wh = 2800.0;
    step_at(&mut memory, at(11, 58), 1100.0, config);
    memory
}

#[test]
fn a_rise_after_a_press_that_another_appliance_explains_is_corrected_by_the_drop() {
    let config = settings();
    let mut memory = at_800(config);
    let press = GeyserCommand { intent: GeyserIntent::On(1200.0), buttons: vec![Button::W1200, Button::W800] };
    memory.geyser_sent(&press, at(12, 0), Sent::Pressed);
    let rose = step_at(&mut memory, at(12, 3), 2210.0, config);
    assert_eq!(rose.status.geyser.now.kind, NowKind::Unsure, "{:?}", rose.notify);
    for minute in [8, 13, 18] {
        let waiting = step_at(&mut memory, at(12, minute), 2200.0 + f64::from(minute), config);
        assert!(waiting.geyser_command.is_none());
        assert!(!waiting.notify.iter().any(|notice| notice.body.contains("didn't get through")), "{:?}", waiting.notify);
    }
    let dropped = step_at(&mut memory, at(12, 23), 1520.0, config);
    assert_eq!((dropped.status.geyser.now.kind, dropped.status.geyser.now.watts), (NowKind::On, Some(1200.0)), "{:?}", dropped.log);
    assert_eq!(memory.elements.selected, Some((false, true)));
}

#[test]
fn a_drop_that_leaves_an_element_sized_load_keeps_the_geyser_on_or_unsure() {
    let config = settings();
    for (selected, was, before, after, watts) in [((true, true), 2000.0, 2300.0, 1620.0, Some(1200.0)), ((true, false), 800.0, 2200.0, 1400.0, None)] {
        let mut memory = running_app();
        memory.elements.set(selected, at(11, 0), "on".into());
        memory.detector.running.insert(LoadKind::Geyser, Running { watts: was, since: at(11, 0) });
        memory.new_day(at(0, 0).date());
        memory.geyser_delivered_wh = 2800.0;
        step_at(&mut memory, at(12, 20), before, config);
        let dropped = step_at(&mut memory, at(12, 25), after, config);
        assert_eq!(dropped.status.geyser.now.watts, watts, "{after} {:?}", dropped.log);
        assert_eq!(dropped.status.geyser.now.kind, if watts.is_some() { NowKind::On } else { NowKind::Unsure });
        assert_eq!(memory.geyser_heated_at, None);
    }
}

#[test]
fn a_fall_to_the_base_load_is_still_the_thermostat() {
    let config = settings();
    let mut memory = at_800(config);
    let cut = step_at(&mut memory, at(12, 5), 300.0, config);
    assert!(memory.geyser_heated_at.is_some(), "{:?}", cut.log);
    assert!(memory.elements.hot && !memory.geyser_unsure());
}

fn off_house(config: &'static AutomationConfig) -> LoadsMemory {
    let mut memory = running_app();
    memory.elements.set((false, false), at(19, 0), "off".into());
    step_at(&mut memory, at(20, 0), 300.0, config);
    memory
}

#[test]
fn a_four_minute_kettle_with_the_geyser_off_is_still_the_kettle() {
    let config = settings();
    let mut memory = off_house(config);
    let on = step_at(&mut memory, at(20, 5), 1360.0, config);
    assert!(on.status.others.iter().any(|other| other.name == "Kettle"), "{:?}", on.status.others);
    let off = step_at(&mut memory, at(20, 9), 305.0, config);
    assert!(off.status.others.is_empty() && !memory.geyser_unsure());
    assert!(off.learned.iter().any(|appliance| appliance.name == "Kettle"));
}

#[test]
fn a_geyser_sized_rise_is_not_named_while_the_geyser_may_be_on() {
    let config = settings();
    for (selected, unsure) in [((false, false), true), ((true, false), false)] {
        let mut memory = off_house(config);
        memory.elements.set(selected, at(19, 0), "set".into());
        memory.elements.hot = !unsure;
        memory.elements.unsure = unsure;
        let on = step_at(&mut memory, at(20, 5), 1500.0, config);
        assert!(on.status.others.is_empty(), "{unsure} {:?}", on.status.others);
    }
}

#[test]
fn a_kettle_that_runs_far_longer_than_a_kettle_is_unexplained_again() {
    let config = settings();
    let mut memory = off_house(config);
    step_at(&mut memory, at(20, 5), 1360.0, config);
    let mut learned = Vec::new();
    for minute in [8, 11, 14, 17, 20] {
        learned.extend(step_at(&mut memory, at(20, minute), 1360.0 + f64::from(minute % 3), config).learned);
    }
    assert!(memory.others.is_empty());
    assert!(memory.geyser_unsure());
    learned.extend(step_at(&mut memory, at(20, 25), 300.0, config).learned);
    assert!(learned.is_empty(), "{learned:?}");
}

fn midnight(config: &'static AutomationConfig) -> (LoadsMemory, GeyserCommand) {
    let mut memory = running_app();
    memory.elements.set((true, false), at(23, 59), "you said it's on and hot".into());
    memory.elements.hot = true;
    let off = step(&mut memory, &{
        let mut input = reading(at(23, 59), 1346.0, config);
        input.geyser_request = Some(GeyserRequest::Switch(GeyserIntent::Off));
        input
    });
    let command = off.geyser_command.expect("pressed off");
    assert_eq!(command.buttons, vec![Button::W800]);
    memory.geyser_sent(&command, at(23, 59), Sent::Pressed);
    (memory, command)
}

#[test]
fn a_battery_that_stops_carrying_the_house_confirms_nothing_and_the_next_load_decides() {
    let config = settings();
    for (after_load, off) in [(1350.0, false), (100.0, true)] {
        let (mut memory, command) = midnight(config);
        let told = memory.geyser_battery_checked(&command, BatteryCheck { before_w: 1538.0, after_w: -0.0 }, at(23, 59), config);
        assert_eq!(told, None);
        assert_eq!(memory.geyser.check.as_ref().map(|check| check.state), Some(CheckState::Checking));
        let mut input = reading(at(23, 59) + Duration::minutes(8), after_load, config);
        input.typical_load = &usual;
        let next = step(&mut memory, &input);
        assert!(next.geyser_command.is_none(), "no blind extra press");
        if off {
            assert_eq!(next.status.geyser.now.kind, NowKind::Off, "{:?}", next.notify);
            assert!(next.notify.iter().any(|notice| notice.body == "Confirmed: the geyser's elements are off."), "{:?}", next.notify);
        } else {
            assert_eq!(next.status.geyser.now.kind, NowKind::Unsure, "{:?}", next.notify);
            assert!(next.notify.iter().any(|notice| notice.importance == Importance::Action && notice.body.contains("1200 W seems still on")), "{:?}", next.notify);
        }
    }
}

#[test]
fn the_battery_only_hints_at_a_persons_off_and_never_at_a_fall_the_press_cant_explain() {
    let config = settings();
    let (mut memory, command) = midnight(config);
    assert_eq!(memory.geyser_battery_checked(&command, BatteryCheck { before_w: 900.0, after_w: 100.0 }, at(23, 59), config), None);
    assert!(memory.geyser.pending.is_some() && !memory.elements.unsure);

    let on = GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] };
    for (before_w, after_w) in [(1538.0, 120.0), (900.0, 0.0)] {
        let mut memory = running_app();
        memory.elements.set((true, false), at(21, 0), "on".into());
        memory.geyser_sent(&on, at(21, 30), Sent::Pressed);
        assert_eq!(memory.geyser_battery_checked(&on, BatteryCheck { before_w, after_w }, at(21, 30), config), None);
        assert!(memory.geyser.pending.is_some());
    }
}

#[test]
fn an_unsure_geyser_is_asked_about_once_in_the_evening_even_across_a_restart() {
    let config = settings();
    let mut memory = running_app();
    memory.elements.doubt(at(12, 0), "test".into());
    memory.geyser.asked_unsure_on = Some(at(0, 0).date());
    let mut steps = vec![step_at(&mut memory, at(16, 55), 300.0, config)];
    assert!(evening_asks(&steps).is_empty());
    steps.push(step_at(&mut memory, at(17, 1), 302.0, config));
    steps.push(step_at(&mut memory, at(17, 30), 1500.0, config));
    let saved = serde_json::to_string(&memory.saved_day(at(17, 40)).unwrap()).unwrap();
    let mut back = running_app();
    assert!(back.restore_day(serde_json::from_str(&saved).unwrap(), at(17, 41)));
    for minute in [42, 45, 50] {
        steps.push(step_at(&mut back, at(17, minute), 1500.0 + f64::from(minute), config));
    }
    assert_eq!(evening_asks(&steps), ["Is the geyser on? Say on the Devices page, or switch it off at its panel."]);
}

#[test]
fn the_evening_question_names_the_load_and_stops_once_answered() {
    let config = settings();
    let mut memory = running_app();
    memory.elements.doubt(at(12, 0), "test".into());
    memory.geyser.asked_unsure_on = Some(at(0, 0).date());
    let asked = vec![step_at(&mut memory, at(17, 30), 1550.0, config)];
    assert_eq!(evening_asks(&asked), ["Is the geyser on? About 1250 W keeps coming on. Say on the Devices page, or switch it off at its panel."]);

    let mut answered = running_app();
    answered.elements.set((false, false), at(12, 0), "you said it's off".into());
    let quiet = vec![step_at(&mut answered, at(17, 30), 1550.0, config)];
    assert!(evening_asks(&quiet).is_empty());
}

#[test]
fn state_saved_by_the_last_version_still_loads() {
    let mut memory = running_app();
    memory.new_day(at(0, 0).date());
    memory.elements.doubt(at(12, 0), "test".into());
    let mut saved = serde_json::to_value(memory.saved_day(at(12, 0)).unwrap()).unwrap();
    saved["no_room_s"] = serde_json::json!(3600.0);
    for field in ["evening_asked_on", "either", "awaiting_load"] {
        saved["geyser"].as_object_mut().unwrap().remove(field);
    }
    let mut back = running_app();
    assert!(back.restore_day(serde_json::from_value(saved).unwrap(), at(12, 1)));
    assert!(back.geyser_unsure());
}

fn off_press(config: &'static AutomationConfig, by_person: bool) -> LoadsMemory {
    if by_person {
        return midnight(config).0;
    }
    let mut memory = running_app();
    memory.elements.set((true, false), at(23, 0), "on".into());
    step_at(&mut memory, at(23, 58), 900.0, config);
    memory.geyser_sent(&GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] }, at(23, 59), Sent::Pressed);
    memory
}

fn after_off(memory: &mut LoadsMemory, minutes: i64, load: f64, battery_w: Option<f64>, config: &'static AutomationConfig) -> LoadsStep {
    let mut input = reading(at(23, 59) + Duration::minutes(minutes), load, config);
    input.typical_load = &usual;
    input.grid_on = Some(false);
    input.battery_w = battery_w;
    step(memory, &input)
}

fn confirmed_off(result: &LoadsStep) -> bool {
    result.notify.iter().any(|notice| notice.body == "Confirmed: the geyser's elements are off.")
}

#[test]
fn a_load_reading_the_battery_draw_contradicts_does_not_confirm_off() {
    let config = settings();
    for by_person in [true, false] {
        let mut memory = off_press(config, by_person);
        let stale = after_off(&mut memory, 7, 79.0, Some(-1600.0), config);
        assert!(!confirmed_off(&stale) && stale.geyser_command.is_none(), "{:?}", stale.notify);
        assert!(memory.geyser.pending.is_some() && !memory.geyser_unsure());
        let same = after_off(&mut memory, 8, 79.0, Some(-100.0), config);
        assert!(!confirmed_off(&same), "the same reading is still the old one");
        assert!(memory.geyser.pending.is_some());
        let next = after_off(&mut memory, 9, 69.0, Some(-130.0), config);
        assert!(confirmed_off(&next), "{by_person} {:?}", next.notify);
        assert_eq!(next.status.geyser.now.kind, NowKind::Off);
    }
}

#[test]
fn a_load_reading_that_never_agrees_ends_unsure_with_one_notice() {
    let config = settings();
    for by_person in [true, false] {
        let mut memory = off_press(config, by_person);
        let mut notices = Vec::new();
        for minute in [2, 5, 8, 11, 14, 17] {
            let result = after_off(&mut memory, minute, 79.0 + minute as f64, Some(-1600.0), config);
            assert!(result.geyser_command.is_none() && !confirmed_off(&result), "{:?}", result.notify);
            assert_eq!(memory.geyser_unsure(), minute > 10, "{minute}");
            notices.extend(result.notify);
        }
        assert_eq!(notices.iter().filter(|notice| notice.body.starts_with("The load never showed clearly")).count(), 1, "{by_person} {notices:?}");
        assert!(memory.geyser.pending.is_none());
    }
}

#[test]
fn only_a_battery_giving_more_than_the_reading_explains_holds_back_an_off() {
    let config = settings();
    for battery_w in [Some(-20.0), Some(-500.0), None, Some(1200.0)] {
        let mut memory = off_press(config, true);
        let next = after_off(&mut memory, 7, 79.0, battery_w, config);
        assert!(confirmed_off(&next), "{battery_w:?} {:?}", next.notify);
    }
}

#[test]
fn a_drop_the_battery_draw_contradicts_is_not_the_thermostat() {
    let config = settings();
    let mut memory = at_800(config);
    let mut input = reading(at(12, 5), 300.0, config);
    input.battery_w = Some(-1600.0);
    input.pv_w = Some(0.0);
    let stale = step(&mut memory, &input);
    assert_eq!((stale.status.geyser.now.kind, stale.status.geyser.now.watts), (NowKind::On, Some(800.0)), "{:?}", stale.notify);
    assert!(memory.geyser_heated_at.is_none() && !memory.elements.hot);
}
