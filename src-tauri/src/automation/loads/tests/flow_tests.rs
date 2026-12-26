use super::*;

fn edit(state: EditState, watts: Option<f64>) -> &'static [LoadEdit] {
    leak(vec![LoadEdit { load: LoadKind::Geyser, state, watts, kwh: None, soc: None }])
}

fn cloudy() -> (&'static AutomationConfig, &'static Forecast) {
    (leak(rules_config()), leak(sunny(120.0)))
}

fn told(result: &LoadsStep, text: &str) -> bool {
    result.notify.iter().any(|notice| notice.body.contains(text))
}

fn minute(minute: u32) -> NaiveDateTime {
    at(10, 0) + Duration::minutes(i64::from(minute))
}

#[test]
fn an_unplaced_geyser_is_never_called_off_and_one_button_that_stops_it_holds_it_off() {
    let (config, sky) = cloudy();
    let mut memory = running_app();
    let read = |memory: &mut LoadsMemory, at: u32, load: f64, request: Option<GeyserRequest>| {
        let mut input = day_at(minute(at), 90.0, 150.0, load, sky, config);
        input.geyser_request = request;
        let result = step(memory, &input);
        if let Some(command) = &result.geyser_command {
            memory.geyser_sent(command, minute(at), Sent::Pressed);
        }
        result
    };
    read(&mut memory, 0, 1150.0, None);
    read(&mut memory, 2, 1157.0, None);

    let off = read(&mut memory, 3, 1157.0, Some(GeyserRequest::Switch(GeyserIntent::Off)));
    assert!(off.geyser_command.is_none());
    assert!(!told(&off, "already off"), "{:?}", off.notify);
    assert!(told(&off, "could be the geyser"), "{:?}", off.notify);
    assert!(off.status.geyser.refuse_off.is_some());

    let stop = read(&mut memory, 4, 1155.0, Some(GeyserRequest::Toggle(Button::W800)));
    assert_eq!(stop.geyser_command.as_ref().map(|command| command.buttons.clone()), Some(vec![Button::W800]));
    assert!(told(&stop, "checking whether it went on or off"));
    read(&mut memory, 7, 224.0, None);
    assert_eq!(memory.elements.selected, Some((false, false)));
    assert!(!memory.geyser_unsure());
    assert!(memory.held_until(minute(7)).is_some(), "stopping it is a switch-off");

    for at in [9, 12, 16, 22, 30] {
        assert!(read(&mut memory, at, 224.0 + f64::from(at % 5), None).geyser_command.is_none(), "{at}");
    }
    let again = read(&mut memory, 31, 230.0, Some(GeyserRequest::Switch(GeyserIntent::Off)));
    assert!(again.geyser_command.is_none());
    assert!(told(&again, "already off"), "{:?}", again.notify);
}

#[test]
fn switched_off_with_the_remote_after_plenty_of_heat_it_is_not_pressed_back_on() {
    let (config, sky) = (leak(rules_config()), leak(sunny(900.0)));
    let mut memory = sunny_app(at(11, 0));
    let mut start = day_at(at(11, 0), 90.0, 1300.0, 300.0, sky, config);
    start.geyser_request = Some(GeyserRequest::Switch(GeyserIntent::On(800.0)));
    let command = step(&mut memory, &start).geyser_command.unwrap();
    memory.geyser_sent(&command, at(11, 0), Sent::Pressed);
    step(&mut memory, &day_at(at(11, 3), 90.0, 1300.0, 1100.0, sky, config));
    memory.geyser_delivered_wh = 3500.0;

    for now in [21, 23, 26, 31, 41, 51, 59] {
        let mut input = day_at(at(11, now), 90.0, 1300.0, 300.0 + f64::from(now % 5), sky, config);
        input.geyser_heard_at = Some(at(11, 20));
        input.geyser_heard_button = Some(Button::W800);
        let result = step(&mut memory, &input);
        assert!(result.geyser_command.is_none(), "{now}: {:?}", result.status.geyser.row.note);
        assert_eq!(result.status.geyser.now.kind, NowKind::Off);
        assert!(!result.status.geyser.now.hot, "a hand-off is not the thermostat");
    }
    assert_eq!(memory.elements.selected, Some((false, false)));
    assert!(memory.held_until(at(12, 0)).is_some() && memory.held_until(at(12, 22)).is_none());
}

