use futures_util::future::BoxFuture;

use super::*;
use crate::automation::history::BY_YOU;
use crate::automation::timed::{Control, Setting};

pub(super) const MODE_APPLY_WAIT: Duration = Duration::from_secs(90);
const OUTAGE_READ_FAILURES: usize = 3;
pub(super) const UNREAD_MINUTES: i64 = 15;

#[derive(Debug, Default)]
pub(super) struct BatterySight {
    unread_since: Option<NaiveDateTime>,
    read_since: Option<NaiveDateTime>,
    unread: bool,
}

impl BatterySight {
    pub(super) fn see(&mut self, read: bool, now: NaiveDateTime) -> bool {
        let lasted = |since: NaiveDateTime| now - since >= chrono::Duration::minutes(UNREAD_MINUTES);
        if read {
            self.unread_since = None;
            self.unread &= !lasted(*self.read_since.get_or_insert(now));
        } else {
            self.read_since = None;
            self.unread |= lasted(*self.unread_since.get_or_insert(now));
        }
        self.unread
    }

    pub(super) fn due_in(&self, now: NaiveDateTime) -> Option<Duration> {
        let due = self.unread_since? + chrono::Duration::minutes(UNREAD_MINUTES);
        (!self.unread).then(|| (due - now).to_std().unwrap_or_default().max(FAST_TICK))
    }
}

pub(super) trait ModePort: Send + Sync {
    fn write_output_mode(&self, mode: u32) -> BoxFuture<'_, Result<(), String>>;
}

impl ModePort for SolarClient {
    fn write_output_mode(&self, mode: u32) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.write_output_priority(None, mode.to_string())
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
    }
}

pub(crate) trait SettingPort: Send + Sync {
    fn write_setting(&self, setting: Setting, value: u32) -> BoxFuture<'_, Result<Option<u32>, String>>;
}

impl SettingPort for SolarClient {
    fn write_setting(&self, setting: Setting, value: u32) -> BoxFuture<'_, Result<Option<u32>, String>> {
        Box::pin(async move {
            let written = match setting {
                Setting::OutputMode => self.write_output_priority(None, value.to_string()).await,
                Setting::ChargerPriority => self.write_charger_priority(None, value.to_string()).await,
                Setting::SmartLoad => self.write_smart_load(None, value == 1).await,
            };
            written
                .map(|settings| match setting {
                    Setting::OutputMode => settings.output_source_priority_value,
                    Setting::ChargerPriority => settings.charger_source_priority_value,
                    Setting::SmartLoad => settings.smart_load,
                })
                .map_err(|error| error.to_string())
        })
    }
}

pub(crate) async fn write_and_read_back(port: &dyn SettingPort, setting: Setting, value: u32) -> bool {
    match port.write_setting(setting, value).await {
        Ok(Some(read)) if read == value => true,
        Ok(read) => {
            tracing::warn!("wrote {setting:?} {value} but the inverter reads {read:?}");
            false
        }
        Err(error) => {
            tracing::warn!("could not write {setting:?} {value}: {error}");
            false
        }
    }
}

pub(super) fn retry_due(tries: u32, tried_at: Option<NaiveDateTime>, now: NaiveDateTime) -> bool {
    let wait = PendingMode { tries, ..PendingMode::new(SOLAR_MODE) }.retry_wait();
    tried_at.is_none_or(|at| now < at || (now - at).to_std().is_ok_and(|since| since >= wait))
}

async fn ask_for_mode(engine: &Engine<'_>, memory: &mut EngineMemory, mode: u32, body: &str) {
    if memory.mode_asked != Some(mode) {
        memory.mode_asked = Some(mode);
        engine.notify_family(body).await;
    }
}

async fn ask_after_the_last_try(engine: &Engine<'_>, memory: &mut EngineMemory, switch: PendingMode) {
    let name = output_mode_name(switch.mode);
    let keeps = if switch.safety { " The app tries again every 15 minutes." } else { "" };
    let body = format!(
        "The inverter didn't switch to {name} mode after {} tries — set it to {name} by hand.{keeps}",
        switch.tries
    );
    ask_for_mode(engine, memory, switch.mode, &body).await;
}

