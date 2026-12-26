use super::*;

fn sunny_home() -> Home {
    let mut home = Home::rainy();
    home.sky = leak(sunny(900.0));
    home.pv = 1800.0;
    home.soc = 100.0;
    home
}

fn hand_on(home: &mut Home, now: NaiveDateTime) {
    let result = home.tick(now, Some(GeyserRequest::Switch(GeyserIntent::On(800.0))));
    assert!(result.geyser_command.is_some(), "{:?}", result.notify);
}

#[test]
fn a_sunny_day_manual_on_runs_past_30_minutes_and_ends_at_sunset() {
    let mut home = sunny_home();
    home.sunset = Some(at(17, 1));
    home.skip = true;
    home.run((9, 0), (14, 58));
    hand_on(&mut home, at(15, 0));
    let mut now = at(15, 2);
    while now < at(16, 58) {
        let result = home.tick(now, None);
        assert!(result.geyser_command.is_none(), "{now}: {:?}", result.status.geyser.row.note);
        now += Duration::minutes(2);
    }
    assert!(home.on.0, "still on after two hours");
    assert!(home.off_presses().is_empty());
    home.run((16, 58), (17, 20));
    assert_eq!(home.off_presses().len(), 1, "{:?}", home.presses);
    assert!(home.off_presses()[0] >= at(17, 1) && home.off_presses()[0] < at(17, 8), "{:?}", home.presses);
    assert!(!home.on.0);
}

#[test]
fn a_manual_on_by_night_still_stops_after_its_15_minutes() {
    let mut home = sunny_home();
    home.sunset = Some(at(17, 1));
    home.skip = true;
    home.run((9, 0), (17, 58));
    let result = home.tick(at(18, 0), Some(GeyserRequest::Switch(GeyserIntent::On(800.0))));
    assert!(result.geyser_command.is_some(), "{:?}", result.notify);
    home.run((18, 2), (18, 40));
    assert_eq!(home.off_presses().len(), 1, "{:?}", home.presses);
    assert!(minutes_between(at(18, 0), home.off_presses()[0]) >= 14 && minutes_between(at(18, 0), home.off_presses()[0]) <= 21);
}

#[test]
fn a_rainy_day_manual_on_by_day_runs_past_sunset_until_the_thermostat_and_stops_at_the_backstop() {
    let mut home = Home::rainy();
    home.sunset = Some(at(17, 1));
    home.skip = true;
    home.run((9, 0), (16, 58));
    home.memory.geyser.burst_day = true;
    hand_on(&mut home, at(17, 0));
    let mut now = at(17, 2);
    while now < at(20, 58) {
        let result = home.tick(now, None);
        assert!(result.geyser_command.is_none(), "{now}: {:?}", result.status.geyser.row.note);
        now += Duration::minutes(4);
    }
    assert!(home.on.0);
    home.run((20, 58), (21, 14));
    assert_eq!(home.off_presses().len(), 1, "{:?}", home.presses);
    assert!(home.off_presses()[0] >= at(21, 0), "{:?}", home.presses);
}

#[test]
fn a_press_off_ends_a_day_run_at_once() {
    let mut home = sunny_home();
    home.skip = true;
    home.run((9, 0), (10, 58));
    hand_on(&mut home, at(11, 0));
    home.run((11, 2), (11, 58));
    let off = home.tick(at(12, 0), Some(GeyserRequest::Switch(GeyserIntent::Off)));
    assert!(off.geyser_command.is_some());
    home.run((12, 2), (12, 20));
    assert!(!home.on.0);
    assert!(home.memory.holds.is_empty());
}

#[test]
fn the_thermostat_cutting_out_ends_a_sunny_day_run_and_marks_the_water_hot() {
    let mut home = sunny_home().cut((13, 0), (23, 0));
    home.sunset = Some(at(17, 1));
    home.skip = true;
    home.run((9, 0), (10, 58));
    hand_on(&mut home, at(11, 0));
    home.run((11, 2), (13, 20));
    assert!(home.memory.geyser_heated_at.is_some(), "the cut-out is what counts as hot");
    assert!(home.memory.holds.is_empty());
}