#[test]
fn a_correction_drops_everything_in_flight_and_never_presses() {
    let (config, sky) = (leak(rules_config()), leak(sunny(900.0)));
    let mut memory = sunny_app(at(11, 0));
    let mut start = day_at(at(11, 0), 90.0, 1300.0, 300.0, sky, config);
    start.geyser_request = Some(GeyserRequest::Switch(GeyserIntent::On(800.0)));
    let command = step(&mut memory, &start).geyser_command.unwrap();
    memory.geyser_sent(&command, at(11, 0), Sent::Pressed);
    assert!(memory.geyser.pending.is_some() && !memory.holds.is_empty());

    let mut off = day_at(at(11, 1), 90.0, 1300.0, 300.0, sky, config);
    off.edits = edit(EditState::Off, None);
    let result = step(&mut memory, &off);
    assert!(result.geyser_command.is_none());
    assert!(memory.geyser.pending.is_none() && memory.geyser.check.is_none() && memory.geyser.judge.is_none());
    assert!(memory.holds.is_empty() && !memory.geyser_unsure());
    assert_eq!(result.status.geyser.now.kind, NowKind::Off);
    assert_eq!(result.status.geyser.now.by, Some(By::Family));
    assert_eq!(result.status.geyser.held_off_until, Some(at(12, 1)));
    for now in [3, 6, 12, 20] {
        assert!(step(&mut memory, &day_at(at(11, now), 90.0, 1300.0, 300.0 + f64::from(now % 5), sky, config)).geyser_command.is_none());
    }

    let mut memory = sunny_app(at(11, 0));
    memory.detector.running.insert(LoadKind::Geyser, Running { watts: 800.0, since: at(10, 50) });
    memory.elements.set((true, false), at(10, 50), "test".into());
    let press = GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] };
    memory.geyser_sent(&press, at(11, 0), Sent::Unsure);
    let mut on = day_at(at(11, 1), 90.0, 1300.0, 1100.0, sky, config);
    on.edits = edit(EditState::On, Some(800.0));
    let result = step(&mut memory, &on);
    assert!(result.geyser_command.is_none());
    assert!(memory.geyser.pending.is_none() && memory.geyser.unsure_press.is_none() && !memory.geyser_unsure());
    assert_eq!((result.status.geyser.now.kind, result.status.geyser.now.watts), (NowKind::On, Some(800.0)));
}

#[test]
fn saying_it_is_on_stands_until_fresh_readings_clearly_contradict_it() {
    let (_, sky) = cloudy();
    let config = leak(AutomationConfig { enabled: true, ..rules_config() });
    let mut memory = running_app();
    let mut on = day_at(at(10, 0), 90.0, 150.0, 300.0, sky, config);
    on.edits = edit(EditState::On, Some(800.0));
    assert_eq!(step(&mut memory, &on).status.geyser.now.kind, NowKind::On);
    let next = step(&mut memory, &day_at(at(10, 2), 90.0, 150.0, 305.0, sky, config));
    assert_eq!(next.status.geyser.now.kind, NowKind::On, "one reading doesn't overturn it: {:?}", next.notify);
    let mut told_once = 0;
    for now in [4, 6, 8, 12] {
        let result = step(&mut memory, &day_at(at(10, now), 90.0, 150.0, 300.0 + f64::from(now), sky, config));
        assert!(result.geyser_command.is_none());
        assert_eq!(result.status.geyser.now.kind, NowKind::On);
        assert!(!result.status.geyser.needs_answer);
        told_once += result.notify.iter().filter(|notice| notice.body.contains("isn't drawing")).count();
    }
    assert_eq!(told_once, 1);

    let mut memory = running_app();
    let mut on = day_at(at(10, 0), 90.0, 150.0, 300.0, sky, config);
    on.edits = edit(EditState::On, Some(800.0));
    step(&mut memory, &on);
    step(&mut memory, &day_at(at(10, 3), 90.0, 150.0, 1100.0, sky, config));
    assert!(memory.claim.is_none(), "the load bears it out");
}