pub(super) fn connection_read(state: &AutomationState, memory: &mut EngineMemory) {
    if memory.read_failures >= OUTAGE_READ_FAILURES {
        state.connection_returned();
        memory.mode_asked = None;
    }
    memory.read_failures = 0;
}

pub(super) fn enter_window(state: &AutomationState, memory: &mut EngineMemory, window: Window) {
    if memory.window == Some(window) {
        return;
    }
    let first = memory.window.is_none();
    match window {
        Window::Night => memory.night = NightMemory::default(),
        Window::Day => memory.day = DayMemory::default(),
    }
    memory.window = Some(window);
    let Some(pending) = state.pending_mode().filter(|_| !first) else { return };
    if pending.mode != SOLAR_MODE {
        state.set_pending_mode(None);
        return;
    }
    let solar = Some(SOLAR_MODE);
    match window {
        Window::Night => (memory.night.effective_mode, memory.night.last_written_mode) = (solar, solar),
        Window::Day => (memory.day.effective_mode, memory.day.last_written_mode) = (solar, solar),
    }
}

const FAMILY_HOLD_MIN_MINUTES: i64 = 60;

pub(super) async fn hold_for_family_pick(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading, ctx: &Context) {
    let picks = engine.state.mode_picks();
    if std::mem::replace(&mut memory.seen_picks, picks) == picks || engine.config.dry_run {
        return;
    }
    let noted = engine.state.picked.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    let clock = &ctx.clock;
    let (at, picked) = noted.unwrap_or((clock.now, None));
    let evening = clock.evening_start_on(clock.now.date());
    let next_window = if clock.now < clock.day_start() {
        clock.day_start()
    } else if clock.now < evening {
        evening
    } else {
        clock.sunrise_tomorrow + clock.morning_buffer
    };
    let until = next_window.max(at + chrono::Duration::minutes(FAMILY_HOLD_MIN_MINUTES));
    let mode = picked.or(reading.mode);
    memory.family_hold = Some(FamilyHold { at, until, mode });
    let name = mode.map(output_mode_name).unwrap_or_default();
    let reason = format!("You picked {name} — kept until {}.", clock_time(until));
    engine.record_by(Some(BY_YOU), clock.now, clock.window(), &name.to_ascii_lowercase(), None, None, None, true, &reason);
    engine.set_reason(&reason).await;
}

/// Keeps a picked mode: until when, or none once it is over.
pub(super) async fn family_hold_step(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading, ctx: &Context) -> Option<NaiveDateTime> {
    let now = ctx.clock.now;
    let released = engine.state.release_mode_hold.swap(false, std::sync::atomic::Ordering::SeqCst);
    let mut hold = memory.family_hold;
    if let Some(kept) = hold {
        let timer = engine.state.timed.runs().iter().any(|run| run.live() && run.control() != Control::SmartLoad && run.started_at > kept.at);
        if timer {
            memory.family_hold = None;
            hold = None;
        } else if released || now >= kept.until {
            decide_again(memory);
            hold = None;
        }
    }
    let min = engine.config.min_soc_percent;
    if let Some(kept) = hold {
        let on_sbg = reading.mode.or(kept.mode) == Some(SBG_MODE);
        if on_sbg && guardrails::below_floor(reading.soc, min) && !engine.state.timed.pins_mode() {
            decide_again(memory);
            hold = None;
            if engine.write_mode(SOLAR_MODE).await {
                let written = Some(SOLAR_MODE);
                match memory.window {
                    Some(Window::Day) => (memory.day.effective_mode, memory.day.last_written_mode) = (written, written),
                    _ => (memory.night.effective_mode, memory.night.last_written_mode) = (written, written),
                }
                let reason = format!("Solar mode — the battery reached your {} minimum, so what you picked has ended.", fmt_pct(min));
                engine.record(now, ctx.clock.window(), "solar", None, None, None, true, &reason);
                engine.set_reason(&reason).await;
                engine.notify_action("switch to Solar — battery reached your minimum").await;
            }
        }
    }
    memory.family_hold = hold;
    let until = hold.map(|hold| hold.until);
    engine.state.set_status(|status| status.family_hold_until = until).await;
    let kept = hold.filter(|_| !engine.state.timed.pins_mode())?;
    engine.state.set_pending_mode(None);
    memory.probe_restore = None;
    memory.stuck_sbg_since = None;
    let mode = reading.mode.or(kept.mode);
    match memory.window {
        Some(Window::Day) => {
            let day = &mut memory.day;
            day.user_hold_until = Some(kept.until);
            day.next_check_at = Some(kept.until);
            day.last_written_mode = None;
            day.effective_mode = mode;
        }
        _ => {
            if let Some(boost) = memory.night.boost.take() {
                if boost.smart_load_was_on {
                    write_smart_load(engine, true).await;
                }
                set_boost_status(engine, &memory.night).await;
            }
            let night = &mut memory.night;
            night.phase = NightPhase::UserHold;
            night.user_hold_until = Some(kept.until);
            night.next_check_at = Some(kept.until);
            night.geyser_hold = false;
            night.last_written_mode = None;
            night.effective_mode = mode;
        }
    }
    engine.set_phase(Phase::UserHold).await;
    let name = mode.map(output_mode_name).unwrap_or_default();
    engine.set_reason(&format!("You picked {name} — kept until {}.", clock_time(kept.until))).await;
    Some(kept.until)
}

