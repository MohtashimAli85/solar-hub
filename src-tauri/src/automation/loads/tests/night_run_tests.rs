use super::*;
use crate::geyser::lease::{Action, Fired, Input, Lease, Mask, Outcome};
use crate::geyser::RemoteStatus;

fn night_config() -> AutomationConfig {
    AutomationConfig { enabled: true, dry_run: false, geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() }
}

struct Night {
    memory: LoadsMemory,
    config: &'static AutomationConfig,
    on: (bool, bool),
    grid: bool,
    solar_mode: bool,
    evening: bool,
    battery_check: bool,
    sent: Sent,
    hidden_until: Option<NaiveDateTime>,
    thermostat_at: Option<NaiveDateTime>,
    done_today: bool,
    shift: i64,
    gate: fn(&mut LoadsInput<'static>),
    presses: Vec<(NaiveDateTime, GeyserIntent, Vec<Button>)>,
    notices: Vec<Notice>,
}

impl Night {
    fn new() -> Night {
        Night {
            memory: running_app(),
            config: leak(night_config()),
            on: (false, false),
            grid: true,
            solar_mode: false,
            evening: false,
            battery_check: true,
            sent: Sent::Pressed,
            hidden_until: None,
            thermostat_at: None,
            done_today: false,
            shift: 0,
            gate: |_| {},
            presses: Vec::new(),
            notices: Vec::new(),
        }
    }

    fn heating(&self, now: NaiveDateTime) -> bool {
        self.hidden_until.is_none_or(|until| now >= until) && self.thermostat_at.is_none_or(|at| now < at)
    }

    fn actual(&self, now: NaiveDateTime) -> f64 {
        let geyser = if self.thermostat_at.is_none_or(|at| now < at) { f64::from(self.on.0) * 800.0 + f64::from(self.on.1) * 1200.0 } else { 0.0 };
        300.0 + f64::from(now.minute() % 7) + geyser
    }

    fn load(&self, now: NaiveDateTime) -> f64 {
        if self.heating(now) { self.actual(now) } else { 300.0 + f64::from(now.minute() % 7) }
    }

    fn input(&self, now: NaiveDateTime) -> LoadsInput<'static> {
        let mut night = input(now, 80.0, 0.0, self.load(now), None, self.config);
        night.daytime = false;
        night.remote_ready = true;
        night.grid_on = Some(self.grid);
        night.solar_mode = self.solar_mode;
        night.battery_w = Some(if self.grid && self.solar_mode { 20.0 } else { -self.load(now) });
        night.topups = TopUpInput { evening: self.evening, ..TopUpInput::default() };
        if self.done_today {
            night.geyser_done_on = Some(now.date());
        }
        (self.gate)(&mut night);
        night
    }

    fn press(&mut self, command: &GeyserCommand, now: NaiveDateTime) {
        let before_w = self.actual(now);
        for button in command.buttons.iter().filter(|_| self.sent != Sent::Failed) {
            match button {
                Button::W800 => self.on.0 = !self.on.0,
                Button::W1200 => self.on.1 = !self.on.1,
                _ => {}
            }
        }
        self.memory.geyser_sent(command, now, self.sent);
        self.presses.push((now, command.intent, command.buttons.clone()));
        if self.battery_check {
            let check = BatteryCheck { before_w, after_w: self.actual(now) };
            if let Some(message) = self.memory.geyser_battery_checked(command, check, now, self.config) {
                self.notices.push(Notice::info(GEYSER_TITLE, message));
            }
        }
    }

    fn tick(&mut self, now: NaiveDateTime, request: Option<GeyserRequest>) -> LoadsStep {
        let now = now + Duration::days(self.shift);
        let mut input = self.input(now);
        input.geyser_request = request;
        let result = step(&mut self.memory, &input);
        self.notices.extend(result.notify.clone());
        if let Some(command) = result.geyser_command.clone() {
            self.press(&command, now);
        }
        result
    }

    fn run(&mut self, from: (u32, u32), to: (u32, u32)) {
        let day = |time: (u32, u32)| at(time.0, time.1) + Duration::days(i64::from(time.0 < 12));
        let mut now = day(from);
        while now <= day(to) {
            self.tick(now, None);
            now += Duration::minutes(2);
        }
    }

