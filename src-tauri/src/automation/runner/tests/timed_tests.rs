use std::sync::atomic::AtomicBool;

use super::*;
use crate::automation::timed::{Control, Setting, StartFacts, TimedControl, TimedRequest};
use modes::{ModePort, SettingPort};
use timed::{Call, Observed};

struct Device {
    mode: StdMutex<u32>,
    charger: StdMutex<u32>,
    smart: StdMutex<u32>,
    writes: StdMutex<Vec<(Setting, u32)>>,
    down: AtomicBool,
    refuses: StdMutex<Option<Setting>>,
}

impl Device {
    fn on(mode: u32) -> Self {
        Self { mode: StdMutex::new(mode), charger: StdMutex::new(0), smart: StdMutex::new(0), writes: StdMutex::new(Vec::new()), down: AtomicBool::new(false), refuses: StdMutex::new(None) }
    }

    fn values(&self) -> (u32, u32, u32) {
        (*self.mode.lock().unwrap(), *self.charger.lock().unwrap(), *self.smart.lock().unwrap())
    }

    fn writes(&self) -> Vec<(Setting, u32)> {
        self.writes.lock().unwrap().clone()
    }

    fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }
}

impl SettingPort for Device {
    fn write_setting(&self, setting: Setting, value: u32) -> BoxFuture<'_, Result<Option<u32>, String>> {
        self.writes.lock().unwrap().push((setting, value));
        let down = self.down.load(Ordering::SeqCst) || *self.refuses.lock().unwrap() == Some(setting);
        if !down {
            let slot = match setting {
                Setting::OutputMode => &self.mode,
                Setting::ChargerPriority => &self.charger,
                Setting::SmartLoad => &self.smart,
            };
            *slot.lock().unwrap() = value;
        }
        Box::pin(async move { if down { Err("offline".into()) } else { Ok(Some(value)) } })
    }
}

struct AppWrites;

impl ModePort for AppWrites {
    fn write_output_mode(&self, _mode: u32) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

struct Rig {
    h: Harness,
    memory: EngineMemory,
    device: Device,
    soc: Option<f64>,
    grid: bool,
    managed: bool,
}

impl Rig {
    fn new(mode: u32) -> Self {
        Self { h: Harness::new(false), memory: EngineMemory::default(), device: Device::on(mode), soc: Some(50.0), grid: true, managed: true }
    }

    fn start(&self, control: Control, value: &str, minutes: Option<u32>, soc: Option<f64>, now: NaiveDateTime) -> Result<TimedControl, String> {
        let request = TimedRequest { control, value: value.into(), minutes, soc };
        self.h.state.timed.start(&request, &StartFacts { now, has_battery: true, soc: self.soc, min_soc: self.h.config.min_soc_percent })
    }

    fn grid_run(&self, minutes: Option<u32>, soc: Option<f64>, now: NaiveDateTime) {
        self.start(Control::GridCharge, "1", minutes, soc, now).unwrap();
    }

    async fn tick(&mut self, now: NaiveDateTime) {
        let (mode, charger, smart) = self.device.values();
        let observed = Observed { soc: self.soc, grid_on: Some(self.grid), mode: Some(mode), charger: Some(charger), smart_load: Some(smart == 1), rated_ah: 100.0, ..Observed::default() };
        let agent = FakeAgent::new(Vec::new());
        let engine = self.h.engine(&agent);
        let call = Call { port: &self.device, observed, now, managed: self.managed };
        timed::step(&engine, &mut self.memory, call).await;
    }

    async fn run(&mut self, from: NaiveDateTime, to: NaiveDateTime) {
        let mut now = from;
        while now <= to {
            self.tick(now).await;
            now += chrono::Duration::minutes(1);
        }
    }

    fn view(&self, now: NaiveDateTime) -> Option<TimedControl> {
        self.h.state.timed.views(now).into_iter().next()
    }

    fn running(&self) -> bool {
        self.h.state.timed.active()
    }

    fn told(&self, part: &str) -> bool {
        self.h.notifier.sent.lock().unwrap().iter().any(|body| body.contains(part))
    }

