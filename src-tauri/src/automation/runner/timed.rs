use super::*;
use super::modes::{retry_due, write_and_read_back, SettingPort, UNREAD_MINUTES};
use crate::automation::timed::{value_text, Cause, Control, Run, RunPhase, Setting, SBG_OUTPUT, SOLAR_OUTPUT};
use crate::automation::{GridChargeState, GridChargeStatus};

const CONFIRM_TRIES: u32 = 3;
const SETTLE_MINUTES: i64 = 2;
const UNKNOWN_BEFORE_MINUTES: i64 = 10;
const BACKSTOP_HOURS: i64 = 24;
const READING_LOST_MINUTES: i64 = 30;
const UNPROVEN_SETTLE_MINUTES: i64 = 10;
const END_RETRY_HOURS: i64 = 24;

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Observed {
    pub soc: Option<f64>,
    pub reading_soc: Option<f64>,
    pub grid_on: Option<bool>,
    pub mode: Option<u32>,
    pub charger: Option<u32>,
    pub smart_load: Option<bool>,
    pub rated_ah: f64,
}

impl Observed {
    pub(super) fn of(reading: &EngineReading, soc: Option<f64>) -> Self {
        Self {
            soc,
            reading_soc: reading.soc,
            grid_on: reading.grid_on(),
            mode: reading.mode,
            charger: reading.charger_priority,
            smart_load: reading.smart_load,
            rated_ah: reading.rated_capacity_ah,
        }
    }

    fn level(&self) -> Option<f64> {
        self.soc.or(self.reading_soc)
    }

    fn value(&self, setting: Setting) -> Option<u32> {
        match setting {
            Setting::OutputMode => self.mode,
            Setting::ChargerPriority => self.charger,
            Setting::SmartLoad => self.smart_load.map(u32::from),
        }
    }
}

pub(super) struct Call<'a> {
    pub port: &'a dyn SettingPort,
    pub observed: Observed,
    pub now: NaiveDateTime,
    pub managed: bool,
}

pub(super) fn patch(reading: &mut EngineReading, writes: &[(Setting, u32)]) {
    for &(setting, value) in writes {
        match setting {
            Setting::OutputMode => reading.mode = Some(value),
            Setting::ChargerPriority => reading.charger_priority = Some(value),
            Setting::SmartLoad => reading.smart_load = Some(value == 1),
        }
    }
}

pub(super) async fn step(engine: &Engine<'_>, memory: &mut EngineMemory, call: Call<'_>) -> Vec<(Setting, u32)> {
    let book = &engine.state.timed;
    book.saw(call.observed.mode, call.observed.charger);
    if book.take_quit_hand_back() {
        hand_back(engine, memory, Some(SOLAR_OUTPUT), false);
    }
    if book.quitting() {
        return Vec::new();
    }
    book.expire_dropped(call.now);
    let had_grid = book.holds_charger();
    let mut runs = book.runs();
    runs.sort_by_key(|run| run.control() != Control::GridCharge);
    let mut written = Vec::new();
    for run in runs {
        if run.live() {
            drive(engine, memory, &call, run, &mut written).await;
        }
    }
    for &(setting, value) in &written {
        match setting {
            Setting::OutputMode => book.saw(Some(value), None),
            Setting::ChargerPriority => book.saw(None, Some(value)),
            Setting::SmartLoad => {}
        }
    }
    if book.holds_charger() {
        take_over_grid(memory);
        publish_grid(engine, &call).await;
    } else if had_grid {
        let status = GridChargeStatus { charger_priority: call.observed.charger, ..GridChargeStatus::default() };
        engine.state.set_status(|current| current.grid_charge = status).await;
    }
    written
}