    fn switch_on(&mut self, now: NaiveDateTime, watts: f64) -> LoadsStep {
        self.tick(now, Some(GeyserRequest::Switch(GeyserIntent::On(watts))))
    }

    fn offs(&self) -> Vec<NaiveDateTime> {
        self.presses.iter().filter(|(_, intent, _)| *intent == GeyserIntent::Off).map(|(at, _, _)| *at).collect()
    }

    fn asks(&self) -> usize {
        self.notices.iter().filter(|notice| notice.importance == Importance::Action && notice.body.contains("say what the geyser is doing")).count()
    }

    fn note(&mut self, now: NaiveDateTime) -> String {
        self.tick(now, None).status.geyser.row.note.unwrap_or_default()
    }

    fn restart(&mut self, saved_at: NaiveDateTime, back_at: NaiveDateTime) {
        let day = serde_json::to_string(&self.memory.saved_day(saved_at).unwrap()).unwrap();
        let mut memory = running_app();
        memory.restore(self.memory.saved(saved_at), back_at);
        assert!(memory.restore_day(serde_json::from_str(&day).unwrap(), back_at));
        self.memory = memory;
    }
}

#[test]
fn a_manual_on_at_night_is_accepted_and_the_app_switches_it_off_after_15_minutes() {
    for (grid, solar_mode) in [(true, false), (true, true), (false, false)] {
        let mut night = Night::new();
        night.grid = grid;
        night.solar_mode = solar_mode;
        night.run((22, 50), (22, 58));
        let result = night.switch_on(at(23, 0), 800.0);
        assert_eq!(result.geyser_command, Some(GeyserCommand { intent: GeyserIntent::On(800.0), buttons: vec![Button::W800] }));
        assert!(result.notify.iter().all(|notice| !notice.body.contains("doesn't run at night")));
        assert_eq!(night.memory.geyser.run_end, Some(at(23, 15)));
        night.run((23, 2), (23, 12));
        assert_eq!(night.presses.len(), 1, "nothing else is pressed during the run: {:?}", night.presses);
        assert!(night.on.0);
        assert_eq!(night.note(at(23, 14)), "On by hand until 11:15 PM.");
        night.run((23, 16), (23, 50));
        let offs = night.offs();
        assert_eq!(offs.len(), 1, "{:?}", night.presses);
        assert!(offs[0] >= at(23, 15) && offs[0] <= at(23, 21), "{}", offs[0]);
        assert_eq!(night.on, (false, false));
        night.run((23, 52), (23, 59));
        night.run((0, 0), (2, 0));
        assert_eq!(night.presses.len(), 2, "{:?}", night.presses);
        assert!(night.memory.geyser.run_end.is_none());
    }
}

#[test]
fn a_manual_off_ends_a_night_run_at_once() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    night.switch_on(at(23, 0), 1200.0);
    night.run((23, 2), (23, 10));
    let result = night.tick(at(23, 12), Some(GeyserRequest::Switch(GeyserIntent::Off)));
    assert_eq!(result.geyser_command, Some(GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W1200] }));
    assert!(night.memory.geyser.run_end.is_none());
    assert_eq!(night.on, (false, false));
    night.run((23, 14), (23, 59));
    assert_eq!(night.presses.len(), 2, "no second off at the old deadline: {:?}", night.presses);
}

#[test]
fn an_element_button_at_night_switches_on_and_keeps_the_first_15_minutes() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    let first = night.tick(at(23, 0), Some(GeyserRequest::Toggle(Button::W1200)));
    assert_eq!(first.geyser_command, Some(GeyserCommand { intent: GeyserIntent::On(1200.0), buttons: vec![Button::W1200] }));
    assert_eq!(night.memory.geyser.run_end, Some(at(23, 15)));
    night.run((23, 2), (23, 8));
    let second = night.tick(at(23, 10), Some(GeyserRequest::Toggle(Button::W800)));
    assert_eq!(second.geyser_command, Some(GeyserCommand { intent: GeyserIntent::On(2000.0), buttons: vec![Button::W800] }));
    assert_eq!(night.memory.geyser.run_end, Some(at(23, 15)), "the second element doesn't extend the run");
    night.run((23, 12), (23, 14));
    assert_eq!(night.presses.len(), 2, "{:?}", night.presses);
    night.run((23, 16), (23, 50));
    assert_eq!(night.on, (false, false), "both elements go off at the original deadline");
    assert_eq!(night.offs().len(), 1);
}