    fn actions(&self) -> usize {
        self.h.notifier.importance.lock().unwrap().iter().filter(|importance| **importance == Importance::Action).count()
    }
}

fn after(start: NaiveDateTime, minutes: i64) -> NaiveDateTime {
    start + chrono::Duration::minutes(minutes)
}

#[tokio::test]
async fn a_three_hour_charge_with_a_two_hour_outage_gets_three_hours_of_grid() {
    let mut rig = Rig::new(SBG_MODE);
    let start = at(26, 10, 0);
    rig.grid_run(Some(180), None, start);
    rig.tick(start).await;
    assert_eq!(rig.device.writes(), vec![(Setting::OutputMode, SOLAR_MODE), (Setting::ChargerPriority, 1)], "charging needs Solar mode");
    rig.run(after(start, 1), after(start, 60)).await;
    rig.grid = false;
    rig.run(after(start, 61), after(start, 180)).await;
    let paused = rig.view(after(start, 180)).unwrap();
    assert_eq!((paused.paused, paused.ends_at), (Some("grid_off"), None));
    assert!(paused.minutes_left.is_some_and(|left| (117..=121).contains(&left)), "{:?}", paused.minutes_left);
    rig.grid = true;
    rig.run(after(start, 181), after(start, 295)).await;
    assert!(rig.running() && rig.device.values().1 == 1);
    rig.run(after(start, 296), after(start, 305)).await;
    assert!(!rig.running());
    assert_eq!(rig.device.values(), (SBG_MODE, 0, 0), "charger back to solar only and the earlier mode restored");
}

#[tokio::test]
async fn the_battery_level_reached_first_ends_the_charge_before_the_time() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    rig.grid_run(Some(180), Some(80.0), start);
    for minute in 0..=90 {
        rig.soc = Some(50.0 + f64::from(minute) * 0.35);
        rig.tick(after(start, i64::from(minute))).await;
        if minute == 60 {
            let view = rig.view(after(start, 60)).unwrap();
            assert!(view.estimate_at.is_some_and(|at| at > after(start, 80) && at < after(start, 92)), "{:?}", view.estimate_at);
        }
    }
    assert!(!rig.running());
    assert_eq!(rig.device.values(), (SOLAR_MODE, 0, 0));
    assert!(rig.told("Grid charging off: the battery is at 80%"));
    assert_eq!(rig.h.state.timed.defaults().grid_soc, 80.0);
}

#[tokio::test]
async fn a_lost_battery_reading_ends_a_level_only_charge_after_half_an_hour_but_not_a_timed_one() {
    let start = at(26, 10, 0);
    for (minutes, ends) in [(None, true), (Some(120), false)] {
        let mut rig = Rig::new(SOLAR_MODE);
        rig.grid_run(minutes, Some(80.0), start);
        rig.tick(start).await;
        rig.soc = None;
        rig.run(after(start, 1), after(start, 29)).await;
        assert!(rig.running());
        rig.run(after(start, 30), after(start, 35)).await;
        assert_eq!(!rig.running(), ends, "{minutes:?}");
        assert_eq!(rig.told("couldn't be read for 30 minutes"), ends);
        if !ends {
            rig.run(after(start, 36), after(start, 121)).await;
            assert_eq!((rig.running(), rig.device.values().1), (false, 0), "the time limit still works");
        }
    }
}

#[tokio::test]
async fn a_restart_or_a_five_hour_sleep_past_the_end_ends_it_at_once() {
    let start = at(26, 10, 0);
    for restarted in [true, false] {
        let mut rig = Rig::new(SOLAR_MODE);
        let path = rig.h.dir.join("timed-controls.json");
        rig.h.state.timed.open(path.clone());
        rig.grid_run(Some(180), None, start);
        rig.tick(start).await;
        rig.run(after(start, 1), after(start, 10)).await;
        if restarted {
            rig.h.state.timed = std::sync::Arc::new(crate::automation::timed::TimedBook::default());
            rig.h.state.timed.open(path);
            rig.memory = EngineMemory::default();
            assert!(rig.running(), "it was saved");
        }
        rig.tick(after(start, 310)).await;
        assert!(!rig.running());
        assert_eq!(rig.device.values().1, 0);
    }
}

#[tokio::test]
async fn the_backstop_ends_a_charge_the_grid_never_let_finish() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    rig.grid_run(Some(180), None, start);
    rig.tick(start).await;
    rig.grid = false;
    let mut now = after(start, 4);
    while now < after(start, 24 * 60) {
        rig.tick(now).await;
        now = after(now, 4);
    }
    assert!(rig.running());
    rig.tick(after(start, 24 * 60)).await;
    assert!(!rig.running());
}

#[tokio::test]
async fn an_end_the_inverter_refuses_is_retried_asks_once_by_hand_and_finishes_when_it_answers() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    rig.grid_run(Some(10), None, start);
    rig.tick(start).await;
    rig.run(after(start, 1), after(start, 9)).await;
    rig.device.set_down(true);
    rig.run(after(start, 10), after(start, 50)).await;
    let view = rig.view(after(start, 50)).unwrap();
    assert_eq!(view.state, "failed");
    assert!(view.message.is_some_and(|message| message.contains("set the charger source to Solar by hand")));
    assert_eq!(rig.actions(), 1, "one notification");
    let tries = rig.device.writes().len() - 2;
    assert!((3..=7).contains(&tries), "bounded retries: {tries}");
    rig.device.set_down(false);
    rig.run(after(start, 51), after(start, 70)).await;
    assert!(!rig.running());
    assert_eq!(rig.device.values().1, 0);
}