fn decide_again(memory: &mut EngineMemory) {
    memory.family_hold = None;
    let night = &mut memory.night;
    night.user_hold_until = None;
    night.next_check_at = None;
    night.plan = None;
    night.on_battery_since = None;
    night.verify_started_at = None;
    night.verify_samples.clear();
    if night.phase != NightPhase::Paused {
        night.phase = NightPhase::Deciding;
    }
    let day = &mut memory.day;
    day.user_hold_until = None;
    day.next_check_at = None;
    day.ai_next_at = None;
}

fn keep_family_mode(memory: &mut EngineMemory, reading: &EngineReading, ctx: &Context) -> NaiveDateTime {
    let now = ctx.clock.now;
    match memory.window {
        Some(Window::Day) => {
            let until = (now + chrono::Duration::minutes(USER_HOLD_MINUTES)).min(ctx.clock.evening_start_on(now.date()));
            let day = &mut memory.day;
            day.user_hold_until = Some(until);
            day.last_written_mode = None;
            day.effective_mode = reading.mode;
            until
        }
        _ => {
            let until = now + chrono::Duration::minutes(NIGHT_USER_HOLD_MINUTES);
            let night = &mut memory.night;
            night.phase = NightPhase::UserHold;
            night.user_hold_until = Some(until);
            night.last_written_mode = None;
            night.effective_mode = reading.mode;
            until
        }
    }
}