#[test]
fn an_element_button_that_switches_an_element_off_works_at_night_and_ends_the_run() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    night.tick(at(23, 0), Some(GeyserRequest::Toggle(Button::W1200)));
    night.run((23, 2), (23, 10));
    let off = night.tick(at(23, 12), Some(GeyserRequest::Toggle(Button::W1200)));
    assert_eq!(off.geyser_command, Some(GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W1200] }));
    assert!(night.memory.geyser.run_end.is_none());
    night.run((23, 14), (23, 59));
    assert_eq!(night.presses.len(), 2);
    assert_eq!(night.on, (false, false));
}

#[test]
fn taking_one_of_two_elements_off_keeps_the_other_until_the_deadline() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    night.switch_on(at(23, 0), 2000.0);
    night.run((23, 2), (23, 8));
    let down = night.tick(at(23, 10), Some(GeyserRequest::Toggle(Button::W800)));
    assert_eq!(down.geyser_command.map(|command| command.intent), Some(GeyserIntent::On(1200.0)));
    assert_eq!(night.memory.geyser.run_end, Some(at(23, 15)));
    night.run((23, 12), (23, 50));
    assert_eq!(night.on, (false, false));
}

#[test]
fn the_idle_tonight_cleanup_leaves_a_fresh_run_alone_even_before_the_load_shows_it() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    night.hidden_until = Some(at(23, 8));
    night.switch_on(at(23, 0), 800.0);
    night.run((23, 2), (23, 14));
    assert_eq!(night.presses.len(), 1, "{:?}", night.presses);
    assert!(night.memory.detector.running(LoadKind::Geyser).is_some(), "the load shows it from 23:08");
    night.run((23, 16), (23, 50));
    assert_eq!(night.offs().len(), 1);
}

#[test]
fn the_thermostat_cutting_out_ends_the_run_and_the_element_is_switched_off_once() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    night.memory.geyser.night_off_at = Some(at(19, 0).date());
    night.memory.geyser_delivered_wh = 2700.0;
    night.switch_on(at(23, 0), 800.0);
    night.thermostat_at = Some(at(23, 8));
    night.run((23, 2), (23, 30));
    assert_eq!(night.presses.len(), 1, "no tidy-up press after the thermostat: {:?}", night.presses);
    night.run((23, 32), (23, 59));
    let ons = night.presses.iter().filter(|(_, intent, _)| matches!(intent, GeyserIntent::On(_))).count();
    assert_eq!(ons, 1, "{:?}", night.presses);
    assert_eq!(night.offs().len(), 1, "{:?}", night.presses);
    assert!(night.offs()[0] >= at(23, 38), "{}", night.offs()[0]);
    assert!(night.memory.geyser.run_end.is_none());
}

#[test]
fn an_unconfirmed_press_that_never_shows_on_the_load_is_never_followed_by_a_blind_off() {
    let mut night = Night::new();
    night.sent = Sent::Unsure;
    night.battery_check = false;
    night.hidden_until = Some(at(3, 0) + Duration::days(1));
    night.run((22, 50), (22, 58));
    night.switch_on(at(23, 0), 800.0);
    night.run((23, 2), (23, 59));
    night.run((0, 0), (2, 0));
    assert_eq!(night.presses.len(), 1, "no automatic press while the level is unknown: {:?}", night.presses);
    assert_eq!(night.asks(), 1, "{:?}", night.notices);
    assert!(night.memory.geyser.run_end.is_none());
}