#[tokio::test]
async fn a_start_the_inverter_never_takes_shows_as_failed_and_undoes_itself() {
    let mut rig = Rig::new(SBG_MODE);
    let start = at(26, 10, 0);
    rig.device.set_down(true);
    rig.grid_run(Some(60), None, start);
    rig.run(start, after(start, 20)).await;
    assert_eq!(rig.actions(), 1);
    assert!(rig.view(after(start, 20)).is_none_or(|view| view.state == "failed"));
}

#[tokio::test]
async fn with_automation_off_a_held_mode_goes_back_to_the_one_before() {
    let mut rig = Rig::new(SOLAR_MODE);
    rig.h.config.enabled = false;
    rig.managed = false;
    let start = at(26, 10, 0);
    rig.start(Control::OutputMode, "1", Some(60), None, start).unwrap();
    rig.run(start, after(start, 59)).await;
    assert_eq!(rig.device.values().0, SBG_MODE);
    rig.run(after(start, 60), after(start, 62)).await;
    assert_eq!(rig.device.values().0, SOLAR_MODE);
    assert!(!rig.running());
}

#[tokio::test]
async fn an_automated_mode_hold_hands_back_without_writing_and_the_app_writes_nothing_meanwhile() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    rig.start(Control::OutputMode, "1", None, Some(30.0), start).unwrap();
    rig.tick(start).await;
    let agent = FakeAgent::new(Vec::new());
    assert!(!rig.h.engine(&agent).write_mode(SOLAR_MODE).await, "the app's own logic stays off the mode");
    rig.soc = Some(30.0);
    rig.tick(after(start, 5)).await;
    assert!(!rig.running());
    assert_eq!(rig.device.writes(), vec![(Setting::OutputMode, SBG_MODE)], "the automation decides the next mode itself");
    assert_eq!(rig.memory.day.last_written_mode, Some(SBG_MODE), "so it isn't taken as the family's pick");
}

#[tokio::test]
async fn the_battery_floor_ends_a_battery_hold_with_a_message() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    rig.start(Control::OutputMode, "1", Some(600), None, start).unwrap();
    rig.tick(start).await;
    rig.soc = Some(rig.h.config.min_soc_percent);
    rig.tick(after(start, 5)).await;
    assert!(!rig.running());
    assert_eq!(rig.device.values().0, SOLAR_MODE);
    assert!(rig.told("the battery reached your 20% minimum"));
}

#[tokio::test]
async fn a_family_charge_to_80_runs_past_the_apps_50_cap_and_through_peak_hours() {
    let mut rig = Rig::new(SOLAR_MODE);
    rig.h.config.grid_charge_enabled = true;
    rig.h.config.grid_charge_max_soc = 50.0;
    rig.h.config.avoid_grid_charge_peak = true;
    rig.h.config.peak_start_hour = 18;
    rig.h.config.peak_end_hour = 23;
    let start = at(26, 18, 30);
    rig.grid_run(None, Some(80.0), start);
    rig.tick(start).await;
    rig.soc = Some(65.0);
    rig.memory.grid.real.active = true;
    rig.tick(after(start, 5)).await;
    assert!(!rig.memory.grid.real.active, "the app's own logic doesn't adopt it");
    let port = FakePort::new();
    let agent = FakeAgent::new(Vec::new());
    let engine = rig.h.engine(&agent);
    let now = after(start, 6);
    grid_charge_step(&engine, &mut rig.memory, &reading(65.0, SOLAR_MODE, 400.0), &ctx(now), &port).await;
    grid_charge_release(&engine, &mut rig.memory, &reading(65.0, SOLAR_MODE, 400.0), now, &port).await;
    assert!(port.calls().is_empty(), "{:?}", port.calls());
    assert!(rig.running() && rig.device.values().1 == 1);
    rig.soc = Some(80.0);
    rig.tick(after(start, 10)).await;
    assert_eq!((rig.running(), rig.device.values().1), (false, 0));
    assert!(rig.memory.grid.real.last_stop_at.is_some(), "the app doesn't start a new charge right away");
}

#[tokio::test]
async fn a_choice_made_by_hand_replaces_the_timer() {
    let start = at(26, 10, 0);
    let mut rig = Rig::new(SOLAR_MODE);
    rig.grid_run(Some(120), None, start);
    rig.tick(start).await;
    rig.h.state.timed.family_chose(Setting::ChargerPriority, 0, after(start, 1));
    assert!(!rig.running());

    let mut rig = Rig::new(SBG_MODE);
    rig.grid_run(Some(120), None, start);
    rig.tick(start).await;
    *rig.device.mode.lock().unwrap() = SBG_MODE;
    rig.h.state.timed.family_chose(Setting::OutputMode, SBG_MODE, after(start, 1));
    rig.tick(after(start, 2)).await;
    assert_eq!(rig.device.values(), (SBG_MODE, 0, 0), "charging stops and the new mode stays");

    let mut rig = Rig::new(SOLAR_MODE);
    rig.start(Control::OutputMode, "1", Some(60), None, start).unwrap();
    rig.tick(start).await;
    rig.h.state.timed.family_chose(Setting::OutputMode, 2, after(start, 1));
    assert!(!rig.running());
}