async fn drive(engine: &Engine<'_>, memory: &mut EngineMemory, call: &Call<'_>, mut run: Run, written: &mut Vec<(Setting, u32)>) {
    let now = call.now;
    let observed = call.observed;
    run.account(now, observed.grid_on);
    run.soc_now = observed.soc;
    match observed.soc {
        Some(soc) => {
            run.start_soc.get_or_insert(soc);
            run.missing_since = None;
        }
        None => {
            run.missing_since.get_or_insert(now);
        }
    }
    match observed.level() {
        Some(_) => run.blind_since = None,
        None => {
            run.blind_since.get_or_insert(now);
        }
    }
    if run.phase == RunPhase::Running && agrees(&run, &observed) {
        run.agreed = true;
    }
    if run.control() == Control::GridCharge && run.history_rate.is_none() {
        run.history_rate = memory.grid.real.measured_charge_a.map(|amps| amps * soc_per_ah(observed.rated_ah)).filter(|rate| *rate > 0.0);
    }
    if matches!(run.phase, RunPhase::Starting | RunPhase::Running) {
        let prior = match run.control() {
            Control::SmartLoad => Setting::SmartLoad,
            _ => Setting::OutputMode,
        };
        if run.before.is_none() && !run.wrote {
            let switching = engine.state.pending_mode().filter(|pending| pending.written && prior == Setting::OutputMode);
            run.before = switching.map(|pending| pending.mode).or_else(|| observed.value(prior));
        }
        if let Some(cause) = end_cause(engine, memory, &run, call) {
            end(&mut run, cause, call);
        } else if run.phase == RunPhase::Running {
            match changed_elsewhere(&run, call) {
                Some(Changed::Replaced) => {
                    engine.state.timed.finish(&run);
                    return;
                }
                Some(Changed::End(cause)) => end(&mut run, cause, call),
                None => {}
            }
        } else if run.before.is_none() && !run.wrote {
            if now - run.started_at < chrono::Duration::minutes(UNKNOWN_BEFORE_MINUTES) {
                engine.state.timed.commit(&run);
                return;
            }
            let message = "Couldn't read the inverter, so nothing was changed. Try again when it is back online.";
            drop_run(&mut run, now, message);
            if engine.state.timed.commit(&run) {
                tell(engine, run.control(), Importance::Action, message).await;
            }
            return;
        }
    }
    write_through(engine, memory, call, run, written).await;
}

fn drop_run(run: &mut Run, now: NaiveDateTime, message: &str) {
    run.phase = RunPhase::Dropped;
    run.dropped_at = Some(now);
    run.message = Some(message.to_string());
}

fn falling(run: &Run) -> bool {
    run.control() == Control::OutputMode && run.value == SBG_OUTPUT
}

fn automating(engine: &Engine<'_>, memory: &EngineMemory) -> bool {
    (engine.config.enabled || memory.standing_by) && !engine.config.dry_run
}

fn floor(engine: &Engine<'_>, memory: &EngineMemory, now: NaiveDateTime) -> f64 {
    let min = engine.config.min_soc_percent;
    if !automating(engine, memory) {
        return min;
    }
    let base = match memory.window {
        Some(Window::Night) => {
            let night = &memory.night;
            night.plan.as_ref().map(|plan| plan.reserve_soc).or(night.last_reserve_soc).map_or(min, |reserve| reserve.max(min))
        }
        _ => day_floor(engine.config),
    };
    let tonight = engine.state.history.night_reserve().filter(|reserve| reserve.covers(now));
    tonight.map_or(base, |reserve| base.max(reserve.soc))
}

pub(super) fn keep_night_reserve(engine: &Engine<'_>, memory: &EngineMemory, reading: &EngineReading, ctx: &Context) {
    if ctx.clock.window() != Window::Night || !engine.config.battery_source.reads_battery() {
        return;
    }
    let now = ctx.clock.now;
    let history = &engine.state.history;
    let saved = history.night_reserve().filter(|reserve| reserve.covers(now));
    let night = &memory.night;
    let planned = night
        .plan
        .as_ref()
        .map(|plan| plan.reserve_soc)
        .or(night.last_reserve_soc)
        .or_else(|| saved.and_then(|reserve| reserve.planned));
    let usual = outage_return(ctx, reading, engine.config, reading.soc.unwrap_or(100.0)).map_or(0.0, |cut| cut.reserve_soc);
    let soc = standby_reserve(ctx, reading, engine.config).max(usual).max(planned.unwrap_or(0.0));
    let until = ctx.clock.next_sunrise() + ctx.clock.morning_buffer;
    if saved.is_some_and(|old| (old.soc, old.planned, old.until) == (soc, planned, until)) {
        return;
    }
    if let Err(error) = history.save_night_reserve(&NightReserve { at: now, until, soc, planned }) {
        tracing::warn!("could not save tonight's reserve: {error}");
    }
}

