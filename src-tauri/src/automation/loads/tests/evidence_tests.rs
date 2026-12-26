use super::*;

struct House {
    memory: LoadsMemory,
    config: &'static AutomationConfig,
    sky: &'static Forecast,
    on: (bool, bool),
    extra: f64,
    night: bool,
    presses: Vec<(NaiveDateTime, GeyserIntent)>,
    notices: Vec<Notice>,
}

impl House {
    fn new(night: bool) -> House {
        House {
            memory: running_app(),
            config: leak(AutomationConfig { enabled: true, water_motor_watts: 750.0, ..rules_config() }),
            sky: leak(sunny(900.0)),
            on: (false, false),
            extra: 0.0,
            night,
            presses: Vec::new(),
            notices: Vec::new(),
        }
    }

    fn input(&self, now: NaiveDateTime) -> LoadsInput<'static> {
        let drawn = f64::from(self.on.0) * 800.0 + f64::from(self.on.1) * 1200.0;
        let load = 250.0 + f64::from(now.minute() % 5) + drawn + self.extra;
        let daytime = !self.night && now.hour() >= 8 && now.hour() < 17;
        let mut input = day_at(now, 80.0, if daytime { 1500.0 } else { 0.0 }, load, self.sky, self.config);
        input.daytime = daytime;
        input.sunset = now.date().and_hms_opt(17, 0, 0).unwrap();
        input
    }

    fn tick(&mut self, now: NaiveDateTime, request: Option<GeyserRequest>) -> LoadsStep {
        let mut input = self.input(now);
        input.geyser_request = request;
        let result = step(&mut self.memory, &input);
        self.notices.extend(result.notify.iter().cloned());
        if let Some(command) = &result.geyser_command {
            for button in &command.buttons {
                match button {
                    Button::W800 => self.on.0 = !self.on.0,
                    Button::W1200 => self.on.1 = !self.on.1,
                    _ => {}
                }
            }
            self.memory.geyser_sent(command, now, Sent::Pressed);
            self.presses.push((now, command.intent));
        }
        result
    }

    fn run(&mut self, from: NaiveDateTime, to: NaiveDateTime) {
        let mut now = from;
        while now <= to {
            self.tick(now, None);
            now += Duration::minutes(2);
        }
    }

    fn asks(&self) -> usize {
        self.notices.iter().filter(|notice| notice.body == belief::UNSURE_ASK || notice.body.starts_with("Is the geyser on?")).count()
    }
}

#[test]
fn a_hand_run_after_a_confirmed_off_at_night_lasts_its_whole_time() {
    let mut house = House::new(true);
    house.memory.geyser.off_known_at = Some(at(18, 0));
    house.memory.elements.set((false, false), at(18, 0), "checked on the battery".into());
    house.run(at(18, 50), at(18, 58));
    house.tick(at(19, 0), Some(GeyserRequest::Switch(GeyserIntent::On(800.0))));
    house.run(at(19, 2), at(19, 14));
    assert_eq!(house.presses.len(), 1, "{:?}", house.presses);
    house.run(at(19, 16), at(19, 50));
    assert_eq!(house.presses.len(), 2, "{:?}", house.presses);
    assert_eq!(house.on, (false, false));
}

#[test]
fn a_night_button_press_while_unsure_is_timed_too() {
    let mut house = House::new(true);
    house.memory.elements.doubt(at(19, 0), "test".into());
    house.run(at(19, 0), at(19, 2));
    house.tick(at(19, 4), Some(GeyserRequest::Toggle(Button::W800)));
    assert_eq!(house.memory.geyser.run_end, Some(at(19, 19)));
}

#[test]
fn an_unrelated_load_never_rewrites_a_settled_belief() {
    let mut house = House::new(false);
    house.memory.elements.set((false, true), at(14, 0), "the app pressed 1200 W".into());
    house.memory.elements.hot = true;
    house.memory.geyser_heated_at = Some(at(14, 0));
    house.memory.last_hot_at = Some(at(14, 0));
    house.memory.geyser_delivered_wh = 3500.0;
    house.run(at(14, 30), at(14, 38));
    house.extra = 800.0;
    house.run(at(14, 40), at(14, 48));
    house.extra = 0.0;
    house.run(at(14, 50), at(15, 10));
    assert_eq!(house.memory.elements.selected, Some((false, true)));
    assert!(!house.memory.geyser_unsure());
    assert_eq!(house.asks(), 0, "a short load is ignored");
}

#[test]
fn an_unrelated_load_does_not_end_unsure() {
    let mut house = House::new(true);
    house.memory.elements.doubt(at(21, 0), "test".into());
    house.run(at(21, 0), at(21, 8));
    house.extra = 1200.0;
    house.run(at(21, 10), at(21, 30));
    assert!(house.memory.geyser_unsure());
    assert!(house.presses.is_empty());
}

#[test]
fn a_geyser_sized_load_nobody_explains_is_asked_about_after_ten_minutes() {
    let mut house = House::new(true);
    house.memory.elements.set((false, false), at(20, 0), "off".into());
    house.run(at(21, 0), at(21, 8));
    house.extra = 1200.0;
    house.run(at(21, 10), at(21, 18));
    assert!(!house.memory.geyser_unsure());
    house.run(at(21, 20), at(21, 24));
    assert!(house.memory.geyser_unsure());
    assert_eq!(house.asks(), 1);
    assert_eq!(house.memory.elements.selected, Some((false, false)));
    assert!(house.presses.is_empty());
}