#[test]
fn saying_the_thermostat_has_cut_out_keeps_it_switched_on_until_before_sunset() {
    let (config, sky) = cloudy();
    let mut memory = running_app();
    let mut hot = day_at(at(10, 0), 90.0, 150.0, 300.0, sky, config);
    hot.edits = edit(EditState::Hot, Some(800.0));
    let result = step(&mut memory, &hot);
    let now = result.status.geyser.now;
    assert_eq!((now.kind, now.watts, now.hot), (NowKind::On, Some(800.0), true));
    assert!(result.geyser_command.is_none());
    for minute in [5, 15, 30] {
        assert!(step(&mut memory, &day_at(at(10, minute), 90.0, 150.0, 300.0 + f64::from(minute % 4), sky, config)).geyser_command.is_none());
    }
    let off = step(&mut memory, &day_at(at(16, 50), 90.0, 150.0, 302.0, sky, config));
    assert_eq!(off.geyser_command, Some(GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] }));
}

#[test]
fn the_off_hour_survives_a_restart_and_midnight_and_then_ends_by_itself() {
    let mut memory = running_app();
    memory.new_day(at(23, 50).date());
    memory.hold_off(at(23, 50));
    let saved = serde_json::to_string(&memory.saved_day(at(23, 52)).unwrap()).unwrap();
    let after = |hour: u32, minute: u32| at(hour, minute) + Duration::days(1);
    let mut back = running_app();
    back.restore_day(serde_json::from_str(&saved).unwrap(), after(0, 10));
    let night = day_at(after(0, 10), 90.0, 0.0, 300.0, leak(sunny(120.0)), leak(rules_config()));
    let seen = step(&mut back, &LoadsInput { daytime: false, ..night });
    assert_eq!(seen.status.geyser.held_off_until, Some(after(0, 50)));
    assert!(back.held_until(after(0, 55)).is_none());

    let mut released = running_app();
    released.hold_off(at(12, 0));
    let config = leak(rules_config());
    let sky = leak(sunny(120.0));
    let mut resume = day_at(at(12, 5), 90.0, 150.0, 300.0, sky, config);
    resume.resume = true;
    assert_eq!(step(&mut released, &resume).status.geyser.held_off_until, None);
}

#[test]
fn an_off_given_as_an_answer_sets_no_hold() {
    let (config, sky) = cloudy();
    let mut memory = running_app();
    memory.elements.doubt(at(9, 50), "test".into());
    let mut off = day_at(at(10, 0), 90.0, 150.0, 300.0, sky, config);
    off.edits = edit(EditState::Off, None);
    let result = step(&mut memory, &off);
    assert_eq!(result.status.geyser.now.kind, NowKind::Off);
    assert_eq!(result.status.geyser.held_off_until, None);
}

#[test]
fn switched_off_at_twenty_past_twelve_it_stays_off_for_the_hour_and_no_longer() {
    let mut home = Home::rainy();
    home.run((9, 0), (12, 18));
    assert!(home.on.0);
    let off = home.tick(at(12, 20), Some(GeyserRequest::Switch(GeyserIntent::Off)));
    assert_eq!(off.geyser_command.map(|command| command.intent), Some(GeyserIntent::Off));
    home.run((12, 22), (13, 18));
    assert_eq!(home.presses.len(), 2, "{:?}", home.presses);
    home.run((13, 20), (13, 30));
    assert_eq!(home.on_presses().len(), 2, "{:?}", home.presses);
    assert!(home.on_presses()[1] >= at(13, 20));
}

fn follow_sun(home: &mut Home, from: (u32, u32), to: (u32, u32), pv: f64) -> Vec<GeyserIntent> {
    home.pv = pv;
    let before = home.presses.len();
    home.run(from, to);
    home.presses[before..].iter().map(|(_, intent, _)| *intent).collect()
}

#[test]
fn strong_sun_raises_it_to_2000_and_a_passing_cloud_changes_nothing() {
    let mut home = Home::rainy();
    home.sky = leak(sunny(900.0));
    home.soc = 80.0;
    assert_eq!(follow_sun(&mut home, (10, 0), (10, 40), 2700.0), vec![GeyserIntent::On(800.0), GeyserIntent::On(2000.0)], "{:?}", home.presses);
    assert!(follow_sun(&mut home, (10, 42), (10, 48), 900.0).is_empty(), "{:?}", home.presses);
    assert!(follow_sun(&mut home, (10, 50), (11, 20), 2700.0).is_empty(), "{:?}", home.presses);
    let down = follow_sun(&mut home, (11, 22), (12, 10), 1700.0);
    assert_eq!(down, vec![GeyserIntent::On(1200.0)], "{:?}", home.presses);
}