#[tokio::test]
async fn switched_off_outside_the_app_the_charge_timer_ends_quietly() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    rig.grid_run(Some(120), None, start);
    rig.tick(start).await;
    let told = rig.h.notifier.sent.lock().unwrap().len();
    rig.tick(start).await;
    *rig.device.charger.lock().unwrap() = 0;
    rig.run(after(start, 1), after(start, 4)).await;
    assert!(!rig.running());
    assert_eq!(rig.h.notifier.sent.lock().unwrap().len(), told);
}

#[tokio::test]
async fn new_limits_for_a_running_control_write_nothing_and_bad_requests_are_refused() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    assert!(rig.start(Control::GridCharge, "1", None, None, start).unwrap_err().contains("Set a time or a battery %"));
    assert!(rig.start(Control::GridCharge, "1", None, Some(40.0), start).unwrap_err().contains("higher"));
    assert!(rig.start(Control::GridCharge, "1", None, Some(101.0), start).is_err());
    assert!(rig.start(Control::OutputMode, "1", None, Some(90.0), start).unwrap_err().contains("lower"));
    let none = TimedRequest { control: Control::GridCharge, value: "1".into(), minutes: Some(60), soc: None };
    assert!(rig.h.state.timed.start(&none, &StartFacts { now: start, has_battery: false, soc: None, min_soc: 20.0 }).unwrap_err().contains("no battery"));
    assert!(!rig.running());

    rig.grid_run(Some(60), None, start);
    rig.tick(start).await;
    let writes = rig.device.writes().len();
    rig.grid_run(Some(240), Some(90.0), after(start, 1));
    rig.tick(after(start, 2)).await;
    assert_eq!(rig.device.writes().len(), writes);
    let view = rig.view(after(start, 2)).unwrap();
    assert_eq!((view.minutes, view.soc, view.state), (Some(240), Some(90.0), "running"));
}

#[tokio::test]
async fn stop_does_the_end_action_now() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    rig.start(Control::SmartLoad, "on", Some(60), None, start).unwrap();
    rig.tick(start).await;
    assert_eq!(rig.device.values().2, 1);
    rig.h.state.timed.stop(Control::SmartLoad, after(start, 1), true);
    rig.tick(after(start, 1)).await;
    assert_eq!((rig.running(), rig.device.values().2), (false, 0), "back to what it was");
}

#[tokio::test]
async fn smart_load_held_off_is_only_turned_on_for_an_outage_that_keeps_draining() {
    let start = at(26, 22, 0);
    let mut rig = Rig::new(SOLAR_MODE);
    rig.h.config.dry_run = true;
    rig.h.config.smart_load_drain_amps = 10.0;
    rig.start(Control::SmartLoad, "off", Some(600), None, start).unwrap();
    let mut memory = night_memory();
    let drain = |now: NaiveDateTime, grid: bool| {
        let mut reading = reading(60.0, SBG_MODE, 1500.0);
        reading.discharge_a = 40.0;
        reading.battery_a = Some(-40.0);
        reading.grid.on = Some(grid);
        (reading, ctx(now))
    };
    let agent = FakeAgent::new(Vec::new());
    let engine = rig.h.engine(&agent);
    for grid in [true, false] {
        for minute in 0..=40 {
            let now = after(start, i64::from(minute) + if grid { 0 } else { 60 });
            let (reading, ctx) = drain(now, grid);
            apply_smart_load(&engine, &mut memory, &reading, &ctx).await;
        }
        assert_eq!(memory.night.smart_load_applied == Some(true), !grid);
        assert_eq!(rig.h.state.timed.smart_load_hold(), grid.then_some(false), "the protection ends the hold");
    }
}

#[tokio::test]
async fn a_held_or_listening_app_still_ends_what_the_family_started() {
    let mut rig = Rig::new(SOLAR_MODE);
    rig.h.state.controller.send_replace(Hold::Held("another app"));
    rig.h.config.enabled = false;
    rig.managed = false;
    let start = at(26, 10, 0);
    rig.grid_run(Some(10), None, start);
    rig.run(start, after(start, 12)).await;
    assert_eq!((rig.running(), rig.device.values().1), (false, 0));
}