fn end_cause(engine: &Engine<'_>, memory: &EngineMemory, run: &Run, call: &Call<'_>) -> Option<Cause> {
    let now = call.now;
    let soc = call.observed.soc;
    if falling(run) && call.observed.level().is_some_and(|level| level <= floor(engine, memory, now)) {
        return Some(Cause::Floor);
    }
    let blind = run.blind_since.is_some_and(|since| now - since >= chrono::Duration::minutes(UNREAD_MINUTES));
    if falling(run) && blind && engine.config.battery_source.reads_battery() {
        return Some(Cause::BatteryUnread);
    }
    let reached = run.soc.zip(soc).is_some_and(|(target, soc)| if falling(run) { soc <= target } else { soc >= target });
    if reached {
        return Some(Cause::Soc);
    }
    if run.left_s.is_some_and(|left| left <= 0) {
        return Some(Cause::Time);
    }
    if now - run.started_at >= chrono::Duration::hours(BACKSTOP_HOURS) {
        return Some(Cause::Backstop);
    }
    let lost = run.missing_since.is_some_and(|since| now - since >= chrono::Duration::minutes(READING_LOST_MINUTES));
    (run.minutes.is_none() && run.soc.is_some() && lost).then_some(Cause::ReadingLost)
}

enum Changed {
    Replaced,
    End(Cause),
}

fn agrees(run: &Run, observed: &Observed) -> bool {
    let holds = |setting: Setting, value: u32| observed.value(setting).is_none_or(|seen| seen == value);
    match run.control() {
        Control::GridCharge => observed.charger == Some(1) && holds(Setting::OutputMode, SOLAR_OUTPUT),
        _ => observed.value(run.setting()) == Some(run.value),
    }
}

fn changed_elsewhere(run: &Run, call: &Call<'_>) -> Option<Changed> {
    let settle = if run.agreed { SETTLE_MINUTES } else { UNPROVEN_SETTLE_MINUTES };
    let settled = run.confirmed_at.is_some_and(|at| call.now - at >= chrono::Duration::minutes(settle));
    if !settled {
        return None;
    }
    let differs = |setting: Setting, value: u32| call.observed.value(setting).is_some_and(|seen| seen != value);
    match run.control() {
        Control::GridCharge if differs(Setting::ChargerPriority, 1) => Some(Changed::End(Cause::SwitchedOff)),
        Control::GridCharge if differs(Setting::OutputMode, SOLAR_OUTPUT) => Some(Changed::End(Cause::ModeChanged)),
        Control::GridCharge => None,
        _ => differs(run.setting(), run.value).then_some(Changed::Replaced),
    }
}

fn end(run: &mut Run, cause: Cause, call: &Call<'_>) {
    if cause == Cause::BatteryUnread || (cause == Cause::Floor && call.observed.mode == Some(SBG_OUTPUT)) {
        run.wrote = true;
    }
    let unread = falling(run) && (cause == Cause::ReadingLost || run.blind_since.is_some());
    let writes = match cause {
        _ if !run.wrote => Vec::new(),
        Cause::SwitchedOff => run.restore_mode().into_iter().collect(),
        Cause::ModeChanged => vec![(Setting::ChargerPriority, 0)],
        _ => run.end_writes(call.managed, cause.forces_solar() || unread),
    };
    run.begin_end(cause, writes, call.now);
}