#[test]
fn an_unconfirmed_press_that_the_load_does_show_is_switched_off_at_the_deadline_by_what_the_load_shows() {
    let mut night = Night::new();
    night.sent = Sent::Unsure;
    night.battery_check = false;
    night.run((22, 50), (22, 58));
    night.switch_on(at(23, 0), 800.0);
    night.run((23, 2), (23, 12));
    assert_eq!(night.presses.len(), 1, "{:?}", night.presses);
    night.run((23, 16), (23, 50));
    let offs = night.offs();
    assert!(!offs.is_empty() && offs[0] >= at(23, 15), "{:?}", night.presses);
    assert_eq!(night.on, (false, false));
}

#[test]
fn a_press_the_esp32_never_answered_leaves_no_run_to_switch_off() {
    let mut night = Night::new();
    night.sent = Sent::Failed;
    night.battery_check = false;
    night.run((22, 50), (22, 58));
    night.switch_on(at(23, 0), 800.0);
    assert!(night.memory.geyser.run_end.is_none());
    night.run((23, 2), (23, 59));
    assert_eq!(night.presses.len(), 1, "{:?}", night.presses);
}

#[test]
fn a_restart_in_the_middle_of_a_night_run_keeps_its_deadline() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    night.switch_on(at(23, 0), 800.0);
    night.run((23, 2), (23, 8));
    night.restart(at(23, 8), at(23, 10));
    assert_eq!(night.memory.geyser.run_end, Some(at(23, 15)));
    night.run((23, 10), (23, 14));
    assert_eq!(night.presses.len(), 1, "{:?}", night.presses);
    night.run((23, 16), (23, 50));
    assert_eq!(night.offs().len(), 1, "{:?}", night.presses);
    assert_eq!(night.on, (false, false));
}

#[test]
fn a_restart_long_after_the_deadline_still_ends_the_run() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    night.switch_on(at(23, 0), 800.0);
    night.run((23, 2), (23, 14));
    night.restart(at(23, 14), at(23, 45));
    assert_eq!(night.memory.geyser.run_end, Some(at(23, 15)));
    night.run((23, 45), (23, 59));
    assert_eq!(night.offs().len(), 1, "{:?}", night.presses);
    assert_eq!(night.on, (false, false));
}

#[test]
fn a_restart_after_the_deadline_with_the_level_still_known_switches_it_off_at_once() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    night.switch_on(at(23, 0), 800.0);
    night.run((23, 2), (23, 12));
    night.restart(at(23, 12), at(23, 26));
    night.run((23, 26), (23, 59));
    assert_eq!(night.on, (false, false), "{:?}", night.presses);
    assert_eq!(night.offs().len(), 1, "{:?}", night.presses);
}

#[test]
fn a_restart_after_midnight_still_knows_about_the_run() {
    let mut night = Night::new();
    night.run((23, 40), (23, 48));
    night.switch_on(at(23, 50), 800.0);
    let saved = night.memory.saved_day(at(23, 52)).unwrap();
    let mut memory = running_app();
    assert!(memory.restore_day(saved, at(0, 5) + Duration::days(1)));
    assert_eq!(memory.geyser.run_end, Some(at(23, 50) + Duration::minutes(15)));
    assert!(!memory.elements.unsure);
    assert_eq!(memory.elements.selected, Some((true, false)), "as it was before the restart");
}

#[test]
fn a_saved_day_from_before_this_change_still_loads() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    let mut value = serde_json::to_value(night.memory.saved_day(at(22, 58)).unwrap()).unwrap();
    let geyser = value.get_mut("geyser").unwrap().as_object_mut().unwrap();
    geyser.remove("night_until");
    geyser.insert("night_hold".into(), serde_json::json!(true));
    let saved: SavedDay = serde_json::from_value(value).unwrap();
    let mut memory = running_app();
    assert!(memory.restore_day(saved, at(23, 0)));
    assert!(memory.geyser.run_end.is_none());
}

fn board(armed: &str, left: u64) -> RemoteStatus {
    RemoteStatus { auto_off_supported: true, auto_off_armed: !armed.is_empty(), auto_off_buttons: armed.into(), auto_off_s_left: Some(left), ..RemoteStatus::default() }
}