pub(super) async fn hold_unread(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading, ctx: &Context) -> Duration {
    let config = engine.config;
    let now = ctx.clock.now;
    let window = memory.window.unwrap_or(Window::Night);
    let settled = memory.mode_probe_at.is_none_or(|at| at.elapsed() >= MODE_PROBE_QUIET)
        && engine.state.pending_mode().is_none()
        && memory.probe_restore.is_none();
    let written = match window {
        Window::Day => memory.day.last_written_mode,
        Window::Night => memory.night.last_written_mode,
    };
    if settled && guardrails::user_took_over(reading.mode, written, config.dry_run) {
        let until = keep_family_mode(memory, reading, ctx);
        let name = reading.mode.map(output_mode_name).unwrap_or_default();
        engine
            .notify_info(&format!("You switched the output to {name} — the app keeps it and decides again at {}", clock_time(until)))
            .await;
    }
    let hold = match window {
        Window::Day => &mut memory.day.user_hold_until,
        Window::Night => &mut memory.night.user_hold_until,
    };
    if hold.is_some_and(|until| now < until) {
        engine.set_phase(Phase::UserHold).await;
        return normal_interval(config);
    }
    *hold = None;
    if window == Window::Night {
        let night = &mut memory.night;
        if let Some(boost) = night.boost.take() {
            if boost.smart_load_was_on {
                write_smart_load(engine, true).await;
            }
            set_boost_status(engine, night).await;
        }
        if matches!(night.phase, NightPhase::Verifying | NightPhase::OnBattery | NightPhase::UserHold) {
            night.phase = NightPhase::Deciding;
            night.plan = None;
            night.next_check_at = None;
            night.on_battery_since = None;
            night.verify_started_at = None;
            night.verify_samples.clear();
        }
    }
    let believed = match window {
        Window::Day => memory.day.effective_mode,
        Window::Night => memory.night.effective_mode,
    };
    let mode = if config.dry_run { believed.or(reading.mode) } else { reading.mode.or(believed) };
    let switching = engine.state.pending_mode().map(|pending| pending.mode);
    let reason = "Solar mode — the battery % can't be read, so the app doesn't run the house from the battery.";
    let on_sbg = switching == Some(SBG_MODE) || (switching.is_none() && mode == Some(SBG_MODE));
    if on_sbg && engine.write_mode(SOLAR_MODE).await {
        let written = (!config.dry_run).then_some(SOLAR_MODE);
        match window {
            Window::Day => {
                memory.day.last_write_at = written.map(|_| Instant::now());
                memory.day.last_written_mode = written;
                memory.day.effective_mode = Some(SOLAR_MODE);
            }
            Window::Night => {
                memory.night.last_write_at = written.map(|_| Instant::now());
                memory.night.last_written_mode = written;
                memory.night.effective_mode = Some(SOLAR_MODE);
            }
        }
        engine.record(now, window, "solar", None, None, None, true, reason);
        engine.notify_action("switch to Solar — the battery % can't be read").await;
    }
    engine.set_phase(if window == Window::Day { Phase::Day } else { Phase::NightReserve }).await;
    engine.set_reason(reason).await;
    normal_interval(config)
}

fn still_wanted(engine: &Engine<'_>, memory: &EngineMemory, reading: &EngineReading, ctx: &Context, mode: u32) -> bool {
    let config = engine.config;
    if !config.battery_source.reads_battery() || engine.state.battery_unread.load(std::sync::atomic::Ordering::SeqCst) {
        return mode == SOLAR_MODE;
    }
    if memory.window == Some(Window::Day) {
        let day = &memory.day;
        let at_floor = reading.soc.is_some_and(|soc| soc <= day_floor(config));
        let done = sun_is_done(ctx, reading);
        let lend = lend_budget(ctx, reading, config);
        let grid_loads = memory.loads.grid_now().is_some();
        return if mode == SBG_MODE {
            day.user_hold_until.is_none() && !at_floor && !done && !grid_loads && lend.is_none_or(|lend| lend > 0.0)
        } else {
            at_floor
                || done
                || grid_loads
                || lend.map_or_else(
                    || sky_now(day.effective_mode, ctx, reading) != Some(Sky::Sun),
                    |lend| lend < LEND_BACK_PTS,
                )
        };
    }
    if mode != SBG_MODE {
        return true;
    }
    let night = &memory.night;
    let reserve = night.plan.as_ref().map_or(config.min_soc_percent, |plan| plan.reserve_soc);
    !night.geyser_hold
        && (night.boost.is_some() || matches!(night.phase, NightPhase::Verifying | NightPhase::OnBattery))
        && reading.soc.is_none_or(|soc| soc > reserve)
}

pub(super) async fn follow_mode_write(
    engine: &Engine<'_>,
    memory: &mut EngineMemory,
    reading: &EngineReading,
    ctx: &Context,
) {
    if engine.config.dry_run {
        engine.state.set_pending_mode(None);
        return;
    }
    if memory.mode_asked.is_some() && memory.mode_asked == reading.mode {
        memory.mode_asked = None;
    }
    let Some(mut switch) = engine.state.mode_switch() else { return };
    let Some(seen) = reading.mode else { return };
    if seen == switch.mode {
        confirm_mode(engine, memory, reading, switch.mode).await;
        return;
    }
    let now = ctx.clock.now;
    if switch.from.is_some_and(|from| from != seen) {
        engine.state.set_pending_mode(None);
        unwind(memory, seen, now);
        return;
    }
    switch.from = Some(seen);
    switch.safety = switch.mode == SOLAR_MODE && reading.soc.is_some_and(|soc| soc <= day_floor(engine.config));
    engine.state.set_pending_mode(Some(switch));
    if switch.gave_up.is_some() || switch.at.elapsed() < switch.retry_wait() {
        return;
    }
    if !still_wanted(engine, memory, reading, ctx, switch.mode) {
        engine.state.set_pending_mode(None);
        unwind(memory, seen, now);
        return;
    }
    if switch.tries < MODE_WRITE_TRIES {
        engine.write_mode(switch.mode).await;
        return;
    }
    ask_after_the_last_try(engine, memory, switch).await;
    switch.gave_up = Some(Instant::now());
    engine.state.set_pending_mode(Some(switch));
    unwind(memory, seen, now);
    if memory.probe_restore == Some(switch.mode) {
        memory.probe_restore = None;
    }
}