#[test]
fn a_cloudy_forecast_with_sun_that_does_cover_1200_picks_1200() {
    let mut home = Home::rainy();
    let mut cloudy_sky = sunny(500.0);
    cloudy_sky.hourly.iter_mut().for_each(|hour| hour.cloud_pct = Some(90.0));
    home.sky = leak(cloudy_sky);
    home.soc = 90.0;
    let presses = follow_sun(&mut home, (10, 0), (10, 50), 1700.0);
    assert_eq!(presses, vec![GeyserIntent::On(800.0), GeyserIntent::On(1200.0)], "{:?}", home.presses);
}

fn morning(now: NaiveDateTime, pv: f64, load: f64, sky: &'static Forecast, config: &'static AutomationConfig) -> LoadsInput<'static> {
    let mut input = day_at(now, 45.0, pv, load, sky, config);
    input.charge_a = Some(((pv - load) / input.volts).max(0.0));
    input
}

#[test]
fn sun_charging_the_battery_in_the_morning_starts_it_at_800_and_keeps_the_sun_on_it() {
    let (config, sky) = (leak(rules_config()), leak(sunny(800.0)));
    let mut memory = running_app();
    let mut command = None;
    for minute in [0, 2, 4] {
        let result = step(&mut memory, &morning(at(8, minute), 1650.0, 150.0 + f64::from(minute), sky, config));
        command = command.or(result.geyser_command);
    }
    let command = command.expect("it starts while the family sleeps");
    assert_eq!(command.intent, GeyserIntent::On(800.0));
    memory.geyser_sent(&command, at(8, 4), Sent::Pressed);
    step(&mut memory, &morning(at(8, 7), 1650.0, 950.0, sky, config));
    assert_eq!(memory.sun_only_load(), Some("the geyser"), "SBG is held so the sun carries it");

    let dim = leak(sunny(60.0));
    step(&mut memory, &morning(at(8, 10), 1600.0, 952.0, dim, config));
    assert_eq!(memory.sun_only_load(), None, "released when the sun left can't refill the battery");
}

#[test]
fn a_battery_charged_by_the_grid_is_not_sun() {
    let (config, sky) = cloudy();
    let mut memory = running_app();
    for minute in [0, 2, 4, 6] {
        let mut input = day_at(at(8, minute), 45.0, 0.0, 150.0 + f64::from(minute), sky, config);
        input.charge_a = Some(58.0);
        assert!(step(&mut memory, &input).geyser_command.is_none());
    }
}

#[test]
fn smart_load_on_means_no_switch_on_and_says_why() {
    let (config, sky) = cloudy();
    let mut memory = running_app();
    let mut input = day_at(at(10, 0), 90.0, 150.0, 300.0, sky, config);
    input.smart_load_on = true;
    input.geyser_request = Some(GeyserRequest::Switch(GeyserIntent::On(800.0)));
    let result = step(&mut memory, &input);
    assert!(result.geyser_command.is_none());
    assert!(told(&result, "Smart load is cutting the geyser's power"), "{:?}", result.notify);
    assert!(result.status.geyser.refuse_on.is_some() && result.status.geyser.refuse_off.is_none());
}

fn reading(at: NaiveDateTime, grid_on: bool) -> Sample {
    Sample {
        at,
        soc: None,
        load_w: None,
        pv_w: None,
        battery_a: None,
        battery_v: None,
        grid_on: Some(grid_on),
        grid_basis: String::new(),
        mode: None,
        source: String::new(),
    }
}

fn nights(outage_from_midnight: Option<i64>) -> Vec<Sample> {
    let mut samples = Vec::new();
    for back in (1..=14).rev() {
        let evening = at(20, 0) - Duration::days(back);
        for step in 0..144 {
            let now = evening + Duration::minutes(step * 5);
            let since_midnight = (now - evening).num_minutes() - 240;
            samples.push(reading(now, outage_from_midnight.is_none_or(|start| since_midnight < start || since_midnight >= 360)));
        }
    }
    samples
}