fn plan(memory: &LoadsMemory, now: NaiveDateTime, board: &RemoteStatus, config: &AutomationConfig) -> Option<Action> {
    Lease::default()
        .plan(&Input { now, night: true, board: Some(board), belief: memory.lease_belief(now, config), own_pressed: Mask::NONE, evening_run: false })
        .action
}

const LOW: Mask = Mask::of(true, false);

#[test]
fn the_lease_is_armed_once_the_night_press_is_confirmed_and_is_never_renewed_past_the_end() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    night.switch_on(at(23, 0), 800.0);
    let config = night.config;
    assert!(night.memory.lease_belief(at(23, 1), &config).confirmed);
    assert_eq!(plan(&night.memory, at(23, 1), &board("", 0), config), Some(Action::Arm { mask: LOW, minutes: 20 }));
    night.run((23, 2), (23, 8));
    assert_eq!(plan(&night.memory, at(23, 9), &board("800", 300), config), Some(Action::Arm { mask: LOW, minutes: 12 }));
    let end = at(23, 21);
    for (now, minutes) in [(at(23, 10), 11), (at(23, 15), 6), (at(23, 20), 1)] {
        let renewed = plan(&night.memory, now, &board("800", 200), &config);
        assert_eq!(renewed, Some(Action::Arm { mask: LOW, minutes }), "{now}");
        assert!(now + Duration::minutes(i64::from(minutes)) <= end + Duration::minutes(1));
    }
    assert_eq!(plan(&night.memory, at(23, 15), &board("800", 1200), config), Some(Action::Arm { mask: LOW, minutes: 6 }), "a longer timer is shortened to the end");
    assert_eq!(plan(&night.memory, at(23, 15), &board("800", 360), config), None, "already ends at the end: not renewed again");
    assert_eq!(plan(&night.memory, at(23, 22), &board("800", 30), config), None, "past the end nothing renews it");
    assert_eq!(plan(&night.memory, at(23, 22), &board("", 0), config), None, "and nothing arms it afresh");
}

#[test]
fn a_firing_of_the_esp32_timer_ends_a_night_run_cleanly() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    night.switch_on(at(23, 0), 800.0);
    night.run((23, 2), (23, 14));
    night.on = (false, false);
    let fired = Fired { outcome: Outcome::Pressed, mask: LOW, at: at(23, 20), age_known: true };
    let mut quiet = night.input(at(23, 21));
    quiet.auto_off = Some(fired);
    step(&mut night.memory, &quiet);
    assert!(night.memory.geyser.run_end.is_none());
    assert_eq!(night.memory.elements.selected, Some((false, false)));
    night.run((23, 22), (23, 59));
    assert_eq!(night.presses.len(), 1, "the app doesn't press an element that the timer already switched off: {:?}", night.presses);
}

#[test]
fn the_automation_never_starts_the_geyser_at_night_by_itself() {
    let mut night = Night::new();
    night.done_today = true;
    night.run((19, 0), (23, 58));
    night.run((0, 0), (5, 0));
    assert!(night.presses.is_empty(), "{:?}", night.presses);
}

#[test]
fn a_manual_run_wins_over_the_evening_top_up_while_it_is_on() {
    let mut night = Night::new();
    night.evening = true;
    night.solar_mode = true;
    night.run((21, 10), (21, 22));
    night.switch_on(at(21, 25), 800.0);
    assert_eq!(night.memory.geyser.run_end, Some(at(21, 40)));
    night.run((21, 27), (21, 39));
    assert_eq!(night.presses.len(), 1, "the evening top-up neither presses nor stops it: {:?}", night.presses);
    assert!(night.on.0);
    night.run((21, 41), (21, 50));
    let off = night.offs()[0];
    assert!(off >= at(21, 40) && off <= at(21, 46), "{off}");
    let evening = &night.memory.geyser.topups.evening;
    assert!(!evening.done && !evening.yielded, "the evening run is not broken by it: {evening:?}");
}