async fn confirm_mode(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading, mode: u32) {
    engine.state.set_pending_mode(None);
    memory.mode_asked = None;
    let believed = match memory.window {
        Some(Window::Day) => memory.day.effective_mode,
        _ => memory.night.effective_mode,
    };
    let unrecorded = believed != Some(mode);
    memory.night.effective_mode = Some(mode);
    memory.day.effective_mode = Some(mode);
    memory.night.last_written_mode = Some(mode);
    memory.day.last_written_mode = Some(mode);
    if !unrecorded {
        return;
    }
    let night = &mut memory.night;
    if mode == SOLAR_MODE && memory.window == Some(Window::Night) && matches!(night.phase, NightPhase::Verifying | NightPhase::OnBattery) {
        let reached = night.plan.as_ref().zip(reading.soc).is_some_and(|(plan, soc)| soc <= plan.reserve_soc);
        night.phase = if reached { NightPhase::ReserveKept } else { NightPhase::Deciding };
        night.next_check_at = None;
        night.on_battery_since = None;
        night.verify_started_at = None;
        night.verify_samples.clear();
    }
    engine.notify_info(&format!("The inverter is on {} mode now", output_mode_name(mode))).await;
}

fn unwind(memory: &mut EngineMemory, seen: u32, now: NaiveDateTime) {
    memory.night.effective_mode = Some(seen);
    memory.day.effective_mode = Some(seen);
    memory.night.last_written_mode = None;
    memory.day.last_written_mode = None;
    if memory.window != Some(Window::Night) {
        return;
    }
    let night = &mut memory.night;
    match (seen, night.phase) {
        (SOLAR_MODE, NightPhase::Verifying | NightPhase::OnBattery) => {
            night.phase = NightPhase::Deciding;
            night.next_check_at = Some(now + chrono::Duration::minutes(AI_RETRY_MINUTES));
            night.engagements = night.engagements.saturating_sub(1);
            night.plan = None;
            night.on_battery_since = None;
            night.verify_started_at = None;
            night.verify_samples.clear();
        }
        (SBG_MODE, NightPhase::ReserveKept) => night.phase = NightPhase::OnBattery,
        _ => {}
    }
}

pub(super) async fn probe_to_sbg(
    port: &dyn ModePort,
    memory: &mut EngineMemory,
    mode: Option<u32>,
    grid_on: Option<bool>,
    allowed: bool,
) -> Option<Option<u32>> {
    if mode == Some(SBG_MODE) || grid_on == Some(false) {
        return Some(None);
    }
    let previous = mode.filter(|_| allowed)?;
    memory.probe_restore = Some(previous);
    memory.mode_probe_at = Some(Instant::now());
    if let Err(error) = port.write_output_mode(SBG_MODE).await {
        tracing::warn!("geyser check: could not switch to SBG: {error}");
        return None;
    }
    tracing::info!("geyser check: SBG for a minute so the battery shows the press");
    Some(Some(previous))
}