#[tokio::test]
async fn standing_by_neither_ends_the_apps_grid_charge_nor_forgets_state() {
    let mut rig = Rig::new(SOLAR_MODE);
    rig.h.config.enabled = false;
    rig.memory = night_memory();
    rig.memory.night.last_written_mode = Some(SBG_MODE);
    rig.memory.grid.real.active = true;
    let port = FakePort::new();
    let agent = FakeAgent::new(Vec::new());
    let engine = rig.h.engine(&agent);
    let reading = reading(40.0, SOLAR_MODE, 400.0);
    let now = at(26, 22, 0);
    assert!(release_when_off(&engine, &mut rig.memory, &reading, now, &port, true).await.is_none());
    rest(&engine, &mut rig.memory, true).await;
    assert!(port.calls().is_empty());
    assert!(rig.memory.grid.real.active);
    assert_eq!((rig.memory.window, rig.memory.night.last_written_mode), (Some(Window::Night), Some(SBG_MODE)));

    release_when_off(&engine, &mut rig.memory, &reading, now, &port, false).await;
    assert_eq!(port.calls(), vec![0], "switched off by the owner, it is released as before");
}

#[tokio::test]
async fn an_app_that_is_still_listening_publishes_status_and_takes_presses_without_waiting() {
    let h = Harness::new(false);
    h.state.controller.send_replace(Hold::Checking);
    let began = Instant::now();
    let status = h.state.status().await;
    let saved = h.state.saved_config().await;
    h.state.queue_geyser(loads::GeyserRequest::Switch(loads::GeyserIntent::Off)).await;
    assert!(began.elapsed() < Duration::from_secs(1));
    assert!(status.other_controller.is_none() && saved.enabled, "not read as switched off");
}

#[tokio::test]
async fn a_queued_press_the_engine_cannot_reach_is_dropped_after_two_minutes_and_says_so() {
    let h = Harness::new(false);
    h.state.geyser_jobs.begin("on", true, "waiting");
    h.state.queue_geyser(loads::GeyserRequest::Switch(loads::GeyserIntent::On(800.0))).await;
    let queued = h.state.geyser_queued_at.lock().unwrap().unwrap();
    expire_queued_press(&h.state, after(queued, 1)).await;
    assert!(h.state.geyser_request.lock().await.is_some());
    expire_queued_press(&h.state, after(queued, 3)).await;
    assert!(h.state.geyser_request.lock().await.is_none(), "it can't fire later");
    assert!(h.state.last_refusal(after(queued, 3)).is_some_and(|refusal| refusal.text.contains("dropped")));
    assert!(h.state.last_refusal(after(queued, 14)).is_none(), "shown for ten minutes");
    assert!(h.state.geyser_jobs.snapshot().iter().any(|job| job.message.contains("dropped")));
}

#[tokio::test]
async fn turning_smart_load_off_by_hand_is_believed_at_once() {
    let h = Harness::new(false);
    h.state.set_status(|status| crate::automation::loads::smart_load_changed(&mut status.loads.geyser, true)).await;
    assert!(h.state.status().await.loads.geyser.refuse_on.is_some());
    h.state.family_set_smart_load(false).await;
    assert!(h.state.status().await.loads.geyser.refuse_on.is_none());
    assert_eq!(h.state.smart_load_just_set(), Some(false));
}

#[tokio::test]
async fn a_battery_hold_asked_for_below_the_floor_puts_an_inverter_on_sbg_back_to_solar() {
    let mut rig = Rig::new(SBG_MODE);
    let start = at(26, 10, 0);
    rig.soc = Some(rig.h.config.min_soc_percent);
    rig.start(Control::OutputMode, "1", Some(60), None, start).unwrap();
    rig.tick(start).await;
    assert_eq!((rig.device.values().0, rig.running()), (SOLAR_MODE, false));
}

#[tokio::test]
async fn a_failing_end_write_leaves_the_app_free_and_its_next_decision_replaces_it() {
    let mut rig = Rig::new(SBG_MODE);
    let start = at(26, 10, 0);
    rig.soc = Some(90.0);
    rig.managed = false;
    rig.start(Control::OutputMode, "0", Some(30), None, start).unwrap();
    rig.tick(start).await;
    assert!(rig.h.state.timed.pins_mode());
    rig.device.set_down(true);
    rig.tick(after(start, 31)).await;
    assert!(rig.running(), "still to be ended");
    assert!(!rig.h.state.timed.pins_mode(), "but nothing else waits for it");

    let agent = FakeAgent::new(Vec::new());
    let online = AppWrites;
    let engine = Engine { modes: &online, ..rig.h.engine(&agent) };
    assert!(engine.write_mode(SOLAR_MODE).await);
    assert!(!rig.running(), "the app's own choice replaces the old restore");
    rig.device.set_down(false);
    let before = rig.device.writes().len();
    rig.run(after(start, 32), after(start, 60)).await;
    assert_eq!(rig.device.writes().len(), before);
}

#[tokio::test]
async fn a_charger_that_will_not_switch_off_keeps_only_the_charger_held() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    rig.grid_run(Some(30), None, start);
    rig.tick(start).await;
    rig.device.set_down(true);
    rig.tick(after(start, 31)).await;
    assert!(rig.h.state.timed.holds_charger());
    assert!(!rig.h.state.timed.pins_mode());
}