#[test]
fn a_manual_run_on_top_of_a_running_evening_top_up_is_not_stepped_down_by_it() {
    let mut night = Night::new();
    night.evening = true;
    night.solar_mode = true;
    night.run((21, 28), (21, 38));
    assert!(night.on.0, "the evening top-up started it: {:?}", night.presses);
    let result = night.switch_on(at(21, 40), 2000.0);
    assert_eq!(result.geyser_command.map(|command| command.buttons), Some(vec![Button::W1200]));
    night.run((21, 42), (21, 54));
    assert_eq!(night.on, (true, true), "{:?}", night.presses);
    night.run((21, 56), (22, 4));
    let off = night.offs()[0];
    assert!(off >= at(21, 55) && off <= at(21, 57), "the run ended at its deadline: {:?}", night.presses);
    assert_eq!(night.presses[1].1, GeyserIntent::On(2000.0));
}

#[test]
fn a_manual_off_in_the_evening_window_holds_the_top_up_for_the_hour_only() {
    let mut night = Night::new();
    night.evening = true;
    night.solar_mode = true;
    night.run((21, 10), (21, 22));
    night.switch_on(at(21, 25), 800.0);
    night.run((21, 27), (21, 32));
    night.tick(at(21, 34), Some(GeyserRequest::Switch(GeyserIntent::Off)));
    night.run((21, 36), (22, 32));
    assert_eq!(night.on, (false, false), "{:?}", night.presses);
    assert_eq!(night.presses.len(), 2, "{:?}", night.presses);
    night.run((22, 34), (22, 38));
    assert_eq!(night.presses.len(), 3, "the window still has ten minutes: {:?}", night.presses);
}

#[test]
fn outside_winter_a_manual_night_run_is_still_switched_off_at_its_deadline() {
    let mut night = Night::new();
    night.config = leak(AutomationConfig { geyser_winter_only: true, ..night_config() });
    night.shift = 200;
    night.run((22, 50), (22, 58));
    night.switch_on(at(23, 0), 800.0);
    night.run((23, 2), (23, 12));
    assert_eq!(night.presses.len(), 1, "{:?}", night.presses);
    night.run((23, 16), (23, 50));
    let offs = night.offs();
    assert_eq!(offs.len(), 1, "{:?}", night.presses);
    assert!(offs[0] >= at(23, 15) + Duration::days(200), "{}", offs[0]);
    assert_eq!(night.on, (false, false));
}

fn minutes(night: &mut Night, now: NaiveDateTime, watts: f64, minutes: u32) -> LoadsStep {
    night.tick(now, Some(GeyserRequest::For { watts, minutes }))
}