#[test]
fn heating_by_day_goes_on_after_the_planning_estimate_of_kwh_is_reached() {
    let mut home = sunny_home();
    home.sunset = Some(at(17, 1));
    home.run((9, 0), (9, 2));
    home.memory.geyser_delivered_wh = 4400.0;
    home.run((9, 4), (11, 20));
    assert!(!home.on_presses().is_empty(), "{:?}", home.presses);
    home.memory.geyser_delivered_wh = 9000.0;
    home.run((11, 22), (14, 0));
    assert!(home.on.0, "{:?}", home.presses);
    assert!(home.off_presses().is_empty(), "{:?}", home.presses);
    assert!(home.memory.geyser_heated_at.is_none());
    let note = home.tick(at(14, 2), None).status.geyser.row.note.unwrap_or_default();
    assert!(note.contains("until the thermostat cuts out"), "{note}");
}

#[test]
fn after_a_load_shedding_stop_by_day_the_heating_starts_again_when_the_grid_is_back() {
    let mut home = sunny_home();
    home.sunset = Some(at(17, 1));
    home.skip = true;
    home.run((9, 0), (10, 58));
    hand_on(&mut home, at(11, 0));
    home.run((11, 2), (11, 20));
    home.skip = false;
    home.soc = 60.0;
    home.pv = 150.0;
    home.grid = false;
    home.run((11, 22), (11, 40));
    assert!(!home.on.0, "stopped by the battery floor while the grid is off: {:?}", home.presses);
    home.grid = true;
    home.soc = 100.0;
    home.pv = 1800.0;
    home.run((11, 42), (13, 0));
    assert!(home.on.0, "heating again once the grid and the sun allow it: {:?}", home.presses);
    assert!(home.on_presses().len() >= 2);
}

#[test]
fn a_rainy_day_run_keeps_the_grid_carrying_it_by_day() {
    let mut home = Home::rainy();
    home.run((9, 0), (12, 20));
    assert!(home.on.0);
    assert!(home.memory.grid_now().is_some(), "Solar mode, so the grid and not the battery carries the run");
}

#[test]
fn until_hot_takes_the_time_limit_off_by_day_and_presses_nothing() {
    let mut home = sunny_home();
    home.skip = true;
    home.run((9, 0), (10, 58));
    let timed = home.tick(at(11, 0), Some(GeyserRequest::For { watts: 800.0, minutes: 20 }));
    assert!(timed.accepted && timed.geyser_command.is_some(), "{:?}", timed.notify);
    home.run((11, 2), (11, 8));
    assert_eq!(home.memory.geyser.run_end, Some(at(11, 20)));
    let presses = home.presses.len();
    let kept = home.tick(at(11, 10), Some(GeyserRequest::Switch(GeyserIntent::On(800.0))));
    assert!(kept.accepted && kept.refused.is_none() && kept.geyser_command.is_none(), "{:?}", kept.notify);
    assert!(kept.notify.iter().any(|notice| notice.body.starts_with("No time limit now")), "{:?}", kept.notify);
    assert_eq!(home.memory.geyser.run_end, None);
    assert_eq!(home.memory.lease_belief(at(11, 10), home.config).run_until, None);
    home.run((11, 12), (12, 30));
    assert!(home.on.0, "{:?}", home.presses);
    assert_eq!(home.presses.len(), presses, "{:?}", home.presses);
}

#[test]
fn until_hot_leaves_the_time_limit_in_place_at_night() {
    let mut home = sunny_home();
    home.sunset = Some(at(17, 1));
    home.skip = true;
    home.run((9, 0), (17, 58));
    let timed = home.tick(at(18, 0), Some(GeyserRequest::For { watts: 800.0, minutes: 10 }));
    assert!(timed.accepted, "{:?}", timed.notify);
    home.run((18, 2), (18, 4));
    let presses = home.presses.len();
    let kept = home.tick(at(18, 6), Some(GeyserRequest::Switch(GeyserIntent::On(800.0))));
    assert!(kept.geyser_command.is_none() && !kept.accepted);
    assert!(kept.notify.iter().any(|notice| notice.body == "The geyser is already on at 800 W until 6:10 PM."), "{:?}", kept.notify);
    assert_eq!(home.memory.geyser.run_end, Some(at(18, 10)));
    assert_eq!(home.presses.len(), presses);
}