#[test]
fn the_first_boost_moves_ahead_of_the_usual_outage() {
    let night = at(0, 0).date();
    let four = at(4, 0) + Duration::days(1);
    assert_eq!(boost::first_boost_at(night, &nights(None)), four);
    assert_eq!(boost::first_boost_at(night, &[]), four);
    assert_eq!(boost::first_boost_at(night, &nights(Some(0))), at(23, 25));
    assert_eq!(boost::first_boost_at(night, &nights(Some(60))), at(0, 25) + Duration::days(1));
    let mut short_first = nights(Some(60));
    for sample in &mut short_first {
        if sample.at.hour() == 22 {
            sample.grid_on = Some(false);
        }
    }
    assert_eq!(boost::first_boost_at(night, &short_first), at(0, 25) + Duration::days(1), "an earlier short outage is ignored");
}

fn frost() -> &'static Forecast {
    let hourly = (0..48)
        .map(|hour| HourWeather { at: at(0, 0) + Duration::hours(hour), temp_c: Some(5.0), cloud_pct: Some(10.0), radiation_w_m2: Some(0.0) })
        .collect();
    leak(Forecast { hourly, ..Forecast::default() })
}

struct Boost {
    memory: LoadsMemory,
    config: &'static AutomationConfig,
    history: &'static [Sample],
    grid: bool,
    solar: bool,
    on: bool,
    presses: Vec<(NaiveDateTime, GeyserIntent)>,
}

impl Boost {
    fn new() -> Boost {
        Boost { memory: running_app(), config: leak(rules_config()), history: &[], grid: true, solar: true, on: false, presses: Vec::new() }
    }

    fn input(&self, now: NaiveDateTime) -> LoadsInput<'static> {
        let load = 300.0 + f64::from(now.minute() % 7) + if self.on && self.grid { 800.0 } else { 0.0 };
        let mut input = input(now, 80.0, 0.0, load, Some(frost()), self.config);
        input.daytime = false;
        input.remote_ready = true;
        input.grid_on = Some(self.grid);
        input.solar_mode = self.solar;
        input.battery_w = Some(if self.grid && self.solar { 20.0 } else { -load });
        input.boost = GeyserBoost { enabled: true, below_c: 10.0 };
        input.history = self.history;
        input
    }

    fn run(&mut self, from: NaiveDateTime, to: NaiveDateTime) {
        let mut now = from;
        while now <= to {
            let input = self.input(now);
            let result = step(&mut self.memory, &input);
            if let Some(command) = result.geyser_command {
                self.on = !self.on;
                self.memory.geyser_sent(&command, now, Sent::Pressed);
                self.presses.push((now, command.intent));
            }
            now += Duration::minutes(1);
        }
    }
}

fn tomorrow(hour: u32, minute: u32) -> NaiveDateTime {
    at(hour, minute) + Duration::days(1)
}

#[test]
fn a_very_cold_night_gets_fifteen_minutes_on_the_grid_at_four_and_again_at_six() {
    let mut night = Boost::new();
    night.run(tomorrow(3, 30), tomorrow(4, 40));
    assert_eq!(night.presses.len(), 2, "{:?}", night.presses);
    assert_eq!(night.presses[0].1, GeyserIntent::On(800.0));
    assert_eq!(night.presses[1].1, GeyserIntent::Off);
    let minutes = (night.presses[1].0 - night.presses[0].0).num_minutes();
    assert!((15..=17).contains(&minutes), "{minutes}");
    night.run(tomorrow(5, 40), tomorrow(6, 40));
    assert_eq!(night.presses.len(), 4, "{:?}", night.presses);
    assert!(night.presses[2].0 >= tomorrow(6, 0));
}

#[test]
fn a_boost_never_uses_the_battery() {
    let mut night = Boost::new();
    night.grid = false;
    night.run(tomorrow(3, 50), tomorrow(4, 30));
    assert!(night.presses.is_empty(), "{:?}", night.presses);

    let mut night = Boost::new();
    night.solar = false;
    night.run(tomorrow(3, 58), tomorrow(4, 2));
    assert!(night.presses.is_empty() && night.memory.evening_wants_solar(tomorrow(4, 2)), "Solar mode first");

    let mut night = Boost::new();
    night.run(tomorrow(3, 58), tomorrow(4, 5));
    assert!(night.on);
    night.grid = false;
    night.run(tomorrow(4, 6), tomorrow(4, 8));
    assert!(!night.on, "switched off when the grid drops: {:?}", night.presses);
}