fn nothing_may_press(night: &mut Night, config: AutomationConfig, gate: fn(&mut LoadsInput<'static>)) {
    night.config = leak(config);
    night.gate = gate;
}

#[test]
fn a_manual_night_on_is_switched_off_even_when_nothing_else_may_press() {
    let gated: fn(&mut LoadsInput<'static>) = |input| {
        input.remote_ready = false;
        input.end_ready = true;
    };
    let no_ai: fn(&mut LoadsInput<'static>) = |input| {
        input.automatic = false;
        input.end_ready = true;
    };
    let cases: [(&str, AutomationConfig, fn(&mut LoadsInput<'static>)); 4] = [
        ("automation off, or a held phone", AutomationConfig { enabled: false, ..night_config() }, gated),
        ("dry run", AutomationConfig { dry_run: true, ..night_config() }, gated),
        ("switch automatically off", AutomationConfig { geyser_auto_control: false, ..night_config() }, gated),
        ("no AI provider", night_config(), no_ai),
    ];
    for (case, config, gate) in cases {
        let mut night = Night::new();
        nothing_may_press(&mut night, config, gate);
        night.run((22, 50), (22, 58));
        night.switch_on(at(23, 0), 800.0);
        night.run((23, 2), (23, 40));
        assert_eq!(night.on, (false, false), "{case}: {:?}", night.presses);
        assert_eq!(night.presses.len(), 2, "{case}: {:?}", night.presses);
        assert!(night.offs()[0] >= at(23, 15) && night.offs()[0] <= at(23, 18), "{case}: {:?}", night.presses);
        assert!(!night.memory.family_run(), "{case}");
    }
}

#[test]
fn a_timed_run_at_night_lasts_what_was_asked_and_never_more_than_fifteen_minutes() {
    for (asked, lasts) in [(5, 5), (10, 10), (180, 15)] {
        let mut night = Night::new();
        night.run((22, 50), (22, 58));
        let result = minutes(&mut night, at(23, 0), 800.0, asked);
        assert!(result.accepted && result.refused.is_none());
        assert_eq!(night.memory.geyser.run_end, Some(at(23, 0) + Duration::minutes(lasts)));
        night.run((23, 2), (23, 40));
        assert_eq!(night.offs().len(), 1, "{asked}: {:?}", night.presses);
        let off = night.offs()[0];
        assert!(off >= at(23, 0) + Duration::minutes(lasts) && off <= at(23, 0) + Duration::minutes(lasts + 3), "{asked}: {off}");
        assert_eq!(night.on, (false, false));
    }
}

#[test]
fn a_time_on_a_geyser_already_on_only_sets_its_end_and_says_until_when() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    night.switch_on(at(23, 0), 800.0);
    night.run((23, 2), (23, 6));
    let result = minutes(&mut night, at(23, 8), 800.0, 5);
    assert!(result.accepted && result.geyser_command.is_none() && result.refused.is_none(), "{:?}", result.notify);
    assert_eq!(result.status.geyser.run_until, Some(at(23, 13)));
    assert_eq!(night.memory.lease_belief(at(23, 8), night.config).run_until, Some(at(23, 13)), "the ESP32's backup follows");
    night.run((23, 10), (23, 30));
    assert_eq!(night.offs().len(), 1, "{:?}", night.presses);
}

#[test]
fn a_run_survives_a_restart_with_its_length() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    minutes(&mut night, at(23, 0), 800.0, 10);
    night.run((23, 2), (23, 4));
    night.restart(at(23, 4), at(23, 6));
    assert_eq!((night.memory.geyser.run_end, night.memory.geyser.run_minutes), (Some(at(23, 10)), 10));
    night.run((23, 6), (23, 30));
    assert_eq!(night.offs().len(), 1, "{:?}", night.presses);
    assert_eq!(night.on, (false, false));
}

#[test]
fn a_run_that_ended_while_the_app_slept_past_the_backup_is_never_switched_off_blind() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    night.thermostat_at = Some(at(23, 1));
    night.hidden_until = Some(at(3, 0) + Duration::days(1));
    night.battery_check = false;
    minutes(&mut night, at(23, 0), 800.0, 15);
    night.memory.geyser.pending = None;
    night.memory.geyser.run_day = true;
    night.memory.geyser.run_end = Some(at(23, 15));
    let before = night.presses.len();
    night.run((1, 0), (1, 20));
    assert_eq!(night.presses.len(), before, "{:?}", night.presses);
    assert!(night.memory.geyser.run_end.is_none());
}

#[test]
fn an_off_press_the_esp32_never_takes_is_tried_three_times_then_asked_for_by_hand() {
    let mut night = Night::new();
    night.run((22, 50), (22, 58));
    night.battery_check = false;
    minutes(&mut night, at(23, 0), 800.0, 5);
    night.thermostat_at = Some(at(23, 2));
    night.sent = Sent::Failed;
    night.run((23, 2), (23, 59));
    assert!((1..=4).contains(&night.offs().len()), "{:?}", night.presses);
    assert!(night.notices.iter().any(|notice| notice.importance == Importance::Action && notice.body.contains("switch it off on the panel")));
    assert!(!night.memory.family_run());
}

#[test]
fn a_press_the_engine_refuses_says_why_and_an_accepted_one_clears_it() {
    let mut night = Night::new();
    night.memory.geyser.readings_seen = 0;
    let on = night.switch_on(at(23, 0), 800.0);
    assert!(on.accepted && on.refused.is_none(), "a press by hand does not wait after a start: {:?}", on.refused);
    night.run((23, 2), (23, 2));
    let again = night.switch_on(at(23, 4), 800.0);
    assert!(again.refused.as_deref().is_some_and(|why| why.contains("already")) && !again.accepted, "{:?}", again.refused);
}
