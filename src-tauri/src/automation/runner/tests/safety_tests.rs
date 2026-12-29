use std::sync::atomic::AtomicBool;

use super::*;

#[derive(Default)]
struct FakeModes {
    calls: StdMutex<Vec<u32>>,
    down: AtomicBool,
    refuses: Option<u32>,
    picked_during_write: Option<AutomationState>,
}

impl FakeModes {
    fn down() -> Self {
        let port = Self::default();
        port.set_down(true);
        port
    }

    fn refusing(mode: u32) -> Self {
        Self { refuses: Some(mode), ..Self::default() }
    }

    fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }

    fn calls(&self) -> Vec<u32> {
        self.calls.lock().unwrap().clone()
    }
}

impl ModePort for FakeModes {
    fn write_output_mode(&self, mode: u32) -> BoxFuture<'_, Result<(), String>> {
        self.calls.lock().unwrap().push(mode);
        let down = self.down.load(Ordering::SeqCst) || self.refuses == Some(mode);
        if let Some(state) = &self.picked_during_write {
            state.family_picked_mode();
        }
        Box::pin(async move { if down { Err("offline".into()) } else { Ok(()) } })
    }
}

fn live() -> Harness {
    let mut h = Harness::new(false);
    h.config.battery_source = BatterySource::Ble;
    h
}

fn age(h: &Harness, secs: u64) {
    if let Some(pending) = h.state.pending_mode.lock().unwrap().as_mut() {
        pending.at = Instant::now() - Duration::from_secs(secs);
        pending.gave_up = pending.gave_up.map(|since| since - Duration::from_secs(secs));
    }
}

fn pass_a_minute(h: &Harness, memory: &mut EngineMemory) {
    let back = |at: &mut Option<Instant>| *at = at.map(|at| at - Duration::from_secs(60));
    back(&mut memory.day.last_write_at);
    back(&mut memory.night.last_write_at);
    back(&mut memory.mode_probe_at);
    if let Some(pending) = h.state.pending_mode.lock().unwrap().as_mut() {
        pending.at -= Duration::from_secs(60);
        pending.gave_up = pending.gave_up.map(|since| since - Duration::from_secs(60));
    }
}

fn pending(h: &Harness) -> Option<u32> {
    h.state.pending_mode.lock().unwrap().map(|pending| pending.mode)
}

fn actions(h: &Harness) -> usize {
    h.notifier.importance.lock().unwrap().iter().filter(|importance| **importance == Importance::Action).count()
}

fn took_over(h: &Harness) -> bool {
    h.notifier.sent.lock().unwrap().iter().any(|body| body.contains("You switched the output"))
}

fn dull_afternoon() -> Context {
    with_sun_curve(at(26, 14, 30), |_| 250.0)
}

fn heavy_drain(soc: f64) -> EngineReading {
    sbg_reading(soc, 1500.0, 400.0, -40.0)
}

#[tokio::test]
async fn a_spent_budget_leaves_sbg_even_with_the_panels_over_300_w() {
    let h = budget_harness();
    let agent = failing_day_agent();
    let mut memory = day_memory(SBG_MODE);
    day_tick(&h.engine(&agent), &mut memory, &heavy_drain(85.0), &dull_afternoon()).await;
    assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE));
}

#[tokio::test]
async fn leaving_sbg_for_a_spent_budget_does_not_wait_out_the_write_cooldown() {
    let h = budget_harness();
    let agent = failing_day_agent();
    let mut memory = day_memory(SBG_MODE);
    memory.day.last_write_at = Some(Instant::now());
    day_tick(&h.engine(&agent), &mut memory, &heavy_drain(85.0), &dull_afternoon()).await;
    assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE));
}

#[tokio::test]
async fn at_the_day_floor_a_draining_battery_goes_to_solar_whatever_the_sun() {
    let h = Harness::new(true);
    let agent = FakeAgent::new(vec![]);
    for soc in [18.0, 25.0] {
        let mut memory = day_memory(SBG_MODE);
        memory.day.last_write_at = Some(Instant::now());
        day_tick(&h.engine(&agent), &mut memory, &heavy_drain(soc), &ctx(at(26, 12, 0))).await;
        assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE), "{soc}%");
    }
    let mut charging = day_memory(SBG_MODE);
    day_tick(&h.engine(&agent), &mut charging, &sbg_reading(18.0, 400.0, 1500.0, 20.0), &ctx(at(26, 12, 0))).await;
    assert_eq!(charging.day.effective_mode, Some(SBG_MODE), "nothing is being taken from it");
}

#[tokio::test]
async fn after_the_day_floor_sbg_waits_for_five_points_above_it() {
    let h = Harness::new(true);
    let agent = FakeAgent::new(vec![]);
    let engine = h.engine(&agent);
    let mut memory = day_memory(SBG_MODE);
    day_tick(&engine, &mut memory, &heavy_drain(24.0), &ctx(at(26, 11, 0))).await;
    let sunny = |soc| EngineReading { pv_w: Some(2000.0), ..reading(soc, SOLAR_MODE, 400.0) };
    for minute in [5, 30, 55] {
        day_tick(&engine, &mut memory, &sunny(26.0), &ctx(at(26, 11, minute))).await;
        assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE), "26% is too close to the floor");
    }
    day_tick(&engine, &mut memory, &sunny(31.0), &ctx(at(26, 12, 30))).await;
    assert_eq!(memory.day.effective_mode, Some(SBG_MODE));
}

#[tokio::test]
async fn a_sun_load_does_not_bounce_straight_back_after_the_budget_ran_out() {
    let h = budget_harness();
    let agent = failing_day_agent();
    let engine = h.engine(&agent);
    let mut memory = day_memory(SBG_MODE);
    day_tick(&engine, &mut memory, &heavy_drain(85.0), &dull_afternoon()).await;
    memory.loads.set_sun_load_for_test(Some("the geyser"));
    let on_solar = EngineReading { pv_w: Some(900.0), ..reading(99.0, SOLAR_MODE, 400.0) };
    let bright = with_sun_curve(at(26, 14, 40), |_| 1500.0);
    day_tick(&engine, &mut memory, &on_solar, &bright).await;
    assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE), "it has to hold for 15 minutes first");
}