#[test]
fn the_six_oclock_boost_waits_for_the_grid_until_seven() {
    let mut night = Boost::new();
    night.memory.boost.night = Some(at(0, 0).date());
    night.memory.boost.done[0] = true;
    night.grid = false;
    night.run(tomorrow(5, 55), tomorrow(6, 29));
    night.grid = true;
    night.run(tomorrow(6, 30), tomorrow(6, 50));
    assert_eq!(night.presses.len(), 2, "{:?}", night.presses);
    assert!(night.presses[0].0 >= tomorrow(6, 30));

    let mut late = Boost::new();
    late.memory.boost.night = Some(at(0, 0).date());
    late.memory.boost.done[0] = true;
    late.grid = false;
    late.run(tomorrow(5, 55), tomorrow(7, 4));
    late.grid = true;
    late.run(tomorrow(7, 5), tomorrow(7, 30));
    assert!(late.presses.is_empty(), "{:?}", late.presses);
}

#[test]
fn a_boost_moved_before_midnight_runs_then_and_a_recent_evening_top_up_skips_it() {
    let history: &'static [Sample] = leak(nights(Some(0)));
    let mut night = Boost::new();
    night.history = history;
    night.run(at(23, 20), at(23, 59));
    assert_eq!(night.presses.first().map(|(at, _)| *at >= self::at(23, 25)), Some(true), "{:?}", night.presses);
    assert_eq!(night.presses.len(), 2, "{:?}", night.presses);

    let mut topped = Boost::new();
    topped.history = history;
    topped.memory.boost.night = Some(at(0, 0).date());
    topped.memory.boost.evening_finished = Some(at(22, 30));
    topped.run(at(23, 20), at(23, 59));
    assert!(topped.presses.is_empty(), "{:?}", topped.presses);
}

#[test]
fn a_boost_respects_its_switch_dry_run_and_not_today() {
    let cases: [fn(&mut LoadsInput); 4] = [
        |input| input.boost.enabled = false,
        |input| input.boost.below_c = 3.0,
        |input| input.automatic = false,
        |input| input.geyser_skip_on = Some(input.now.date()),
    ];
    for adjust in cases {
        let mut memory = running_app();
        let night = Boost::new();
        for minute in 0..5 {
            let mut input = night.input(tomorrow(4, minute));
            adjust(&mut input);
            assert!(step(&mut memory, &input).geyser_command.is_none());
        }
    }
    assert!(GeyserBoost::first_run(false).enabled);
    assert!(!GeyserBoost::first_run(true).enabled);
}

#[test]
fn a_boost_is_skipped_when_the_water_was_hot_in_the_last_three_hours() {
    let mut night = Boost::new();
    night.memory.last_hot_at = Some(tomorrow(2, 0));
    night.run(tomorrow(3, 30), tomorrow(4, 40));
    assert!(night.presses.is_empty(), "{:?}", night.presses);
    night.run(tomorrow(5, 40), tomorrow(6, 40));
    assert_eq!(night.presses.len(), 2, "{:?}", night.presses);
}

#[test]
fn a_boost_into_a_tank_that_does_not_draw_is_still_switched_off_at_its_end() {
    let mut night = Boost::new();
    let mut now = tomorrow(3, 55);
    while now <= tomorrow(4, 45) {
        let mut input = night.input(now);
        input.load_w = Some(300.0 + f64::from(now.minute() % 7));
        input.battery_w = Some(20.0);
        if let Some(command) = step(&mut night.memory, &input).geyser_command {
            night.memory.geyser_sent(&command, now, Sent::Pressed);
            night.presses.push((now, command.intent));
        }
        now += Duration::minutes(1);
    }
    assert_eq!(night.presses.iter().map(|press| press.1).collect::<Vec<_>>(), vec![GeyserIntent::On(800.0), GeyserIntent::Off], "{:?}", night.presses);
    assert!(!night.memory.geyser_unsure());
    assert_eq!(night.memory.elements.selected, Some((false, false)));
}