#[test]
fn three_hours_without_room_for_an_element_settle_unsure_as_off() {
    let mut house = House::new(true);
    house.memory.elements.doubt(at(10, 0), "test".into());
    house.run(at(18, 0), at(20, 50));
    assert!(house.memory.geyser_unsure());
    house.run(at(20, 52), at(21, 10));
    assert!(!house.memory.geyser_unsure());
    assert_eq!(house.memory.elements.selected, Some((false, false)));
    assert!(house.presses.is_empty());

    let mut cut = House::new(true);
    cut.memory.elements.doubt(at(10, 0), "test".into());
    let mut now = at(18, 0);
    while now <= at(22, 0) {
        let mut input = cut.input(now);
        input.smart_load_on = true;
        step(&mut cut.memory, &input);
        now += Duration::minutes(5);
    }
    assert!(cut.memory.geyser_unsure(), "no power to the geyser proves nothing");
}

#[test]
fn an_unsure_geyser_is_asked_about_again_once_a_day_when_heating_is_due() {
    let mut house = House::new(false);
    house.memory.elements.doubt(at(10, 0), "test".into());
    house.extra = 900.0;
    house.run(at(10, 0), at(10, 0) + Duration::days(2));
    assert!(house.memory.geyser_unsure());
    assert_eq!(house.asks(), 3, "{:?}", house.notices);
    assert!(house.presses.is_empty());
}

#[test]
fn an_off_press_that_switches_an_element_on_is_corrected_once_and_then_asked_about() {
    let off = GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] };
    let mut house = House::new(true);
    house.run(at(21, 0), at(21, 8));
    house.memory.elements.set((true, false), at(21, 8), "believed on".into());
    house.on = (true, false);
    house.memory.geyser_sent(&off, at(21, 10), Sent::Pressed);
    house.run(at(21, 12), at(21, 30));
    assert_eq!(house.presses.len(), 1, "{:?}", house.presses);
    assert_eq!(house.on, (false, false));
    assert_eq!(house.memory.elements.selected, Some((false, false)));
    assert!(!house.memory.geyser_unsure());

    let mut stubborn = House::new(true);
    stubborn.run(at(21, 0), at(21, 8));
    stubborn.memory.geyser_sent(&off, at(21, 10), Sent::Pressed);
    stubborn.on = (true, false);
    let mut now = at(21, 12);
    while now <= at(21, 40) {
        stubborn.tick(now, None);
        stubborn.on = (true, false);
        now += Duration::minutes(2);
    }
    assert_eq!(stubborn.presses.len(), 1, "{:?}", stubborn.presses);
    assert!(stubborn.memory.geyser_unsure());
}

fn restarted(memory: &LoadsMemory, saved_at: NaiveDateTime, now: NaiveDateTime) -> LoadsMemory {
    let text = serde_json::to_string(&memory.saved_day(saved_at).unwrap()).unwrap();
    let mut after = running_app();
    after.restore_day(serde_json::from_str(&text).unwrap(), now);
    after
}

#[test]
fn a_restart_keeps_hot_off_and_unsure_even_over_midnight() {
    let mut house = House::new(false);
    house.memory.day = Some(at(11, 0).date());
    house.memory.elements.set((true, false), at(11, 0), "pressed".into());
    house.memory.elements.hot = true;
    for now in [at(11, 30), at(9, 0) + Duration::days(1)] {
        let after = restarted(&house.memory, at(11, 0), now);
        assert_eq!((after.elements.selected, after.elements.hot, after.elements.unsure), (Some((true, false)), true, false));
    }
    house.memory.elements.doubt(at(11, 0), "test".into());
    let after = restarted(&house.memory, at(11, 0), at(9, 0) + Duration::days(1));
    assert!(after.elements.unsure);
}

#[test]
fn a_load_that_contradicts_the_restored_state_ends_in_a_question() {
    let mut house = House::new(false);
    house.memory.day = Some(at(10, 0).date());
    house.memory.elements.set((true, false), at(10, 0), "pressed".into());
    house.memory.detector.running.insert(LoadKind::Geyser, Running { watts: 800.0, since: at(10, 0) });
    let mut heating = House { memory: restarted(&house.memory, at(10, 0), at(11, 0)), ..House::new(false) };
    heating.run(at(11, 0), at(11, 4));
    assert!(heating.memory.geyser_unsure());
    assert_eq!(heating.asks(), 1);

    house.memory.detector.running.clear();
    house.memory.elements.set((false, false), at(10, 0), "off".into());
    let mut off = House { memory: restarted(&house.memory, at(10, 0), at(19, 0)), extra: 1200.0, ..House::new(true) };
    off.run(at(19, 0), at(19, 20));
    assert!(off.memory.geyser_unsure());
    assert!(off.presses.is_empty());
}

#[test]
fn saying_it_is_on_with_hot_water_and_no_draw_is_taken_as_on_but_hot() {
    let mut house = House::new(false);
    house.memory.last_hot_at = Some(at(9, 0));
    let edit = vec![LoadEdit { load: LoadKind::Geyser, state: EditState::On, watts: Some(800.0), kwh: None, soc: None }];
    let mut input = house.input(at(10, 0));
    input.edits = &edit;
    step(&mut house.memory, &input);
    house.run(at(10, 2), at(10, 12));
    assert!(house.memory.elements.hot && !house.memory.geyser_unsure());
    assert_eq!(house.memory.elements.selected, Some((true, false)));
    assert!(house.notices.iter().all(|notice| !notice.body.contains("isn't drawing")));
}