#[tokio::test]
async fn a_kettle_or_a_family_choice_does_not_move_a_healthy_battery_off_sbg() {
    let h = budget_harness();
    let agent = failing_day_agent();
    let engine = h.engine(&agent);
    let sunny = |now| with_sun_curve(now, |hour| if hour < 16 { 2500.0 } else { 100.0 });
    let mut kettle = day_memory(SBG_MODE);
    day_tick(&engine, &mut kettle, &sbg_reading(95.0, 2400.0, 900.0, -55.0), &sunny(at(26, 11, 0))).await;
    assert_eq!(kettle.day.effective_mode, Some(SBG_MODE));
    let mut theirs = day_memory(SBG_MODE);
    theirs.day.user_hold_until = Some(at(26, 15, 30));
    day_tick(&engine, &mut theirs, &heavy_drain(18.0), &dull_afternoon()).await;
    assert_eq!(theirs.day.effective_mode, Some(SBG_MODE));
}

#[tokio::test]
async fn a_failed_switch_at_the_floor_is_retried_until_the_inverter_confirms_it() {
    let h = live();
    let port = FakeModes::down();
    let agent = FakeAgent::new(vec![]);
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = night_memory();
    memory.night.effective_mode = Some(SBG_MODE);
    memory.night.last_written_mode = Some(SBG_MODE);
    let low = reading(15.0, SBG_MODE, 300.0);

    automate(&engine, &mut memory, &low, &ctx(at(26, 22, 0))).await;
    automate(&engine, &mut memory, &low, &ctx(at(26, 22, 0))).await;
    assert_eq!(port.calls(), vec![SOLAR_MODE], "not hammered");
    for minute in 1..8 {
        age(&h, 900);
        let wait = automate(&engine, &mut memory, &low, &ctx(at(26, 22, minute))).await;
        assert!(wait <= FAST_TICK, "{wait:?}");
        assert_ne!(memory.night.phase, NightPhase::Paused);
        assert_ne!(h.state.status().await.phase, Phase::Paused);
    }
    assert!(port.calls().len() >= 6, "{:?}", port.calls());
    assert_eq!(actions(&h), 1, "one request to set it by hand");

    port.set_down(false);
    age(&h, 900);
    automate(&engine, &mut memory, &low, &ctx(at(26, 22, 9))).await;
    automate(&engine, &mut memory, &reading(15.0, SOLAR_MODE, 300.0), &ctx(at(26, 22, 10))).await;
    assert_eq!(memory.night.phase, NightPhase::Paused);
    assert_eq!(pending(&h), None);
    assert!(!took_over(&h));
}

#[tokio::test]
async fn a_switch_the_inverter_never_takes_is_retried_a_few_times_and_never_blamed_on_the_family() {
    let h = live();
    let port = FakeModes::default();
    let agent = FakeAgent::new(vec![plan("sbg", 30.0, 60.0)]);
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = night_memory();
    let still_solar = reading(80.0, SOLAR_MODE, 600.0);
    automate(&engine, &mut memory, &still_solar, &ctx(at(26, 21, 0))).await;
    automate(&engine, &mut memory, &still_solar, &ctx(at(26, 21, 1))).await;
    assert_eq!(port.calls(), vec![SBG_MODE], "the inverter is given time");
    for minute in 2..10 {
        age(&h, 900);
        automate(&engine, &mut memory, &still_solar, &ctx(at(26, 21, minute))).await;
    }
    assert!(!took_over(&h));
    assert_eq!(port.calls(), vec![SBG_MODE; 3]);
    assert_eq!(actions(&h), 1);
    assert_eq!(memory.night.effective_mode, Some(SOLAR_MODE), "shown as the inverter really is");
    assert_eq!(memory.night.phase, NightPhase::Deciding);
    assert_eq!(memory.night.last_written_mode, None);
}

#[tokio::test]
async fn a_late_switch_is_confirmed_and_a_later_change_is_the_familys() {
    let mut h = live();
    h.config.pv_array_watts = 3000.0;
    let port = FakeModes::default();
    let agent = failing_day_agent();
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = day_memory(SBG_MODE);
    automate(&engine, &mut memory, &heavy_drain(85.0), &dull_afternoon()).await;
    assert_eq!(port.calls(), vec![SOLAR_MODE]);
    automate(&engine, &mut memory, &heavy_drain(85.0), &dull_afternoon()).await;
    assert!(!took_over(&h));
    let on_solar = EngineReading { pv_w: Some(400.0), ..reading(85.0, SOLAR_MODE, 1500.0) };
    automate(&engine, &mut memory, &on_solar, &dull_afternoon()).await;
    assert_eq!(pending(&h), None);
    automate(&engine, &mut memory, &heavy_drain(85.0), &dull_afternoon()).await;
    assert!(took_over(&h));
    assert_eq!(port.calls(), vec![SOLAR_MODE], "their choice is kept");
}

#[tokio::test]
async fn an_unconfirmed_switch_is_not_the_familys_after_a_restart_either() {
    let h = live();
    let mut before = EngineMemory::default();
    before.night.last_written_mode = Some(SOLAR_MODE);
    let saved = before.saved_modes(at(26, 22, 0));
    let journal = crate::automation::history::WantedMode { mode: SBG_MODE, tries: 1, at: at(26, 22, 0) };
    h.state.history.save_wanted_mode(Some(&journal)).unwrap();
    let mut after = EngineMemory::default();
    after.load_modes(Some(saved), at(26, 22, 5));
    after.restore_wanted_mode(&h.state, at(26, 22, 5));
    assert_eq!(pending(&h), Some(SBG_MODE), "still being followed");
    after.trust_only_what_is_seen(Some(SBG_MODE));
    after.apply_restored_modes(at(26, 22, 5));
    assert_eq!(after.night.last_written_mode, Some(SBG_MODE));
    assert!(!guardrails::user_took_over(Some(SBG_MODE), after.night.last_written_mode, h.config.dry_run));
}