#[tokio::test]
async fn a_failing_smart_load_end_no_longer_holds_smart_load() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    rig.start(Control::SmartLoad, "on", Some(30), None, start).unwrap();
    rig.tick(start).await;
    assert_eq!(rig.h.state.timed.smart_load_hold(), Some(true));
    rig.device.set_down(true);
    rig.tick(after(start, 31)).await;
    assert_eq!((rig.h.state.timed.smart_load_hold(), rig.running()), (None, true));
}

#[tokio::test]
async fn sbg_is_not_restored_once_the_battery_is_at_its_floor() {
    let mut rig = Rig::new(SBG_MODE);
    let start = at(26, 10, 0);
    rig.managed = false;
    rig.start(Control::OutputMode, "0", Some(30), None, start).unwrap();
    rig.tick(start).await;
    rig.soc = Some(day_floor(&rig.h.config));
    rig.tick(after(start, 31)).await;
    assert_eq!((rig.device.values().0, rig.running()), (SOLAR_MODE, false));
}

#[tokio::test]
async fn nothing_is_switched_while_the_app_makes_safe_to_quit() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    rig.start(Control::OutputMode, "1", Some(30), None, start).unwrap();
    rig.h.state.timed.set_quitting(true);
    rig.tick(start).await;
    let agent = FakeAgent::new(Vec::new());
    assert!(!rig.h.engine(&agent).write_mode(SBG_MODE).await);
    assert!(rig.device.writes().is_empty());
    assert!(rig.start(Control::SmartLoad, "on", Some(30), None, start).is_err());

    rig.memory.night.last_written_mode = Some(SBG_MODE);
    rig.h.state.timed.hand_back_on_quit();
    rig.tick(after(start, 1)).await;
    assert_eq!(rig.memory.night.last_written_mode, None, "Solar isn't read as the family's pick next launch");
}

impl Rig {
    async fn tick_seeing(&mut self, now: NaiveDateTime, mode: Option<u32>) {
        let (_, charger, smart) = self.device.values();
        let observed = Observed { soc: self.soc, grid_on: Some(self.grid), mode, charger: Some(charger), smart_load: Some(smart == 1), rated_ah: 100.0, ..Observed::default() };
        let agent = FakeAgent::new(Vec::new());
        let engine = self.h.engine(&agent);
        let call = Call { port: &self.device, observed, now, managed: self.managed };
        timed::step(&engine, &mut self.memory, call).await;
    }
}

#[tokio::test]
async fn a_battery_hold_nobody_can_read_goes_to_solar_after_fifteen_minutes_and_says_so_once() {
    for managed in [true, false] {
        let mut rig = Rig::new(SBG_MODE);
        rig.h.config.battery_source = BatterySource::Ble;
        let start = at(26, 10, 0);
        rig.managed = managed;
        rig.start(Control::OutputMode, "1", Some(600), None, start).unwrap();
        rig.tick(start).await;
        rig.soc = None;
        rig.run(after(start, 1), after(start, 14)).await;
        assert!(rig.running() && rig.device.values().0 == SBG_MODE);
        rig.run(after(start, 15), after(start, 18)).await;
        assert_eq!((rig.device.values().0, rig.running(), rig.actions()), (SOLAR_MODE, false, 1), "managed: {managed}");
    }
}

#[tokio::test]
async fn a_start_writes_even_when_an_old_reading_says_it_is_already_set() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    rig.start(Control::OutputMode, "1", Some(60), None, start).unwrap();
    rig.tick_seeing(start, Some(SBG_MODE)).await;
    assert_eq!(rig.device.writes(), vec![(Setting::OutputMode, SBG_MODE)]);
}

#[tokio::test]
async fn an_old_reading_after_the_start_does_not_drop_the_timer() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    rig.start(Control::OutputMode, "1", Some(60), None, start).unwrap();
    rig.tick_seeing(start, Some(SOLAR_MODE)).await;
    rig.tick_seeing(after(start, 3), Some(SOLAR_MODE)).await;
    assert!(rig.running());
}

#[tokio::test]
async fn stop_after_the_floor_keeps_the_switch_to_solar() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    rig.start(Control::OutputMode, "1", Some(600), None, start).unwrap();
    rig.tick(start).await;
    rig.device.set_down(true);
    rig.soc = Some(rig.h.config.min_soc_percent);
    rig.tick(after(start, 1)).await;
    rig.h.state.timed.stop(Control::OutputMode, after(start, 2), true);
    rig.device.set_down(false);
    rig.run(after(start, 3), after(start, 30)).await;
    assert_eq!((rig.device.values().0, rig.running()), (SOLAR_MODE, false));
}