async fn write_through(
    engine: &Engine<'_>,
    memory: &mut EngineMemory,
    call: &Call<'_>,
    mut run: Run,
    written: &mut Vec<(Setting, u32)>,
) {
    let now = call.now;
    loop {
        let starting = match run.phase {
            RunPhase::Starting => true,
            RunPhase::Ending | RunPhase::EndFailed => false,
            _ => break,
        };
        let writes = if starting { run.start_writes() } else { run.writes.clone() };
        let Some(&(setting, value)) = writes.get(run.step) else {
            if starting {
                run.phase = RunPhase::Running;
                run.confirmed_at = Some(now);
                if engine.state.timed.commit(&run) {
                    started(engine, &run, now).await;
                }
                return;
            }
            finish(engine, memory, call, run, written).await;
            return;
        };
        let drains = !starting && setting == Setting::OutputMode && value == SBG_OUTPUT;
        if drains && call.observed.level().is_some_and(|level| level <= floor(engine, memory, now)) {
            run.writes.remove(run.step);
            run.before = None;
            continue;
        }
        if starting {
            run.wrote = true;
        }
        let seen = call.observed.value(setting) == Some(value) && !written.iter().any(|(done, _)| *done == setting);
        if run.tries == 0 {
            run.doubted = seen;
        }
        if seen && run.tries > 0 && (!run.doubted || run.cause == Some(Cause::StartFailed)) {
            next_step(&mut run);
            continue;
        }
        let unconfirmed = run.tries >= CONFIRM_TRIES && !run.alerted && retry_due(1, run.tried_at, now);
        if unconfirmed && starting {
            let message = start_failure(run.control());
            let writes = run.end_writes(call.managed, false);
            run.begin_end(Cause::StartFailed, writes, now);
            run.message = Some(message.to_string());
            if !engine.state.timed.commit(&run) {
                return;
            }
            tell(engine, run.control(), Importance::Action, message).await;
            continue;
        }
        if unconfirmed {
            run.phase = RunPhase::EndFailed;
            run.alerted = true;
            let message = end_failure(run.control(), setting, value);
            run.message = Some(message.clone());
            if !engine.state.timed.commit(&run) {
                return;
            }
            tell(engine, run.control(), Importance::Action, &message).await;
        }
        if run.phase == RunPhase::EndFailed && run.ending_at.is_some_and(|at| now - at >= chrono::Duration::hours(END_RETRY_HOURS)) {
            let message = end_failure(run.control(), setting, value);
            drop_run(&mut run, now, &message);
            engine.state.timed.commit(&run);
            return;
        }
        if !retry_due(run.tries, run.tried_at, now) {
            break;
        }
        run.tries += 1;
        run.tried_at = Some(now);
        if !engine.state.timed.commit(&run) {
            return;
        }
        if setting == Setting::OutputMode && (starting || run.tries == 1) {
            engine.state.set_pending_mode(None);
            memory.probe_restore = None;
            memory.mode_probe_at = Some(Instant::now());
        }
        if !write_and_read_back(call.port, setting, value).await {
            if !starting && run.tries == 1 && run.control() != Control::SmartLoad {
                hand_back(engine, memory, call.observed.mode, call.managed);
            }
            break;
        }
        written.push((setting, value));
        next_step(&mut run);
    }
    engine.state.timed.commit(&run);
}

fn next_step(run: &mut Run) {
    run.step += 1;
    run.tries = 0;
    run.tried_at = None;
    run.doubted = false;
}

fn title(control: Control) -> &'static str {
    match control {
        Control::GridCharge => "Grid charging",
        Control::OutputMode => "Output mode",
        Control::SmartLoad => "Smart load",
    }
}

async fn tell(engine: &Engine<'_>, control: Control, importance: Importance, body: &str) {
    engine.state.notify_event(body.to_string()).await;
    engine.notifier.send(importance, title(control), body);
}

fn record(engine: &Engine<'_>, memory: &EngineMemory, now: NaiveDateTime, mode: &str, reserve_soc: Option<f64>, applied: bool, reason: &str) {
    let row = DecisionRow {
        at: now,
        window: memory.window.unwrap_or(Window::Day).label().into(),
        mode: mode.into(),
        reserve_soc,
        recheck_minutes: None,
        confidence: None,
        dry_run: false,
        applied,
        reason: reason.into(),
        model: None,
    };
    if let Err(error) = engine.state.history.append_decision(&row) {
        tracing::warn!("could not record the timed control: {error}");
    }
}

fn start_failure(control: Control) -> &'static str {
    match control {
        Control::GridCharge => "Couldn't switch grid charging on: the inverter didn't accept it. Nothing is being timed; check the inverter.",
        Control::OutputMode => "Couldn't change the output mode: the inverter didn't accept it.",
        Control::SmartLoad => "Couldn't change Smart load: the inverter didn't accept it.",
    }
}

fn end_failure(control: Control, setting: Setting, value: u32) -> String {
    let by_hand = match setting {
        Setting::ChargerPriority => "set the charger source to Solar".to_string(),
        Setting::OutputMode => format!("set the output mode to {}", output_mode_name(value)),
        Setting::SmartLoad => format!("switch Smart load {}", value_text(Control::SmartLoad, value)),
    };
    let what = match control {
        Control::GridCharge => "Couldn't end grid charging",
        Control::OutputMode => "Couldn't end the output mode timer",
        Control::SmartLoad => "Couldn't end the Smart load timer",
    };
    format!("{what}: {by_hand} by hand. The app keeps trying.")
}