#[test]
fn a_stuck_sbg_is_only_judged_on_the_inverters_own_battery_readings() {
    for (source, seen) in [("inverter", true), ("bms", false), ("bms_only", false)] {
        let stuck = EngineReading { source, ..reading(70.0, SBG_MODE, 900.0) };
        assert_eq!(sbg_not_draining(&stuck), seen, "{source}");
    }
}

fn not_draining(source: &'static str, soc: f64) -> EngineReading {
    EngineReading { source, ..reading(soc, SBG_MODE, 900.0) }
}

fn stuck_for_a_while(memory: &mut EngineMemory) {
    memory.stuck_sbg_since = Some(Instant::now() - Duration::from_secs(200));
}

#[tokio::test]
async fn a_stuck_sbg_is_reset_but_not_at_the_floor_or_on_bluetooth_readings() {
    let h = live();
    let port = FakeModes::default();
    let agent = FakeAgent::new(vec![]);
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = day_memory(SBG_MODE);
    stuck_for_a_while(&mut memory);
    recover_stuck_sbg(&engine, &mut memory, &not_draining("inverter", 24.0)).await;
    assert!(port.calls().is_empty(), "the battery shouldn't be lending at all");
    for (soc, load, pv, amps) in [(100.0, 3272.0, 1046.0, 0.0), (91.0, 1482.0, 1020.0, 34.1), (40.0, 900.0, 0.0, -0.2)] {
        stuck_for_a_while(&mut memory);
        let bluetooth = EngineReading { source: "bms", ..sbg_reading(soc, load, pv, amps) };
        recover_stuck_sbg(&engine, &mut memory, &bluetooth).await;
    }
    assert!(port.calls().is_empty(), "{:?}", port.calls());
    stuck_for_a_while(&mut memory);
    recover_stuck_sbg(&engine, &mut memory, &not_draining("inverter", 70.0)).await;
    assert_eq!(port.calls(), vec![SOLAR_MODE, SBG_MODE]);
}

#[tokio::test]
async fn a_reset_that_cannot_get_back_to_sbg_is_not_called_the_familys() {
    let h = live();
    let port = FakeModes::refusing(SBG_MODE);
    let agent = failing_day_agent();
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = day_memory(SBG_MODE);
    memory.day.last_written_mode = Some(SBG_MODE);
    stuck_for_a_while(&mut memory);
    recover_stuck_sbg(&engine, &mut memory, &not_draining("inverter", 80.0)).await;
    assert_eq!(port.calls(), vec![SOLAR_MODE, SBG_MODE]);
    let on_solar = EngineReading { pv_w: Some(900.0), ..reading(80.0, SOLAR_MODE, 400.0) };
    let noon = with_sun_curve(at(26, 12, 0), |_| 1500.0);
    automate(&engine, &mut memory, &on_solar, &noon).await;
    assert!(!took_over(&h));
    assert_eq!(memory.day.user_hold_until, None);
}

#[tokio::test]
async fn a_probe_write_that_errors_is_still_put_back() {
    let h = live();
    let port = FakeModes::down();
    let agent = FakeAgent::new(vec![]);
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = night_memory();
    assert_eq!(probe_to_sbg(&port, &mut memory, Some(SOLAR_MODE), Some(true), true).await, None);
    assert_eq!(memory.probe_restore, Some(SOLAR_MODE), "the write may have landed");
    memory.mode_probe_at = None;
    port.set_down(false);
    settle_probe(&engine, &mut memory, &reading(70.0, SBG_MODE, 300.0)).await;
    assert_eq!(port.calls(), vec![SBG_MODE, SOLAR_MODE]);
    assert_eq!(memory.probe_restore, Some(SOLAR_MODE), "kept until it is seen");
    settle_probe(&engine, &mut memory, &reading(70.0, SOLAR_MODE, 300.0)).await;
    assert_eq!(memory.probe_restore, None);
    assert!(!took_over(&h));
}

#[tokio::test]
async fn with_automation_off_a_geyser_press_does_not_switch_the_mode() {
    let port = FakeModes::default();
    let mut memory = night_memory();
    assert_eq!(probe_to_sbg(&port, &mut memory, Some(SOLAR_MODE), Some(true), false).await, None);
    assert!(port.calls().is_empty());
    assert_eq!(probe_to_sbg(&port, &mut memory, Some(SBG_MODE), Some(true), false).await, Some(None), "nothing to switch");
}

#[test]
fn the_mode_to_put_back_after_a_geyser_check_survives_a_restart() {
    let before = EngineMemory { probe_restore: Some(SOLAR_MODE), ..EngineMemory::default() };
    let saved = before.saved_modes(at(26, 22, 0));
    let json = serde_json::to_string(&saved).unwrap();
    let mut after = EngineMemory::default();
    after.load_modes(serde_json::from_str(&json).ok(), at(26, 22, 1));
    assert_eq!(after.probe_restore, Some(SOLAR_MODE));
}

fn offline(soc: u8, current: f64) -> EngineReading {
    EngineReading::from_bms_only(&bms_snapshot(soc, current), Some(SBG_MODE), &AutomationConfig::default())
}

fn night_on_sbg(reserve: f64) -> EngineMemory {
    let mut memory = night_memory();
    memory.night.phase = NightPhase::OnBattery;
    memory.night.effective_mode = Some(SBG_MODE);
    memory.night.last_written_mode = Some(SBG_MODE);
    memory.night.plan = Some(ActivePlan { reserve_soc: reserve, reason: "test".into() });
    memory
}