#[tokio::test]
async fn the_inverters_battery_percent_counts_when_the_monitor_drops_out() {
    let mut rig = Rig::new(SBG_MODE);
    let start = at(26, 10, 0);
    rig.start(Control::OutputMode, "1", Some(600), None, start).unwrap();
    rig.tick(start).await;
    let agent = FakeAgent::new(Vec::new());
    for minute in 1..=30 {
        let observed = Observed { soc: None, reading_soc: Some(60.0), grid_on: Some(true), mode: Some(SBG_MODE), ..Observed::default() };
        let call = Call { port: &rig.device, observed, now: after(start, minute), managed: true };
        timed::step(&rig.h.engine(&agent), &mut rig.memory, call).await;
    }
    assert!(rig.running());
}

#[tokio::test]
async fn a_geyser_check_is_put_back_while_the_app_is_quitting() {
    let rig = Rig::new(SOLAR_MODE);
    let agent = FakeAgent::new(Vec::new());
    let online = AppWrites;
    let engine = Engine { modes: &online, ..rig.h.engine(&agent) };
    rig.h.state.timed.set_quitting(true);
    assert!(!engine.write_mode(SOLAR_MODE).await);
    rig.h.state.timed.set_probing(true);
    assert!(!engine.write_mode(SBG_MODE).await);
    assert!(engine.write_mode(SOLAR_MODE).await);
}

#[test]
fn a_mode_made_safe_on_quit_is_not_the_familys_pick_next_launch() {
    let mut before = night_memory();
    before.night.last_written_mode = Some(SBG_MODE);
    before.probe_restore = Some(SOLAR_MODE);
    let mut after = EngineMemory::default();
    after.load_modes(Some(before.saved_modes(at(26, 22, 0)).unwritten()), at(26, 22, 5));
    after.apply_restored_modes(at(26, 22, 5));
    assert_eq!((after.night.last_written_mode, after.probe_restore), (None, None));
    assert!(!guardrails::user_took_over(Some(SOLAR_MODE), after.night.last_written_mode, false));
}

#[tokio::test]
async fn stop_clears_a_grid_charge_whose_charger_is_off_but_whose_mode_would_not_go_back() {
    let mut rig = Rig::new(SBG_MODE);
    let start = at(26, 10, 0);
    rig.grid_run(Some(30), None, start);
    rig.tick(start).await;
    *rig.device.refuses.lock().unwrap() = Some(Setting::OutputMode);
    rig.run(after(start, 31), after(start, 60)).await;
    let failed = rig.view(after(start, 60)).unwrap();
    assert_eq!((failed.state, failed.restartable, rig.device.values().1), ("failed", false, 0));
    rig.h.state.timed.stop(Control::GridCharge, after(start, 61), true);
    assert!(rig.view(after(start, 61)).is_none());
}

#[tokio::test]
async fn only_a_start_that_failed_can_be_started_again() {
    let mut rig = Rig::new(SBG_MODE);
    let start = at(26, 10, 0);
    rig.device.set_down(true);
    rig.grid_run(Some(60), None, start);
    rig.run(start, after(start, 20)).await;
    assert!(rig.view(after(start, 20)).is_none_or(|view| view.restartable));
}

#[tokio::test]
async fn a_hand_back_still_happens_when_the_quit_is_called_off() {
    let mut rig = Rig::new(SOLAR_MODE);
    rig.memory.night.last_written_mode = Some(SBG_MODE);
    rig.h.state.timed.hand_back_on_quit();
    rig.tick(at(26, 22, 0)).await;
    assert_eq!(rig.memory.night.last_written_mode, None);
}

#[tokio::test]
async fn with_automation_off_only_the_minimum_battery_stops_a_timed_sbg_hold() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 22, 0);
    night_reserve(&mut rig, 62.0);
    rig.h.config.enabled = false;
    rig.managed = false;
    rig.soc = Some(rig.h.config.min_soc_percent + 1.0);
    rig.start(Control::OutputMode, "1", Some(600), None, start).unwrap();
    rig.run(start, after(start, 5)).await;
    assert_eq!((rig.device.values().0, rig.running()), (SBG_MODE, true));
    rig.soc = Some(rig.h.config.min_soc_percent);
    rig.tick(after(start, 6)).await;
    assert_eq!((rig.device.values().0, rig.running()), (SOLAR_MODE, false));
}

#[tokio::test]
async fn a_refused_sbg_hold_names_the_minimum() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 22, 0);
    night_reserve(&mut rig, 62.0);
    rig.soc = Some(rig.h.config.min_soc_percent);
    rig.start(Control::OutputMode, "1", Some(60), None, start).unwrap();
    rig.tick(start).await;
    assert!(rig.device.writes().is_empty());
    assert!(rig.told("SBG was not switched on: the battery is at 20% and your minimum is 20%."));
}

fn night_reserve(rig: &mut Rig, reserve: f64) {
    rig.memory.window = Some(Window::Night);
    rig.memory.night.plan = Some(ActivePlan { reserve_soc: reserve, reason: String::new() });
}