#[test]
fn an_off_before_noon_that_is_resumed_leaves_the_noon_run_open() {
    let mut home = Home::rainy();
    home.run((9, 0), (11, 22));
    home.tick(at(11, 24), Some(GeyserRequest::Switch(GeyserIntent::On(800.0))));
    home.run((11, 26), (11, 28));
    home.tick(at(11, 30), Some(GeyserRequest::Switch(GeyserIntent::Off)));
    home.tick(at(11, 31), None);
    let mut resume = day_at(at(11, 32), home.soc, home.pv, home.load(at(11, 32)), home.sky, home.config);
    resume.resume = true;
    assert_eq!(step(&mut home.memory, &resume).status.geyser.held_off_until, None);
    home.run((11, 34), (12, 10));
    assert!(home.on_presses().iter().any(|press| *press >= at(12, 0)), "{:?}", home.presses);
}

#[test]
fn an_off_at_three_gives_the_afternoon_back_after_the_hour_and_never_within_it() {
    let mut home = Home::rainy();
    home.run((9, 0), (14, 58));
    home.tick(at(15, 0), Some(GeyserRequest::Switch(GeyserIntent::Off)));
    home.run((15, 2), (15, 58));
    let during: Vec<_> = home.on_presses().into_iter().filter(|press| *press > at(15, 0) && *press < at(16, 0)).collect();
    assert!(during.is_empty(), "{:?}", home.presses);
    home.run((16, 0), (16, 58));
    assert!(home.on_presses().iter().any(|press| *press >= at(16, 0)), "{:?}", home.presses);
}

fn esp32() -> AutomationConfig {
    AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), dry_run: false, ..config() }
}

fn polled(memory: &mut LoadsMemory, now: NaiveDateTime, pv: f64, load: f64, request: Option<GeyserRequest>, sun: &Forecast, config: &AutomationConfig) -> LoadsStep {
    let mut input = input(now, 100.0, pv, load, Some(sun), config);
    input.remote_ready = true;
    input.geyser_request = request;
    step(memory, &input)
}

#[test]
fn a_start_on_a_sunny_day_is_not_taken_as_a_rainy_day() {
    let config = esp32();
    let sun = sunny(900.0);
    let mut memory = LoadsMemory::default();
    let first = at(12, 0);
    for (index, load) in [400.0, 410.0, 405.0, 415.0, 408.0, 412.0].into_iter().enumerate() {
        let now = first + Duration::seconds(45 * index as i64);
        let result = polled(&mut memory, now, 2600.0, load, None, &sun, &config);
        assert!(!memory.geyser.burst_day, "{now}: no rainy day from readings the app hasn't got yet");
        let note = result.status.geyser.row.note.unwrap_or_default();
        assert!(!note.contains("Rainy") && !note.contains("Cloudy"), "{now}: {note}");
        if let Some(command) = result.geyser_command {
            assert!(matches!(command.intent, GeyserIntent::On(_)));
            return;
        }
    }
    panic!("with good sun the solar rule switches the geyser on");
}

#[test]
fn a_rainy_day_that_never_heated_is_dropped_once_the_sun_is_known_to_be_good() {
    let config = esp32();
    let sun = sunny(900.0);
    let mut memory = LoadsMemory::default();
    memory.geyser.burst_day = true;
    for minute in 0..4 {
        polled(&mut memory, at(11, minute), 2600.0, 400.0 + f64::from(minute), None, &sun, &config);
    }
    assert!(!memory.geyser.burst_day);
}

#[test]
fn a_press_by_hand_right_after_a_start_does_not_wait_for_the_load_to_change() {
    let config = esp32();
    let sun = sunny(800.0);
    let mut memory = LoadsMemory::default();
    let result = polled(&mut memory, at(10, 0), 300.0, 400.0, Some(GeyserRequest::Switch(GeyserIntent::On(800.0))), &sun, &config);
    assert!(result.accepted && result.geyser_command.is_some(), "{:?}", result.refused);
}

#[test]
fn a_load_that_never_changes_stops_holding_the_apps_own_presses_after_a_start() {
    let config = esp32();
    let sun = sunny(900.0);
    let mut memory = LoadsMemory::default();
    let mut pressed_at = None;
    for minute in 0..=12 {
        let result = polled(&mut memory, at(10, minute), 2600.0, 400.0, None, &sun, &config);
        if result.geyser_command.is_some() {
            pressed_at = Some(minute);
            break;
        }
    }
    let pressed_at = pressed_at.expect("a steady load must not block the app for good");
    assert!(i64::from(pressed_at) >= READING_LAG_MINUTES, "one value may be from before the start: {pressed_at}");
}