#[tokio::test]
async fn with_the_cloud_down_the_reserve_still_switches_to_solar_or_asks_once() {
    let h = live();
    let port = FakeModes::down();
    let charger = FakePort::new();
    let agent = FakeAgent::new(vec![]);
    let engine = Engine { modes: &port, ..h.engine(&agent) };

    let mut fine = night_on_sbg(30.0);
    offline_checks(&engine, &mut fine, &offline(60, -10.0), at(26, 23, 0), &charger).await;
    assert!(port.calls().is_empty());

    let mut memory = night_on_sbg(40.0);
    for minute in 0..4 {
        offline_checks(&engine, &mut memory, &offline(39, -10.0), at(26, 23, minute), &charger).await;
        age(&h, 600);
    }
    assert!(port.calls().len() >= 3);
    assert_eq!(actions(&h), 1);
    assert_eq!(pending(&h), Some(SOLAR_MODE), "retried when the connection returns");

    port.set_down(false);
    automate(&engine, &mut memory, &reading(39.0, SOLAR_MODE, 300.0), &ctx(at(26, 23, 10))).await;
    assert_eq!(pending(&h), None, "set by hand counts");
    assert!(!took_over(&h));
}

#[tokio::test]
async fn with_the_cloud_down_the_day_floor_is_kept_too() {
    let h = live();
    let port = FakeModes::default();
    let charger = FakePort::new();
    let agent = FakeAgent::new(vec![]);
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = day_memory(SBG_MODE);
    memory.day.user_hold_until = Some(at(26, 13, 0));
    offline_checks(&engine, &mut memory, &offline(24, -10.0), at(26, 12, 0), &charger).await;
    assert!(port.calls().is_empty(), "the family's choice");
    memory.day.user_hold_until = None;
    offline_checks(&engine, &mut memory, &offline(24, -10.0), at(26, 12, 1), &charger).await;
    assert_eq!(port.calls(), vec![SOLAR_MODE]);
    assert_eq!(memory.day.effective_mode, Some(SOLAR_MODE));
}

#[tokio::test]
async fn with_the_cloud_down_a_grid_charge_at_its_limit_is_stopped_or_asked_about_once() {
    let h = live();
    let port = FakeModes::default();
    let down = FakePort::scripted((0..6).map(|_| Err("offline".to_string())).collect());
    let agent = FakeAgent::new(vec![]);
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = night_memory();
    memory.grid.real.active = true;
    memory.grid.real.target_soc = Some(50.0);
    offline_checks(&engine, &mut memory, &offline(45, 8.0), at(26, 23, 0), &down).await;
    assert!(down.calls().is_empty());
    for minute in 1..4 {
        offline_checks(&engine, &mut memory, &offline(50, 8.0), at(26, 23, minute), &down).await;
    }
    assert!(!down.calls().is_empty());
    assert_eq!(actions(&h), 1);
    assert!(memory.grid.real.active, "still to be stopped");

    let up = FakePort::new();
    offline_checks(&engine, &mut memory, &offline(50, 8.0), at(26, 23, 5), &up).await;
    assert!(!memory.grid.real.active);
}

fn outage_nights(now: NaiveDateTime, cut: bool) -> Vec<Sample> {
    (1..=14)
        .rev()
        .flat_map(|back| {
            let start = (now.date() - chrono::Duration::days(back)).and_hms_opt(20, 0, 0).unwrap();
            (0..=24).map(move |step| {
                let at = start + chrono::Duration::minutes(step * 30);
                Sample {
                    at,
                    soc: Some(60.0),
                    load_w: Some(184.0),
                    pv_w: Some(0.0),
                    battery_a: Some(-4.0),
                    battery_v: Some(51.2),
                    grid_on: Some(!(cut && at.hour() < 6)),
                    grid_basis: "ac_input".into(),
                    mode: Some("SBG".into()),
                    source: "inverter+bms".into(),
                }
            })
        })
        .collect()
}

pub(super) fn history_ctx(now: NaiveDateTime, cut: bool) -> Context {
    Context::build(clock(now), 31.5, outage_nights(now, cut), None, &AutomationConfig::default())
}

#[tokio::test]
async fn the_reserve_leaves_thirty_percent_for_when_the_usual_outage_ends() {
    let h = Harness::new(true);
    let agent = FakeAgent::new(vec![plan("sbg", 26.0, 60.0), plan("sbg", 26.0, 60.0)]);
    let mut memory = night_memory();
    night_tick(&h.engine(&agent), &mut memory, &reading(95.0, SOLAR_MODE, 600.0), &history_ctx(at(26, 21, 0), true)).await;
    assert_eq!(memory.night.plan.as_ref().map(|plan| plan.reserve_soc), Some(54.0));
    assert_eq!(memory.night.effective_mode, Some(SBG_MODE), "SBG still runs down to it");
    let inputs = agent.night_inputs.lock().unwrap();
    assert_eq!(inputs.len(), 2, "sent back once");
    assert!(inputs[1].problems.iter().any(|problem| problem.contains("54%")), "{:?}", inputs[1].problems);
}