fn sbg_hold_keeps_until_25(rig: &mut Rig, start: NaiveDateTime, minutes: Option<u32>) {
    std::fs::create_dir_all(&rig.h.dir).unwrap();
    let saved = r#"{"at":"2026-12-26T00:00:00","until":"2026-12-28T00:00:00","soc":54.0,"planned":54.0}"#;
    std::fs::write(rig.h.dir.join("night-reserve.json"), saved).unwrap();
    rig.soc = Some(41.0);
    rig.start(Control::OutputMode, "1", minutes, minutes.is_none().then_some(25.0), start).unwrap();
}

#[tokio::test]
async fn a_persons_sbg_hold_runs_past_the_apps_reserve_and_day_floor_to_its_own_percent() {
    for (start, night) in [(at(26, 22, 0), true), (at(26, 7, 0), false)] {
        let mut rig = Rig::new(SOLAR_MODE);
        rig.h.config.day_low_soc = 50.0;
        if night {
            night_reserve(&mut rig, 38.0);
        }
        sbg_hold_keeps_until_25(&mut rig, start, None);
        rig.tick(start).await;
        for (minute, soc) in [(2, 40.0), (4, 39.0), (6, 30.0), (8, 26.0)] {
            rig.soc = Some(soc);
            rig.tick(after(start, minute)).await;
            let agent = FakeAgent::new(Vec::new());
            assert!(!rig.h.engine(&agent).write_mode(SOLAR_MODE).await);
            assert_eq!((rig.device.values().0, rig.running()), (SBG_MODE, true), "night: {night}, {soc}%");
        }
        rig.soc = Some(25.0);
        rig.tick(after(start, 10)).await;
        assert_eq!(rig.device.writes(), vec![(Setting::OutputMode, SBG_MODE), (Setting::OutputMode, SOLAR_MODE)], "night: {night}");
        assert!(!rig.running());
        assert!(rig.told("the battery is at 25%. Back on Solar mode."));
    }
}

#[tokio::test]
async fn a_time_only_sbg_hold_runs_its_whole_time_below_the_apps_reserve() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 22, 0);
    night_reserve(&mut rig, 38.0);
    sbg_hold_keeps_until_25(&mut rig, start, Some(30));
    rig.tick(start).await;
    for (minute, soc) in [(2, 40.0), (4, 39.0), (6, 30.0), (29, 26.0)] {
        rig.soc = Some(soc);
        rig.tick(after(start, minute)).await;
        assert_eq!((rig.device.values().0, rig.running()), (SBG_MODE, true), "{soc}%");
    }
    rig.tick(after(start, 30)).await;
    assert_eq!((rig.device.values().0, rig.running()), (SOLAR_MODE, false));
}

#[tokio::test]
async fn the_minimum_battery_ends_a_timed_sbg_hold_early() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 22, 0);
    night_reserve(&mut rig, 38.0);
    sbg_hold_keeps_until_25(&mut rig, start, Some(600));
    rig.tick(start).await;
    rig.soc = Some(20.0);
    rig.tick(after(start, 2)).await;
    assert_eq!((rig.device.values().0, rig.running()), (SOLAR_MODE, false));
    assert!(rig.told("the battery reached your 20% minimum"));
}

#[tokio::test]
async fn after_a_hold_ends_at_25_the_app_stays_on_solar() {
    let mut rig = Rig::new(SOLAR_MODE);
    let start = at(26, 23, 0);
    night_reserve(&mut rig, 38.0);
    rig.memory.night.last_reserve_soc = Some(38.0);
    sbg_hold_keeps_until_25(&mut rig, start, None);
    rig.tick(start).await;
    rig.soc = Some(25.0);
    rig.tick(after(start, 10)).await;
    let agent = FakeAgent::new(Vec::new());
    for minute in 11..=40 {
        automate(&rig.h.engine(&agent), &mut rig.memory, &reading(25.0, SOLAR_MODE, 600.0), &ctx(after(start, minute))).await;
    }
    assert_eq!(rig.device.values().0, SOLAR_MODE);
    assert_eq!(rig.memory.night.effective_mode, Some(SOLAR_MODE));
    assert!(rig.h.state.pending_mode().is_none_or(|pending| pending.mode == SOLAR_MODE));
}

#[tokio::test]
async fn a_percent_below_the_minimum_is_refused() {
    let rig = Rig::new(SOLAR_MODE);
    let start = at(26, 10, 0);
    let refused = rig.start(Control::OutputMode, "1", Some(60), Some(15.0), start).unwrap_err();
    assert_eq!(refused, "Your minimum battery is 20%, so pick that or higher.");
    assert!(!rig.running());
    assert!(rig.start(Control::OutputMode, "1", None, Some(20.0), start).is_ok());
}