fn limits(run: &Run, now: NaiveDateTime) -> String {
    let time = run.left_s.map(|left| clock_time(now + chrono::Duration::seconds(left.max(0))));
    let soc = run.soc.map(fmt_pct);
    match (soc, time) {
        (Some(soc), Some(time)) => format!("until {soc} or {time}, whichever is first"),
        (Some(soc), None) => format!("until {soc}"),
        (None, Some(time)) => format!("until {time}"),
        (None, None) => String::new(),
    }
}

async fn started(engine: &Engine<'_>, run: &Run, now: NaiveDateTime) {
    let what = match run.control() {
        Control::GridCharge => "Charging from the grid".to_string(),
        Control::OutputMode => format!("{} mode", output_mode_name(run.value)),
        Control::SmartLoad => format!("Smart load {}", value_text(Control::SmartLoad, run.value)),
    };
    let paused = if run.paused() { ". The grid is off, so the time waits until it is back" } else { "" };
    let body = format!("{what} {}{paused}.", limits(run, now));
    let (mode, reserve) = match run.control() {
        Control::GridCharge => ("grid_charge_on", run.soc),
        Control::OutputMode if run.value == SBG_OUTPUT => ("sbg", None),
        Control::OutputMode => ("solar", None),
        Control::SmartLoad => (if run.value == 1 { "smart_load_on" } else { "smart_load_off" }, None),
    };
    let row_window = EngineMemory::default();
    record(engine, &row_window, now, mode, reserve, true, &body);
    tell(engine, run.control(), Importance::Info, &body).await;
}

fn why(cause: Cause, soc: Option<f64>) -> String {
    let level = soc.map_or_else(|| "a low level".to_string(), fmt_pct);
    match cause {
        Cause::Time => "the time you set is up".into(),
        Cause::Soc => format!("the battery is at {level}"),
        Cause::Backstop => format!("{BACKSTOP_HOURS} hours have passed"),
        Cause::ReadingLost => format!("the battery % couldn't be read for {READING_LOST_MINUTES} minutes"),
        Cause::Floor => format!("the battery is down to {level}, its floor"),
        Cause::Stopped => "you stopped it".into(),
        Cause::SwitchedOff => "it was switched off outside the app".into(),
        Cause::ModeChanged => "the output mode was changed, and charging needs Solar".into(),
        Cause::FamilyChoice => "you made another choice".into(),
        Cause::StartFailed => "the inverter didn't accept it".into(),
        Cause::BatteryUnread => format!("the battery % couldn't be read for {UNREAD_MINUTES} minutes"),
    }
}

async fn finish(
    engine: &Engine<'_>,
    memory: &mut EngineMemory,
    call: &Call<'_>,
    mut run: Run,
    written: &mut [(Setting, u32)],
) {
    let now = call.now;
    let cause = run.cause.unwrap_or(Cause::Stopped);
    let control = run.control();
    if cause == Cause::StartFailed {
        let message = start_failure(control);
        drop_run(&mut run, now, message);
        if !engine.state.timed.commit(&run) {
            return;
        }
    } else if !engine.state.timed.finish(&run) {
        return;
    }
    if !run.wrote {
        if cause == Cause::Floor {
            let level = call.observed.soc.map_or_else(|| "too low".to_string(), |soc| format!("at {}", fmt_pct(soc)));
            let floor = fmt_pct(floor(engine, memory, now));
            let kept = if automating(engine, memory) { format!("the app keeps {floor} in reserve") } else { format!("your minimum is {floor}") };
            tell(engine, control, Importance::Info, &format!("SBG was not switched on: the battery is {level} and {kept}.")).await;
        }
        return;
    }
    if control == Control::GridCharge {
        for slot in [&mut memory.grid.real, &mut memory.grid.sim] {
            slot.last_stop_at = Some(now);
            if cause == Cause::SwitchedOff {
                slot.user_off_on = Some(if now.hour() < 12 { now.date().pred_opt().unwrap_or(now.date()) } else { now.date() });
            }
        }
        memory.grid.release_pending = false;
    }
    if control != Control::SmartLoad {
        let mode = written.iter().rev().find(|(setting, _)| *setting == Setting::OutputMode).map(|(_, value)| *value).or(call.observed.mode);
        hand_back(engine, memory, mode, call.managed);
    }
    if cause == Cause::StartFailed {
        return;
    }
    let reason = why(cause, call.observed.soc);
    let body = match control {
        Control::GridCharge => format!("Grid charging off: {reason}."),
        Control::OutputMode if call.managed && !cause.forces_solar() => {
            format!("The {} mode timer is over: {reason}. The app decides the mode again.", output_mode_name(run.value))
        }
        Control::OutputMode => {
            let now_on = written.iter().rev().find(|(setting, _)| *setting == Setting::OutputMode).map(|(_, value)| *value);
            let now_on = now_on.or(if cause.forces_solar() { Some(SOLAR_OUTPUT) } else { run.before });
            let back = now_on.map_or_else(String::new, |mode| format!(" Back on {} mode.", output_mode_name(mode)));
            format!("The {} mode timer is over: {reason}.{back}", output_mode_name(run.value))
        }
        Control::SmartLoad => {
            let back = run.before.map_or_else(String::new, |value| format!(" Smart load is {} again.", value_text(Control::SmartLoad, value)));
            format!("The Smart load timer is over: {reason}.{back}")
        }
    };
    let mode = match control {
        Control::GridCharge => "grid_charge_off",
        Control::OutputMode if call.managed && !cause.forces_solar() => "solar",
        Control::OutputMode => if run.before == Some(SBG_OUTPUT) && !cause.forces_solar() { "sbg" } else { "solar" },
        Control::SmartLoad => if run.before == Some(1) { "smart_load_on" } else { "smart_load_off" },
    };
    record(engine, memory, now, mode, None, true, &body);
    if !matches!(cause, Cause::SwitchedOff | Cause::FamilyChoice) {
        let importance = if cause == Cause::BatteryUnread && !run.alerted { Importance::Action } else { Importance::Info };
        tell(engine, control, importance, &body).await;
    }
}