pub(super) async fn settle_probe(engine: &Engine<'_>, memory: &mut EngineMemory, reading: &EngineReading) {
    let picked = engine.state.mode_picked.swap(false, std::sync::atomic::Ordering::SeqCst);
    let replaced = engine.state.pending_mode().is_some_and(|pending| Some(pending.mode) != memory.probe_restore);
    if picked || replaced {
        memory.probe_restore = None;
    }
    let Some(previous) = memory.probe_restore else { return };
    if engine.config.dry_run || memory.mode_probe_at.is_some_and(|at| at.elapsed() < MODE_APPLY_WAIT) {
        return;
    }
    match reading.mode {
        Some(SBG_MODE) => {
            engine.write_mode(previous).await;
            let spent = engine.state.mode_switch().filter(|switch| {
                switch.mode == previous
                    && switch.tries >= MODE_WRITE_TRIES
                    && (switch.gave_up.is_some() || switch.at.elapsed() >= switch.retry_wait())
            });
            if let Some(switch) = spent {
                ask_after_the_last_try(engine, memory, switch).await;
            }
        }
        Some(_) => memory.probe_restore = None,
        None => {}
    }
}

pub(super) async fn offline_checks(
    engine: &Engine<'_>,
    memory: &mut EngineMemory,
    reading: &EngineReading,
    now: NaiveDateTime,
    charger: &dyn gridcharge::ChargerPort,
) {
    if grid_charge_stop_offline(engine, memory, reading, now, charger).await {
        engine
            .notify_family(
                "Grid charging reached its limit and the inverter's cloud is unreachable — set the charger source to Solar by hand. The app switches it off when the connection returns.",
            )
            .await;
    }
    let config = engine.config;
    let window = memory.window.unwrap_or(Window::Night);
    let believed = match window {
        Window::Night => memory.night.effective_mode,
        Window::Day => memory.day.effective_mode,
    };
    let Some(soc) = reading.soc else { return };
    let restored = memory.restored_modes.as_ref().filter(|saved| saved.usable(now));
    let restored = restored.and_then(|saved| saved.night_written_mode.or(saved.day_written_mode));
    if believed.or(memory.last_mode).or(restored) != Some(SBG_MODE) || reading.grid_on() == Some(false) {
        return;
    }
    let needed = match window {
        _ if memory.family_hold.is_some_and(|hold| now < hold.until) => soc < config.min_soc_percent,
        Window::Day => {
            let held = memory.day.user_hold_until.is_some_and(|hold| now < hold);
            !held && soc <= day_floor(config) && reading.battery_a.is_some_and(|amps| amps < -DAY_DRAIN_A)
        }
        Window::Night => {
            let on_plan = matches!(memory.night.phase, NightPhase::Verifying | NightPhase::OnBattery);
            soc < config.min_soc_percent
                || (on_plan && memory.night.plan.as_ref().is_some_and(|plan| soc <= plan.reserve_soc))
        }
    };
    if !needed {
        return;
    }
    if let Some(mut switch) = engine.state.mode_switch().filter(|switch| switch.mode == SOLAR_MODE) {
        switch.safety = soc <= day_floor(config);
        engine.state.set_pending_mode(Some(switch));
        if !switch.may_write() {
            return;
        }
    }
    let at = fmt_pct(soc.round());
    if !engine.write_mode(SOLAR_MODE).await {
        let body = format!(
            "The inverter's cloud is unreachable and the battery is at {at} — set the inverter to Solar by hand. The app switches it when the connection returns."
        );
        ask_for_mode(engine, memory, SOLAR_MODE, &body).await;
        return;
    }
    let written = (!config.dry_run).then_some(SOLAR_MODE);
    match window {
        Window::Night => {
            memory.night.effective_mode = Some(SOLAR_MODE);
            memory.night.last_written_mode = written;
            if matches!(memory.night.phase, NightPhase::Verifying | NightPhase::OnBattery) {
                memory.night.phase = NightPhase::ReserveKept;
                memory.night.next_check_at = None;
            }
        }
        Window::Day => {
            memory.day.effective_mode = Some(SOLAR_MODE);
            memory.day.last_written_mode = written;
            memory.day.budget_spent = true;
        }
    }
    let reason = format!("Solar mode — the battery is at {at}, checked from the battery monitor while the inverter's cloud is unreachable.");
    engine.record(now, window, "solar", None, None, None, true, &reason);
    engine.notify_action(&format!("switch to Solar — the battery is at {at}")).await;
}