#[tokio::test]
async fn with_no_usual_outage_the_reserve_is_as_before() {
    let h = Harness::new(true);
    let agent = FakeAgent::new(vec![plan("sbg", 26.0, 60.0)]);
    let mut memory = night_memory();
    night_tick(&h.engine(&agent), &mut memory, &reading(95.0, SOLAR_MODE, 600.0), &history_ctx(at(26, 21, 0), false)).await;
    assert_eq!(memory.night.plan.as_ref().map(|plan| plan.reserve_soc), Some(29.0));
    assert_eq!(agent.night_inputs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn the_night_prompt_says_the_early_morning_is_not_night() {
    let h = Harness::new(true);
    let agent = FakeAgent::new(vec![plan("solar", 30.0, 60.0)]);
    let mut memory = night_memory();
    night_tick(&h.engine(&agent), &mut memory, &reading(80.0, SOLAR_MODE, 400.0), &ctx(at(27, 5, 0))).await;
    let now = agent.night_inputs.lock().unwrap()[0].now.clone();
    assert!(now.ends_with("05:00 (early morning, not night; sunrise 06:00, sunset 18:00)"), "{now}");
}

#[tokio::test]
async fn a_switch_at_the_night_reserve_stops_after_three_writes_and_tries_again_an_hour_later() {
    let h = live();
    let port = FakeModes::default();
    let agent = FakeAgent::new(vec![]);
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = night_on_sbg(40.0);
    let still_sbg = reading(39.0, SBG_MODE, 300.0);
    for minute in 0..100 {
        automate(&engine, &mut memory, &still_sbg, &ctx(at(26, 22, 0) + chrono::Duration::minutes(minute))).await;
        pass_a_minute(&h, &mut memory);
    }
    assert_eq!(port.calls(), vec![SOLAR_MODE; 3]);
    assert_eq!(actions(&h), 1);
    for minute in 100..115 {
        automate(&engine, &mut memory, &still_sbg, &ctx(at(26, 22, 0) + chrono::Duration::minutes(minute))).await;
        pass_a_minute(&h, &mut memory);
    }
    assert_eq!(port.calls(), vec![SOLAR_MODE; 4]);
    assert!(!took_over(&h));
}

#[tokio::test]
async fn a_mode_picked_in_the_app_ends_the_apps_own_retries() {
    let h = live();
    let port = FakeModes::default();
    let agent = FakeAgent::new(vec![]);
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = night_on_sbg(40.0);
    memory.probe_restore = Some(SOLAR_MODE);
    engine.write_mode(SOLAR_MODE).await;
    h.state.family_picked_mode();
    assert_eq!(pending(&h), None);
    settle_probe(&engine, &mut memory, &reading(70.0, SBG_MODE, 300.0)).await;
    assert_eq!(memory.probe_restore, None);
    assert_eq!(port.calls(), vec![SOLAR_MODE]);
}

#[tokio::test]
async fn a_day_switch_to_solar_that_never_applies_ends_after_three_writes() {
    let mut h = live();
    h.config.pv_array_watts = 3000.0;
    let port = FakeModes::default();
    let agent = failing_day_agent();
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = day_memory(SBG_MODE);
    memory.day.last_written_mode = Some(SBG_MODE);
    let drain = sbg_reading(85.0, 1500.0, 400.0, -40.0);
    for minute in 0..100 {
        let context = with_sun_curve(at(26, 14, 0) + chrono::Duration::minutes(minute), |_| 250.0);
        automate(&engine, &mut memory, &drain, &context).await;
        pass_a_minute(&h, &mut memory);
    }
    assert_eq!(port.calls(), vec![SOLAR_MODE; 3]);
    assert_eq!(actions(&h), 1);
    assert!(!took_over(&h));
}

#[tokio::test]
async fn a_night_switch_to_sbg_that_never_applies_asks_the_ai_once() {
    let h = live();
    let port = FakeModes::default();
    let agent = FakeAgent::new((0..5).map(|_| plan("sbg", 40.0, 60.0)).collect());
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = night_memory();
    let still_solar = reading(90.0, SOLAR_MODE, 300.0);
    for minute in 0..100 {
        automate(&engine, &mut memory, &still_solar, &ctx(at(26, 21, 0) + chrono::Duration::minutes(minute))).await;
        pass_a_minute(&h, &mut memory);
    }
    assert_eq!(port.calls(), vec![SBG_MODE; 3]);
    assert_eq!(actions(&h), 1);
    assert_eq!(agent.night_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_day_switch_to_sbg_that_never_applies_ends_after_three_writes() {
    let mut h = live();
    h.config.pv_array_watts = 3000.0;
    let port = FakeModes::default();
    let agent = failing_day_agent();
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = day_memory(SOLAR_MODE);
    let sunny = EngineReading { pv_w: Some(2000.0), ..reading(80.0, SOLAR_MODE, 400.0) };
    for minute in 0..100 {
        let context = with_sun_curve(at(26, 10, 0) + chrono::Duration::minutes(minute), |_| 2500.0);
        automate(&engine, &mut memory, &sunny, &context).await;
        pass_a_minute(&h, &mut memory);
    }
    assert_eq!(port.calls(), vec![SBG_MODE; 3]);
    assert_eq!(actions(&h), 1);
}

#[tokio::test]
async fn the_switch_being_made_is_saved_until_the_inverter_shows_it() {
    let h = live();
    let port = FakeModes::default();
    let agent = FakeAgent::new(vec![]);
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    engine.write_mode(SOLAR_MODE).await;
    assert_eq!(h.state.history.wanted_mode().map(|wanted| wanted.mode), Some(SOLAR_MODE));
    let mut memory = day_memory(SOLAR_MODE);
    follow_mode_write(&engine, &mut memory, &reading(80.0, SOLAR_MODE, 300.0), &ctx(at(26, 12, 0))).await;
    assert!(h.state.history.wanted_mode().is_none());
}

#[tokio::test]
async fn a_solar_write_that_landed_before_a_restart_is_not_a_takeover() {
    let h = live();
    let agent = failing_day_agent();
    let port = FakeModes::default();
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let now = at(26, 12, 0);
    let mut before = EngineMemory::default();
    before.day.last_written_mode = Some(SBG_MODE);
    let journal = crate::automation::history::WantedMode { mode: SOLAR_MODE, tries: 1, at: now };
    h.state.history.save_wanted_mode(Some(&journal)).unwrap();
    let mut memory = EngineMemory::default();
    memory.load_modes(Some(before.saved_modes(now)), now);
    memory.restore_wanted_mode(&h.state, now);
    let on_solar = EngineReading { pv_w: Some(900.0), ..reading(80.0, SOLAR_MODE, 400.0) };
    memory.trust_only_what_is_seen(on_solar.mode);
    automate(&engine, &mut memory, &on_solar, &with_sun_curve(now, |_| 1500.0)).await;
    assert!(!took_over(&h));
    assert_eq!(memory.day.user_hold_until, None);
}

#[tokio::test]
async fn a_solar_switch_confirmed_by_a_retry_still_counts_as_the_budget_running_out() {
    let mut h = live();
    h.config.pv_array_watts = 3000.0;
    let port = FakeModes::refusing(SOLAR_MODE);
    let agent = failing_day_agent();
    let mut memory = day_memory(SBG_MODE);
    memory.day.last_written_mode = Some(SBG_MODE);
    let drain = sbg_reading(85.0, 1500.0, 400.0, -40.0);
    day_tick(&Engine { modes: &port, ..h.engine(&agent) }, &mut memory, &drain, &dull_afternoon()).await;
    let port = FakeModes::default();
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    age(&h, 120);
    automate(&engine, &mut memory, &drain, &dull_afternoon()).await;
    assert_eq!(port.calls(), vec![SOLAR_MODE]);
    let on_solar = EngineReading { pv_w: Some(400.0), ..reading(85.0, SOLAR_MODE, 400.0) };
    automate(&engine, &mut memory, &on_solar, &dull_afternoon()).await;
    assert!(memory.day.budget_spent);
}

#[tokio::test]
async fn an_old_solar_switch_is_dropped_when_the_cloud_returns_to_a_healthy_battery() {
    for gave_up in [false, true] {
        let h = live();
        let port = FakeModes::default();
        let agent = failing_day_agent();
        let engine = Engine { modes: &port, ..h.engine(&agent) };
        let mut memory = day_memory(SBG_MODE);
        memory.day.last_written_mode = Some(SBG_MODE);
        memory.read_failures = 5;
        let mut old = PendingMode { tries: 4, ..PendingMode::new(SOLAR_MODE) };
        old.gave_up = gave_up.then(Instant::now);
        h.state.set_pending_mode(Some(old));
        connection_read(&h.state, &mut memory);
        let healthy = EngineReading { pv_w: Some(2200.0), battery_a: Some(20.0), ..reading(90.0, SBG_MODE, 400.0) };
        automate(&engine, &mut memory, &healthy, &with_sun_curve(at(26, 11, 0), |_| 2500.0)).await;
        assert!(port.calls().is_empty(), "{gave_up}: {:?}", port.calls());
        assert!(h.notifier.sent.lock().unwrap().is_empty());
        assert!(h.state.mode_switch().is_none());
    }
}

#[tokio::test]
async fn a_geyser_check_that_cannot_put_the_mode_back_stops_after_three_writes() {
    let h = live();
    let port = FakeModes::refusing(SOLAR_MODE);
    let agent = FakeAgent::new(vec![]);
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = night_memory();
    memory.probe_restore = Some(SOLAR_MODE);
    let still_sbg = reading(80.0, SBG_MODE, 300.0);
    for _ in 0..60 {
        follow_mode_write(&engine, &mut memory, &still_sbg, &ctx(at(26, 22, 0))).await;
        settle_probe(&engine, &mut memory, &still_sbg).await;
        pass_a_minute(&h, &mut memory);
    }
    assert_eq!(port.calls(), vec![SOLAR_MODE; 3]);
    assert_eq!(actions(&h), 1);
}

#[tokio::test]
async fn a_change_at_the_inverter_after_our_switch_showed_is_left_alone() {
    let h = live();
    let port = FakeModes::default();
    let agent = failing_day_agent();
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = day_memory(SOLAR_MODE);
    engine.write_mode(SOLAR_MODE).await;
    memory.day.last_written_mode = Some(SOLAR_MODE);
    let noon = with_sun_curve(at(26, 12, 0), |_| 1500.0);
    automate(&engine, &mut memory, &reading(80.0, SOLAR_MODE, 300.0), &noon).await;
    for _ in 0..30 {
        automate(&engine, &mut memory, &reading(80.0, SBG_MODE, 300.0), &noon).await;
        pass_a_minute(&h, &mut memory);
    }
    assert_eq!(port.calls(), vec![SOLAR_MODE]);
    assert!(took_over(&h));
}

#[tokio::test]
async fn a_mode_picked_while_a_write_is_in_flight_wins() {
    let h = live();
    let port = FakeModes { picked_during_write: Some(h.state.clone()), ..FakeModes::default() };
    let agent = failing_day_agent();
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    assert!(!engine.write_mode(SOLAR_MODE).await);
    assert!(h.state.mode_switch().is_none());
    let mut memory = day_memory(SBG_MODE);
    memory.day.last_written_mode = Some(SBG_MODE);
    let drain = sbg_reading(85.0, 1500.0, 400.0, -40.0);
    automate(&engine, &mut memory, &drain, &dull_afternoon()).await;
    assert_eq!(port.calls(), vec![SOLAR_MODE], "their pick is held");
    assert!(memory.day.user_hold_until.is_some());
}

#[tokio::test]
async fn sunset_keeps_a_switch_to_solar_going() {
    let h = live();
    let port = FakeModes::default();
    let agent = FakeAgent::new(vec![]);
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = day_memory(SBG_MODE);
    engine.write_mode(SOLAR_MODE).await;
    enter_window(&h.state, &mut memory, Window::Night);
    assert_eq!(pending(&h), Some(SOLAR_MODE));
    assert_eq!(memory.night.last_written_mode, Some(SOLAR_MODE));
    h.state.set_pending_mode(None);
    let mut memory = night_memory();
    engine.write_mode(SBG_MODE).await;
    enter_window(&h.state, &mut memory, Window::Day);
    assert_eq!(pending(&h), None, "a night switch to SBG ends with the night");
}

#[test]
fn a_load_that_stays_holds_back_sbg_and_a_kettle_does_not() {
    let now = at(26, 13, 55);
    let samples = |loads: [f64; 3]| {
        let mut context = with_sun_curve(now, |_| 2000.0);
        context.day_profile = (0..24).map(|hour| crate::automation::history::HourLoad { hour, load_w: 800.0, nights: 5 }).collect();
        context.samples = loads
            .into_iter()
            .zip([15i64, 10, 5])
            .map(|(load, back)| Sample {
                at: now - chrono::Duration::minutes(back),
                soc: Some(90.0),
                load_w: Some(load),
                pv_w: Some(1500.0),
                battery_a: Some(-30.0),
                battery_v: Some(25.6),
                grid_on: Some(true),
                grid_basis: "ac_input".into(),
                mode: Some("SBG".into()),
                source: "inverter+bms".into(),
            })
            .collect();
        context
    };
    let now_high = EngineReading { mode: Some(SOLAR_MODE), ..sbg_reading(90.0, 2500.0, 1500.0, -40.0) };
    let heavy = samples([2500.0, 2500.0, 2500.0]);
    assert_eq!(sustained_load_w(&heavy, &now_high), Some(2500.0));
    let kettle = samples([400.0, 400.0, 400.0]);
    assert_eq!(sustained_load_w(&kettle, &now_high), Some(400.0));
    let config = AutomationConfig { pv_array_watts: 3000.0, ..AutomationConfig::default() };
    let lend = |context: &Context| lend_budget(context, &now_high, &config).unwrap();
    assert!(lend(&heavy) < lend(&kettle), "{} {}", lend(&heavy), lend(&kettle));
    let on_sbg = sbg_reading(90.0, 2500.0, 1500.0, -40.0);
    let on_battery = |context: &Context| lend_budget(context, &on_sbg, &config);
    assert_eq!(on_battery(&heavy), on_battery(&kettle), "it only holds back the way onto the battery");
}

fn blind(mode: u32) -> EngineReading {
    EngineReading { soc: None, battery_a: None, pv_w: Some(2000.0), ..reading(50.0, mode, 400.0) }
}

struct Watcher {
    h: Harness,
    memory: EngineMemory,
    port: FakeModes,
    mode: u32,
}

impl Watcher {
    fn new(memory: EngineMemory, mode: u32) -> Self {
        Self { h: live(), memory, port: FakeModes::default(), mode }
    }

    async fn minutes(&mut self, from: NaiveDateTime, range: std::ops::Range<i64>, soc: Option<f64>) {
        for minute in range {
            let now = from + chrono::Duration::minutes(minute);
            let agent = FakeAgent::new(Vec::new());
            let engine = Engine { modes: &self.port, ..self.h.engine(&agent) };
            let seen = match soc {
                Some(soc) => EngineReading { pv_w: Some(2000.0), ..reading(soc, self.mode, 400.0) },
                None => blind(self.mode),
            };
            pass_a_minute(&self.h, &mut self.memory);
            automate(&engine, &mut self.memory, &seen, &ctx(now)).await;
            if let Some(&written) = self.port.calls().last() {
                self.mode = written;
            }
        }
    }
}

fn day_on_sbg() -> Watcher {
    let mut memory = day_memory(SBG_MODE);
    memory.day.last_written_mode = Some(SBG_MODE);
    Watcher::new(memory, SBG_MODE)
}

#[tokio::test]
async fn a_day_with_no_battery_reading_leaves_sbg_once_and_does_not_flip_back() {
    let mut watch = day_on_sbg();
    let noon = at(26, 11, 0);
    watch.minutes(noon, 0..15, None).await;
    assert!(watch.port.calls().is_empty());
    watch.minutes(noon, 15..40, None).await;
    assert_eq!(watch.port.calls(), vec![SOLAR_MODE]);
    for round in 0..6 {
        let from = 40 + round * 12;
        watch.minutes(noon, from..from + 2, Some(90.0)).await;
        watch.minutes(noon, from + 2..from + 12, None).await;
    }
    assert_eq!(watch.port.calls(), vec![SOLAR_MODE]);
    watch.minutes(noon, 112..150, Some(90.0)).await;
    assert_eq!(watch.port.calls(), vec![SOLAR_MODE, SBG_MODE], "steady readings hand the mode back to the app");
}

#[tokio::test]
async fn a_night_with_no_battery_reading_does_not_keep_the_house_on_sbg() {
    let mut memory = night_memory();
    memory.night.phase = NightPhase::OnBattery;
    memory.night.effective_mode = Some(SBG_MODE);
    memory.night.last_written_mode = Some(SBG_MODE);
    memory.night.plan = Some(ActivePlan { reserve_soc: 30.0, reason: String::new() });
    memory.night.next_check_at = Some(at(27, 5, 0));
    let mut watch = Watcher::new(memory, SBG_MODE);
    watch.minutes(at(26, 22, 0), 0..60, None).await;
    assert_eq!(watch.port.calls(), vec![SOLAR_MODE]);
}

#[tokio::test]
async fn the_familys_sbg_pick_stays_while_there_is_no_battery_reading() {
    let mut watch = day_on_sbg();
    let noon = at(26, 11, 0);
    watch.minutes(noon, 0..20, None).await;
    watch.h.state.family_picked_mode();
    watch.mode = SBG_MODE;
    watch.port.calls.lock().unwrap().clear();
    watch.minutes(noon, 20..50, None).await;
    assert!(watch.port.calls().is_empty());
}

fn late_sunrise(now: NaiveDateTime) -> Context {
    let mut clock = clock(now);
    clock.sunrise_today = now.date().and_hms_opt(7, 0, 0).unwrap();
    clock.sunrise_tomorrow = now.date().succ_opt().unwrap().and_hms_opt(7, 0, 0).unwrap();
    clock.morning_buffer = chrono::Duration::hours(1);
    Context::build(clock, 31.5, Vec::new(), None, &AutomationConfig::default())
}

async fn ticks(engine: &Engine<'_>, memory: &mut EngineMemory, soc: f64, mode: u32, from: NaiveDateTime, to: NaiveDateTime) {
    let mut now = from;
    while now <= to {
        automate(engine, memory, &reading(soc, mode, 600.0), &late_sunrise(now)).await;
        now += chrono::Duration::minutes(5);
    }
}

fn morning_on_solar() -> EngineMemory {
    let mut memory = night_memory();
    memory.night.last_written_mode = Some(SOLAR_MODE);
    memory.night.effective_mode = Some(SOLAR_MODE);
    memory.night.last_reserve_soc = Some(38.0);
    memory
}

#[tokio::test]
async fn sbg_tapped_in_the_morning_is_kept_past_the_reserve_and_the_window_change() {
    let h = live();
    let port = FakeModes::default();
    let agent = FakeAgent::new((0..20).map(|_| plan("solar", 38.0, 15.0)).collect());
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = morning_on_solar();
    h.state.family_picked_mode();
    ticks(&engine, &mut memory, 39.0, SBG_MODE, at(27, 7, 10), at(27, 7, 10)).await;
    ticks(&engine, &mut memory, 35.0, SBG_MODE, at(27, 7, 28), at(27, 8, 8)).await;
    assert!(port.calls().is_empty(), "{:?}", port.calls());
    assert_eq!(memory.window, Some(Window::Day));
    assert_eq!(h.state.status().await.phase, Phase::UserHold);
    let rows = h.state.history.recent_decisions(at(27, 8, 0).date(), 10);
    assert_eq!(rows.iter().map(|row| (row.mode.as_str(), row.model.as_deref())).collect::<Vec<_>>(), vec![("sbg", Some("you"))]);
    ticks(&engine, &mut memory, 35.0, SBG_MODE, at(27, 8, 11), at(27, 8, 11)).await;
    assert_ne!(h.state.status().await.phase, Phase::UserHold, "60 minutes are up");
}

#[tokio::test]
async fn a_mode_tapped_by_day_is_kept_until_evening() {
    let h = live();
    let port = FakeModes::default();
    let agent = FakeAgent::new((0..20).map(|_| plan("solar", 38.0, 15.0)).collect());
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = day_memory(SOLAR_MODE);
    h.state.family_picked_mode();
    ticks(&engine, &mut memory, 40.0, SBG_MODE, at(26, 10, 0), at(26, 17, 55)).await;
    assert!(port.calls().is_empty(), "{:?}", port.calls());
    assert_eq!(h.state.status().await.phase, Phase::UserHold);
    ticks(&engine, &mut memory, 40.0, SBG_MODE, at(26, 18, 0), at(26, 18, 5)).await;
    assert_ne!(h.state.status().await.phase, Phase::UserHold);
}

#[tokio::test]
async fn the_minimum_battery_ends_a_tapped_sbg() {
    let h = live();
    let port = FakeModes::default();
    let agent = FakeAgent::new(vec![]);
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = day_memory(SOLAR_MODE);
    h.state.family_picked_mode();
    ticks(&engine, &mut memory, 40.0, SBG_MODE, at(26, 10, 0), at(26, 10, 0)).await;
    ticks(&engine, &mut memory, 22.0, SBG_MODE, at(26, 10, 5), at(26, 10, 10)).await;
    assert!(port.calls().is_empty(), "the day floor doesn't count");
    ticks(&engine, &mut memory, 19.0, SBG_MODE, at(26, 10, 15), at(26, 10, 15)).await;
    assert_eq!(port.calls(), vec![SOLAR_MODE]);
}

#[tokio::test]
async fn a_tapped_mode_is_still_kept_after_a_restart() {
    let h = live();
    let port = FakeModes::default();
    let agent = FakeAgent::new((0..20).map(|_| plan("solar", 38.0, 15.0)).collect());
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = morning_on_solar();
    h.state.family_picked_mode();
    ticks(&engine, &mut memory, 39.0, SBG_MODE, at(27, 7, 10), at(27, 7, 10)).await;
    let saved = serde_json::to_string(&memory.saved_modes(at(27, 7, 10))).unwrap();
    let mut restarted = EngineMemory::default();
    restarted.load_modes(serde_json::from_str(&saved).ok(), at(27, 7, 20));
    ticks(&engine, &mut restarted, 30.0, SBG_MODE, at(27, 7, 20), at(27, 8, 5)).await;
    assert!(port.calls().is_empty(), "{:?}", port.calls());
    assert_eq!(h.state.status().await.phase, Phase::UserHold);
    let old: SavedModes = serde_json::from_str(r#"{"at":"2026-12-27T07:10:00"}"#).unwrap();
    assert!(old.empty());
}

#[tokio::test]
async fn a_mode_only_seen_changed_on_the_inverter_keeps_the_short_night_hold() {
    let h = live();
    let port = FakeModes::default();
    let agent = FakeAgent::new(vec![]);
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = morning_on_solar();
    ticks(&engine, &mut memory, 60.0, SBG_MODE, at(27, 2, 0), at(27, 2, 0)).await;
    assert_eq!(memory.night.user_hold_until, Some(at(27, 2, 10)));
}

#[tokio::test]
async fn a_new_tap_a_timer_or_let_the_app_decide_replaces_a_tapped_mode() {
    let h = live();
    let port = FakeModes::default();
    let agent = FakeAgent::new((0..20).map(|_| plan("solar", 38.0, 15.0)).collect());
    let engine = Engine { modes: &port, ..h.engine(&agent) };
    let mut memory = day_memory(SOLAR_MODE);
    h.state.family_picked_mode();
    ticks(&engine, &mut memory, 40.0, SBG_MODE, at(26, 10, 0), at(26, 10, 0)).await;
    h.state.note_pick(at(26, 17, 30), Some(2));
    h.state.family_picked_mode();
    ticks(&engine, &mut memory, 40.0, 2, at(26, 17, 30), at(26, 17, 30)).await;
    assert_eq!(h.state.status().await.family_hold_until, Some(at(26, 18, 30)), "at least 60 minutes");

    h.state.release_mode_hold.store(true, std::sync::atomic::Ordering::SeqCst);
    ticks(&engine, &mut memory, 40.0, 2, at(26, 17, 35), at(26, 17, 35)).await;
    assert_eq!(h.state.status().await.family_hold_until, None);

    h.state.family_picked_mode();
    ticks(&engine, &mut memory, 40.0, SBG_MODE, at(26, 17, 40), at(26, 17, 40)).await;
    let request = crate::automation::timed::TimedRequest { control: crate::automation::timed::Control::OutputMode, value: "1".into(), minutes: Some(5), soc: None };
    let facts = crate::automation::timed::StartFacts { now: at(26, 17, 45), has_battery: true, soc: Some(40.0), min_soc: 20.0 };
    h.state.timed.start(&request, &facts).unwrap();
    ticks(&engine, &mut memory, 40.0, SBG_MODE, at(26, 17, 45), at(26, 17, 45)).await;
    assert_eq!(h.state.status().await.family_hold_until, None);
}