fn hand_back(engine: &Engine<'_>, memory: &mut EngineMemory, mode: Option<u32>, managed: bool) {
    let owned = mode.filter(|_| managed);
    engine.state.set_pending_mode(None);
    memory.probe_restore = None;
    memory.mode_probe_at = Some(Instant::now());
    memory.seen_picks = engine.state.mode_picks();
    let night = &mut memory.night;
    night.last_written_mode = owned;
    night.effective_mode = mode;
    night.user_hold_until = None;
    night.geyser_hold = false;
    night.boost = None;
    night.plan = None;
    night.next_check_at = None;
    night.on_battery_since = None;
    night.verify_started_at = None;
    night.verify_samples.clear();
    if night.phase != NightPhase::Paused {
        night.phase = NightPhase::Deciding;
    }
    let day = &mut memory.day;
    day.last_written_mode = owned;
    day.effective_mode = mode;
    day.user_hold_until = None;
    day.last_write_at = None;
    day.ai_next_at = None;
    day.next_check_at = None;
    if let Some(saved) = memory.restored_modes.as_mut() {
        saved.day_written_mode = None;
        saved.night_written_mode = None;
        saved.probe_restore = None;
    }
    engine.state.wake.notify_one();
}

fn take_over_grid(memory: &mut EngineMemory) {
    let grid = &mut memory.grid;
    let was_active = grid.real.active || grid.sim.active;
    for slot in [&mut grid.real, &mut grid.sim] {
        slot.active = false;
        slot.adopted = false;
    }
    grid.release_pending = false;
    if was_active {
        grid.source_changed();
    }
}

async fn publish_grid(engine: &Engine<'_>, call: &Call<'_>) {
    let now = call.now;
    let book = &engine.state.timed;
    let Some(run) = book.runs().into_iter().find(|run| run.control() == Control::GridCharge && run.live()) else { return };
    let Some(view) = book.views(now).into_iter().find(|view| view.control == Control::GridCharge) else { return };
    let (state, text) = if run.phase == RunPhase::EndFailed {
        (GridChargeState::Failed, run.message.clone().unwrap_or_default())
    } else if run.paused() {
        (GridChargeState::WaitingForGrid, "Waiting for the grid to come back".to_string())
    } else if run.phase == RunPhase::Ending {
        (GridChargeState::Charging, "Switching grid charging off".to_string())
    } else {
        (GridChargeState::Charging, format!("Charging from the grid {}", limits(&run, now)))
    };
    let status = GridChargeStatus {
        state,
        target_soc: run.soc,
        since: Some(run.started_at),
        until: view.ends_at.into_iter().chain(view.estimate_at).min(),
        rate_pct_per_hour: run.rate_pct_per_hour(),
        reason: Some("Charging you started with a limit".into()),
        text: Some(text),
        charger_priority: call.observed.charger,
        simulated: false,
    };
    engine.state.set_status(|current| current.grid_charge = status).await;
}
