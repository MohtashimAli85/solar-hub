use futures_util::future::BoxFuture;

use super::*;
use crate::automation::{GridChargeState, GridChargeStatus};

pub(super) const GRID_START_SHORTFALL_PTS: f64 = 2.0;
pub(super) const GRID_TARGET_MARGIN_MAX_PTS: f64 = 5.0;
pub(super) const GRID_CHECK_SETTLE: chrono::Duration = chrono::Duration::minutes(2);
pub(super) const GRID_CHECK_AFTER: chrono::Duration = chrono::Duration::minutes(10);
pub(super) const GRID_CHECK_MIN_AMPS: f64 = 0.5;
pub(super) const GRID_CHECK_MIN_SAMPLES: usize = 3;
pub(super) const GRID_RESTART_GAP_MINUTES: i64 = 15;
pub(super) const GRID_MAX_STARTS_PER_NIGHT: u32 = 6;
pub(super) const GRID_DEFAULT_UTILITY_A: f64 = 20.0;
pub(super) const GRID_RATE_FRACTION: f64 = 0.8;
pub(super) const SPARE_SUN_W: f64 = 200.0;
pub(super) const GRID_ADOPT_HOURS: i64 = 12;
pub(super) const GRID_PEAK_SAFETY_MARGIN_PTS: f64 = 5.0;
pub(super) const GRID_ACTIVE_TICK: Duration = Duration::from_secs(300);
pub(super) const GRID_WRITE_TRIES: usize = 2;
const CHARGER_SOLAR: u32 = 0;
const CHARGER_UTILITY_OR_SOLAR: u32 = 1;

pub(super) trait ChargerPort: Send + Sync {
    fn write_priority(&self, value: u32) -> BoxFuture<'_, Result<Option<u32>, String>>;
}

impl ChargerPort for SolarClient {
    fn write_priority(&self, value: u32) -> BoxFuture<'_, Result<Option<u32>, String>> {
        Box::pin(async move {
            self.write_charger_priority(None, value.to_string())
                .await
                .map(|settings| settings.charger_source_priority_value)
                .map_err(|error| error.to_string())
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct GridNeed {
    pub window: Window,
    pub soc: f64,
    pub critical_soc: Option<f64>,
    pub refill_reserve_soc: f64,
    pub cap_soc: f64,
    pub target_soc: Option<f64>,
    pub shortfall_pct: f64,
    pub rate_pct_per_hour: f64,
    pub rate_measured: bool,
    pub end: NaiveDateTime,
    pub hours_left: f64,
    pub reachable_soc: f64,
    pub sunset_soc: Option<f64>,
    pub spare_sun_w: Option<f64>,
}

impl GridNeed {
    pub(super) fn below_critical(&self) -> bool {
        self.critical_soc.is_some_and(|critical| self.soc < critical)
    }

    pub(super) fn sun_cannot_fix(&self) -> bool {
        match self.window {
            Window::Night => true,
            Window::Day => {
                let short = matches!((self.sunset_soc, self.target_soc), (Some(sunset), Some(target)) if sunset < target);
                short && !self.spare_sun_w.is_some_and(|spare| spare >= SPARE_SUN_W)
            }
        }
    }

    pub(super) fn allowed(&self) -> bool {
        self.below_critical() && self.sun_cannot_fix()
    }

    fn done_at(&self, now: NaiveDateTime, target: f64) -> NaiveDateTime {
        let hours = if self.rate_pct_per_hour > 0.0 { (target - self.soc).max(0.0) / self.rate_pct_per_hour } else { self.hours_left };
        if hours >= self.hours_left {
            self.end
        } else {
            now + chrono::Duration::seconds((hours * 3600.0).round() as i64)
        }
    }
}

pub(super) fn grid_need(
    ctx: &Context,
    reading: &EngineReading,
    config: &AutomationConfig,
    window: Window,
    measured_a: Option<f64>,
) -> Option<GridNeed> {
    let soc = reading.soc?;
    let rated_ah = reading.rated_capacity_ah;
    if rated_ah <= 0.0 {
        return None;
    }
    let now = ctx.clock.now;
    let end = ctx.clock.next_sunrise() + ctx.clock.morning_buffer;
    let hours_left = ((end - now).num_minutes().max(0) as f64) / 60.0;
    let standby = standby_reserve(ctx, reading, config);
    let critical_soc = outage_reserve(ctx, reading, window, standby, hours_left);
    let refill_reserve_soc = night_requirement(refill_outlook(ctx, reading, config).as_ref(), standby, soc).min_reserve;
    let cap_soc = config.grid_charge_max_soc.min(MAX_RESERVE_SOC);
    let target_soc = critical_soc.map(|critical| critical.ceil().min(cap_soc).min(MAX_RESERVE_SOC));
    let measured = measured_a.filter(|amps| *amps > 0.0);
    let amps = measured.unwrap_or_else(|| GRID_RATE_FRACTION * reading.utility_charge_a.unwrap_or(GRID_DEFAULT_UTILITY_A));
    let rate_pct_per_hour = amps * soc_per_ah(rated_ah);
    let (sunset_soc, spare_sun_w) = match window {
        Window::Day => (projected_sunset_soc(ctx, reading, config), reading.pv_w.zip(reading.load_w).map(|(pv, load)| pv - load)),
        Window::Night => (None, None),
    };
    Some(GridNeed {
        window,
        soc,
        critical_soc,
        refill_reserve_soc,
        cap_soc,
        target_soc,
        shortfall_pct: target_soc.map_or(0.0, |target| (target - soc).max(0.0)),
        rate_pct_per_hour,
        rate_measured: measured.is_some(),
        end,
        hours_left,
        reachable_soc: (soc + rate_pct_per_hour * hours_left).min(100.0),
        sunset_soc,
        spare_sun_w,
    })
}

fn outage_reserve(ctx: &Context, reading: &EngineReading, window: Window, standby: f64, hours_left: f64) -> Option<f64> {
    let take_over = (ctx.clock.sunrise_today + ctx.clock.morning_buffer).time();
    let outage = longest_outage_before_sun(&ctx.long_outages, take_over)?;
    let load = sleeping_load_w(&ctx.profile).or_else(|| reading.load_w.filter(|_| window == Window::Night))?;
    let per_hour = soc_per_hour_at(load, reading.rated_capacity_ah, pack_volts(reading))?;
    let hours = before_sun_hours(outage.start, outage.minutes, take_over).min(hours_left);
    Some(reserve_to_cover(standby, hours, per_hour))
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct AiGridPlan {
    pub on: bool,
    pub target_soc: f64,
    pub valid_until: NaiveDateTime,
    pub reason: String,
    pub model: Option<String>,
}

impl AiGridPlan {
    fn live(&self, now: NaiveDateTime) -> bool {
        self.valid_until > now
    }

    pub(super) fn purpose(&self) -> String {
        format!("the AI's plan ({})", self.reason.trim().trim_end_matches('.'))
    }
}

pub(super) fn ai_target(plan: &AiGridPlan, need: &GridNeed) -> f64 {
    let low = need.target_soc.unwrap_or(need.soc);
    let high = (low + GRID_TARGET_MARGIN_MAX_PTS).ceil().min(need.cap_soc).min(MAX_RESERVE_SOC).max(low);
    if plan.target_soc.is_finite() { plan.target_soc.ceil().clamp(low, high) } else { low }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Want {
    pub target_soc: f64,
    pub purpose: String,
    pub model: Option<String>,
}

fn night_word(now: NaiveDateTime) -> &'static str {
    if now.hour() >= 12 { "tonight's" } else { "the night's" }
}

fn rule_purpose(need: &GridNeed, now: NaiveDateTime) -> String {
    let limited = need.critical_soc.is_some_and(|critical| critical.ceil() > need.cap_soc);
    let cap = if limited { format!(" (limited to {:.0}%)", need.cap_soc) } else { String::new() };
    match need.window {
        Window::Day => format!("tonight's outage reserve{cap}, as the sun left today can't lift the battery to it"),
        Window::Night => format!("{} outage reserve{cap}", night_word(now)),
    }
}

pub(super) fn code_rule(need: &GridNeed, now: NaiveDateTime) -> Option<Want> {
    let target = need.target_soc?;
    (need.allowed() && need.shortfall_pct >= GRID_START_SHORTFALL_PTS)
        .then(|| Want { target_soc: target, purpose: rule_purpose(need, now), model: None })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StopCause {
    TargetReached,
    SunCanFix,
    NoReserve,
    ModeChanged,
    PlanEnded,
    Peak,
    FailedTonight,
    NotSeen,
    AiOff,
    Released,
}

impl StopCause {
    fn silent(self) -> bool {
        matches!(self, StopCause::FailedTonight | StopCause::NotSeen)
    }

    fn text(self, config: &AutomationConfig, target: Option<f64>) -> String {
        match self {
            StopCause::TargetReached => match target {
                Some(target) => format!("the battery reached the {target:.0}% target"),
                None => "the battery reached its target".into(),
            },
            StopCause::SunCanFix => "the sun left today can lift the battery to the reserve, or there is spare sun".into(),
            StopCause::NoReserve => "there is no recorded outage to cover any more".into(),
            StopCause::ModeChanged => "the house is no longer on Solar output mode".into(),
            StopCause::PlanEnded => "the plan ended when the sun takes over".into(),
            StopCause::Peak => format!("peak hours {} avoided", peak_label(config)),
            StopCause::FailedTonight => "grid charging failed tonight".into(),
            StopCause::NotSeen => "grid charging was not seen on the battery monitor".into(),
            StopCause::AiOff => "the AI plan no longer wants it".into(),
            StopCause::Released => "automation no longer manages grid charging".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Verdict {
    Idle,
    PausedPeak,
    Start(Want),
    Hold { target_soc: f64 },
    Stop(StopCause),
}

pub(super) struct Facts<'a> {
    pub now: NaiveDateTime,
    pub night: NaiveDate,
    pub config: &'a AutomationConfig,
    pub need: Option<&'a GridNeed>,
    pub mode: Option<u32>,
    pub grid_on: Option<bool>,
    pub real_soc: bool,
    pub state: &'a SavedGridCharge,
    pub ai: Option<&'a AiGridPlan>,
}

pub(super) fn peak_blocked(config: &AutomationConfig, now: NaiveDateTime, soc: Option<f64>) -> bool {
    config.in_peak(now.time()) && soc.is_some_and(|soc| soc > config.min_soc_percent + GRID_PEAK_SAFETY_MARGIN_PTS)
}

pub(super) fn decide(facts: &Facts<'_>) -> Verdict {
    let Facts { now, night, config, need, state, .. } = *facts;
    if state.active {
        return decide_active(facts);
    }
    let Some(need) = need else { return Verdict::Idle };
    if !need.allowed() {
        return Verdict::Idle;
    }
    let want = match facts.ai {
        Some(plan) if plan.on => (need.shortfall_pct > 0.0).then(|| Want {
            target_soc: ai_target(plan, need),
            purpose: plan.purpose(),
            model: plan.model.clone(),
        }),
        Some(_) => None,
        None => code_rule(need, now),
    };
    let Some(want) = want else { return Verdict::Idle };
    let waited = state
        .last_stop_at
        .is_none_or(|stopped| now - stopped >= chrono::Duration::minutes(GRID_RESTART_GAP_MINUTES));
    let ready = facts.grid_on == Some(true)
        && facts.mode == Some(SOLAR_MODE)
        && facts.real_soc
        && state.failed_on != Some(night)
        && state.user_off_on != Some(night)
        && state.starts_on(night) < GRID_MAX_STARTS_PER_NIGHT
        && waited
        && now < need.end;
    if !ready {
        return Verdict::Idle;
    }
    if peak_blocked(config, now, Some(need.soc)) {
        return Verdict::PausedPeak;
    }
    Verdict::Start(want)
}

fn decide_active(facts: &Facts<'_>) -> Verdict {
    let Facts { now, night, config, need, state, .. } = *facts;
    if state.failed_on == Some(night) {
        return Verdict::Stop(StopCause::FailedTonight);
    }
    if facts.mode.is_some_and(|mode| mode != SOLAR_MODE) {
        return Verdict::Stop(StopCause::ModeChanged);
    }
    if state.end.or(need.map(|need| need.end)).is_some_and(|end| now >= end) {
        return Verdict::Stop(StopCause::PlanEnded);
    }
    if state.adopted {
        let target = config.grid_charge_max_soc;
        if need.is_some_and(|need| need.soc >= target) {
            return Verdict::Stop(StopCause::TargetReached);
        }
        return Verdict::Hold { target_soc: target };
    }
    if need.is_some_and(|need| need.critical_soc.is_none()) {
        return Verdict::Stop(StopCause::NoReserve);
    }
    let target = match (need, facts.ai) {
        (Some(need), Some(plan)) if plan.on && need.shortfall_pct > 0.0 => ai_target(plan, need),
        (Some(need), _) => need.target_soc.unwrap_or(need.soc),
        (None, _) => state.target_soc.unwrap_or(MAX_RESERVE_SOC),
    };
    if need.is_some_and(|need| need.soc >= target || !need.below_critical()) {
        return Verdict::Stop(StopCause::TargetReached);
    }
    if need.is_some_and(|need| !need.sun_cannot_fix()) {
        return Verdict::Stop(StopCause::SunCanFix);
    }
    if facts.ai.is_some_and(|plan| !plan.on) {
        return Verdict::Stop(StopCause::AiOff);
    }
    if peak_blocked(config, now, need.map(|need| need.soc)) {
        return Verdict::Stop(StopCause::Peak);
    }
    Verdict::Hold { target_soc: target }
}

fn hour_number(hour: u32) -> u32 {
    match hour % 12 {
        0 => 12,
        other => other,
    }
}

fn meridiem(hour: u32) -> &'static str {
    if hour % 24 < 12 { "AM" } else { "PM" }
}

fn hour_label(hour: u32) -> String {
    format!("{} {}", hour_number(hour), meridiem(hour))
}

pub(super) fn peak_label(config: &AutomationConfig) -> String {
    let (start, end) = (config.peak_start_hour, config.peak_end_hour);
    if meridiem(start) == meridiem(end) {
        format!("{}–{} {}", hour_number(start), hour_number(end), meridiem(end))
    } else {
        format!("{}–{}", hour_label(start), hour_label(end))
    }
}

fn rate_text(rate: f64, measured: bool) -> String {
    let value = if rate >= 1.5 { format!("{rate:.0}") } else { format!("{rate:.1}") };
    format!("about {value}%/h{}", if measured { " (measured)" } else { "" })
}

fn headline(target: f64, purpose: &str) -> String {
    format!("Charging from the grid to {target:.0}% for {purpose}")
}

fn slot_headline(slot: &SavedGridCharge, target: f64, purpose: &str) -> String {
    if slot.adopted { format!("Charging you started: kept going to {target:.0}%") } else { headline(target, purpose) }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedGridCharge {
    pub active: bool,
    pub since: Option<NaiveDateTime>,
    pub target_soc: Option<f64>,
    pub reason: Option<String>,
    pub started_soc: Option<f64>,
    pub end: Option<NaiveDateTime>,
    pub adopted: bool,
    pub failed_on: Option<NaiveDate>,
    pub failed_not_seen: bool,
    pub failure_notified_on: Option<NaiveDate>,
    pub user_off_on: Option<NaiveDate>,
    pub starts: u32,
    pub starts_night: Option<NaiveDate>,
    pub last_stop_at: Option<NaiveDateTime>,
    pub measured_charge_a: Option<f64>,
}

impl SavedGridCharge {
    fn starts_on(&self, night: NaiveDate) -> u32 {
        if self.starts_night == Some(night) { self.starts } else { 0 }
    }
}

#[derive(Default)]
pub(super) struct GridMemory {
    pub real: SavedGridCharge,
    pub sim: SavedGridCharge,
    pub loaded: bool,
    pub saved: Option<SavedGridCharge>,
    pub startup_seen: bool,
    pub startup_pending: bool,
    pub release_pending: bool,
    pub stop_alerted: bool,
    pub check_base: Option<NaiveDateTime>,
    pub samples: Vec<f64>,
    pub verified: bool,
    pub grid_was_on: Option<bool>,
    pub sim_gain: f64,
    pub sim_rate: f64,
    pub sim_updated_at: Option<NaiveDateTime>,
    pub sim_night: Option<NaiveDate>,
    pub ai_plan: Option<AiGridPlan>,
}

impl GridMemory {
    fn slot(&mut self, dry_run: bool) -> &mut SavedGridCharge {
        if dry_run { &mut self.sim } else { &mut self.real }
    }

    fn slot_ref(&self, dry_run: bool) -> &SavedGridCharge {
        if dry_run { &self.sim } else { &self.real }
    }

    pub(super) fn reset_runtime(&mut self) {
        self.sim = SavedGridCharge::default();
        self.sim_gain = 0.0;
        self.sim_rate = 0.0;
        self.sim_updated_at = None;
        self.sim_night = None;
        self.ai_plan = None;
        self.source_changed();
    }

    pub(super) fn source_changed(&mut self) {
        self.check_base = None;
        self.samples.clear();
        self.verified = false;
        self.grid_was_on = None;
    }

    fn roll_sim(&mut self, night: NaiveDate) {
        if self.sim_night != Some(night) {
            self.sim = SavedGridCharge::default();
            self.sim_gain = 0.0;
            self.sim_updated_at = None;
            self.sim_night = Some(night);
        }
    }

    fn advance_sim(&mut self, now: NaiveDateTime, grid_on: Option<bool>) {
        if let Some(last) = self.sim_updated_at.filter(|_| self.sim.active && grid_on == Some(true)) {
            let hours = (now - last).num_seconds().max(0) as f64 / 3600.0;
            self.sim_gain += self.sim_rate * hours;
        }
        self.sim_updated_at = Some(now);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Write {
    Done,
    Refused,
    Unknown,
}

struct Step<'a, 'e> {
    engine: &'a Engine<'e>,
    port: &'a dyn ChargerPort,
    reading: &'a EngineReading,
    window: Window,
    now: NaiveDateTime,
    night: NaiveDate,
    dry: bool,
}

impl Step<'_, '_> {
    async fn write(&self, value: u32) -> Write {
        let mut outcome = Write::Unknown;
        for attempt in 1..=GRID_WRITE_TRIES {
            match self.port.write_priority(value).await {
                Ok(Some(read)) if read == value => return Write::Done,
                Ok(Some(read)) => {
                    tracing::warn!("grid charging: wrote charger priority {value} but the inverter reads {read} (try {attempt})");
                    outcome = Write::Refused;
                }
                Ok(None) => {
                    tracing::warn!("grid charging: wrote charger priority {value} but could not read it back (try {attempt})");
                    outcome = Write::Unknown;
                }
                Err(error) => {
                    tracing::warn!("grid charging: could not write charger priority {value}: {error} (try {attempt})");
                    outcome = Write::Unknown;
                }
            }
        }
        outcome
    }

    async fn alert_failure(&self, slot: &mut SavedGridCharge, text: &str) {
        if slot.failure_notified_on != Some(self.night) {
            slot.failure_notified_on = Some(self.night);
            self.engine.notify_alert(text).await;
        }
    }

    async fn settle_real(&self, g: &mut GridMemory, startup: bool) -> Option<Duration> {
        let priority = self.reading.charger_priority;
        if g.real.active {
            let settled = startup || g.real.since.is_none_or(|since| self.now >= since + GRID_CHECK_SETTLE);
            if settled && priority.is_some_and(|value| value != CHARGER_UTILITY_OR_SOLAR) {
                let by_hand = !startup;
                let slot = &mut g.real;
                slot.active = false;
                slot.adopted = false;
                slot.last_stop_at = Some(self.now);
                if by_hand {
                    slot.user_off_on = Some(self.night);
                }
                g.source_changed();
                let target = g.real.target_soc;
                let reason = if by_hand {
                    "The charger setting was changed outside the app, so the app stopped managing grid charging for tonight"
                } else {
                    "The charger setting was already off when the app started, so grid charging is no longer running"
                };
                self.engine.record(self.now, self.window, "grid_charge_off", target, None, None, false, reason);
                self.engine.notify_info(reason).await;
            }
            return None;
        }
        if priority != Some(CHARGER_UTILITY_OR_SOLAR) {
            g.release_pending = false;
            return None;
        }
        let settled = g.real.last_stop_at.is_none_or(|stopped| self.now >= stopped + GRID_CHECK_SETTLE);
        if !g.release_pending && !settled {
            return None;
        }
        let cap = self.engine.config.grid_charge_max_soc;
        if g.release_pending || self.reading.soc.is_some_and(|soc| soc >= cap) {
            tracing::info!("grid charging is on with no charge of ours to keep going; switching it off");
            let done = self.write(CHARGER_SOLAR).await == Write::Done;
            g.release_pending = !done;
            if done {
                let reason = if self.reading.soc.is_some_and(|soc| soc >= cap) {
                    let battery = self.reading.soc.map_or(String::new(), |soc| format!(" at {soc:.0}%"));
                    format!("Grid charging off — the battery is already{battery}, past the {cap:.0}% limit")
                } else {
                    "Grid charging off — the app's own switch-on was not confirmed, so it was put back to Solar".to_string()
                };
                self.engine.record(self.now, self.window, "grid_charge_off", Some(cap), None, None, true, &reason);
                self.engine.notify_info(&reason).await;
            }
            return Some(FAST_TICK);
        }
        self.adopt(g, cap).await;
        None
    }

    async fn adopt(&self, g: &mut GridMemory, cap: f64) {
        let slot = &mut g.real;
        slot.active = true;
        slot.adopted = true;
        slot.since = Some(self.now);
        slot.target_soc = Some(cap);
        slot.reason = Some("charging you started".into());
        slot.started_soc = self.reading.soc;
        slot.end = Some(self.now + chrono::Duration::hours(GRID_ADOPT_HOURS));
        slot.failed_on = None;
        slot.failed_not_seen = false;
        slot.user_off_on = None;
        g.check_base = Some(self.now);
        g.samples.clear();
        g.verified = false;
        g.stop_alerted = false;
        g.grid_was_on = self.reading.grid_on();
        let reason = format!("Charging you started: kept going to {cap:.0}%");
        self.engine.record(self.now, self.window, "grid_charge_on", Some(cap), None, None, true, &reason);
        self.engine.notify_info(&reason).await;
    }

    async fn start(&self, g: &mut GridMemory, want: &Want, need: &GridNeed) {
        let config = self.engine.config;
        let target = want.target_soc;
        if !self.dry {
            let outcome = self.write(CHARGER_UTILITY_OR_SOLAR).await;
            if outcome != Write::Done {
                g.release_pending = outcome == Write::Unknown;
                let slot = &mut g.real;
                slot.failed_on = Some(self.night);
                slot.failed_not_seen = false;
                self.alert_failure(slot, "Grid charging failed — the inverter did not accept the setting").await;
                self.engine.record(
                    self.now,
                    self.window,
                    "grid_charge_on",
                    Some(target),
                    None,
                    None,
                    false,
                    "Could not switch grid charging on — the inverter did not accept the setting",
                );
                return;
            }
        }
        let slot = g.slot(self.dry);
        slot.active = true;
        slot.adopted = false;
        slot.since = Some(self.now);
        slot.target_soc = Some(target);
        slot.reason = Some(want.purpose.clone());
        slot.started_soc = Some(need.soc);
        slot.end = Some(need.end);
        if slot.starts_night != Some(self.night) {
            slot.starts = 0;
            slot.starts_night = Some(self.night);
        }
        slot.starts += 1;
        g.check_base = Some(self.now);
        g.samples.clear();
        g.verified = false;
        g.stop_alerted = false;
        g.grid_was_on = Some(true);
        if self.dry {
            g.sim_updated_at = Some(self.now);
        }
        let mut details = format!("battery {:.0}%, grid on, {}", need.soc, rate_text(need.rate_pct_per_hour, need.rate_measured));
        if config.in_peak(self.now.time()) {
            details.push_str(&format!(", in peak hours because the battery is at {:.0}%", need.soc));
        }
        if need.reachable_soc + 0.5 < target {
            details.push_str(&format!(", can reach about {:.0}% before the sun takes over", need.reachable_soc));
        }
        let reason = format!("{} — {details}", headline(target, &want.purpose));
        self.engine.record_by(want.model.as_deref(), self.now, self.window, "grid_charge_on", Some(target), None, None, !self.dry, &reason);
        self.engine.notify_action(&format!("switch grid charging on to {target:.0}% for {} — {details}", want.purpose)).await;
    }

    async fn stop(&self, g: &mut GridMemory, cause: StopCause, soc: Option<f64>) -> bool {
        if !self.dry && self.write(CHARGER_SOLAR).await != Write::Done {
            if !g.stop_alerted {
                g.stop_alerted = true;
                self.engine.notify_alert("Could not switch grid charging off — the inverter did not accept the setting, trying again").await;
            }
            return false;
        }
        g.stop_alerted = false;
        g.release_pending = false;
        g.source_changed();
        let slot = g.slot(self.dry);
        let target = slot.target_soc;
        slot.active = false;
        slot.adopted = false;
        slot.last_stop_at = Some(self.now);
        let why = cause.text(self.engine.config, target);
        let battery = soc.or(self.reading.soc).map_or(String::new(), |soc| format!("; battery {soc:.0}%"));
        self.engine.record(self.now, self.window, "grid_charge_off", target, None, None, !self.dry, &format!("Grid charging off — {why}{battery}"));
        if !cause.silent() {
            self.engine.notify_action(&format!("switch grid charging off — {why}")).await;
        }
        true
    }

    async fn hold(&self, g: &mut GridMemory, target: f64) -> Option<StopCause> {
        g.slot(self.dry).target_soc = Some(target);
        let grid_on = self.reading.grid_on();
        if grid_on == Some(true) && g.grid_was_on == Some(false) {
            g.check_base = Some(self.now);
            g.samples.clear();
            g.verified = false;
        }
        g.grid_was_on = grid_on;
        let amps = self.reading.battery_a?;
        if self.dry || self.engine.config.battery_source != BatterySource::Ble || grid_on != Some(true) {
            return None;
        }
        let base = *g.check_base.get_or_insert(self.now);
        if g.verified {
            return None;
        }
        if self.now >= base + GRID_CHECK_SETTLE {
            g.samples.push(amps);
        }
        if self.now < base + GRID_CHECK_AFTER || g.samples.len() < GRID_CHECK_MIN_SAMPLES {
            return None;
        }
        let average = g.samples.iter().sum::<f64>() / g.samples.len() as f64;
        if average > GRID_CHECK_MIN_AMPS {
            g.verified = true;
            if self.reading.pv_w.is_some_and(|pv| pv < NO_SUN_PV_W) {
                g.real.measured_charge_a = Some(average);
            }
            return None;
        }
        tracing::warn!("grid charging not seen on the battery monitor: average {average:.2} A over {} readings", g.samples.len());
        let slot = &mut g.real;
        slot.failed_on = Some(self.night);
        slot.failed_not_seen = true;
        self.alert_failure(slot, "Grid charging not seen on the battery monitor, stopped for tonight").await;
        Some(StopCause::NotSeen)
    }

    async fn publish(&self, g: &GridMemory, need: Option<&GridNeed>, paused_peak: bool) {
        let status = build_status(g.slot_ref(self.dry), &StatusInput {
            need,
            config: self.engine.config,
            now: self.now,
            night: self.night,
            dry: self.dry,
            priority: self.reading.charger_priority,
            grid_on: self.reading.grid_on(),
            paused_peak,
        });
        self.engine.state.set_status(|current| current.grid_charge = status).await;
    }
}

struct StatusInput<'a> {
    need: Option<&'a GridNeed>,
    config: &'a AutomationConfig,
    now: NaiveDateTime,
    night: NaiveDate,
    dry: bool,
    priority: Option<u32>,
    grid_on: Option<bool>,
    paused_peak: bool,
}

fn build_status(slot: &SavedGridCharge, input: &StatusInput<'_>) -> GridChargeStatus {
    let StatusInput { need, config, now, night, dry, priority, grid_on, paused_peak } = *input;
    let mut status = GridChargeStatus { charger_priority: priority, simulated: dry, ..GridChargeStatus::default() };
    if slot.active {
        let target = slot.target_soc.unwrap_or(MAX_RESERVE_SOC);
        let purpose = slot.reason.as_deref().unwrap_or("the night");
        let rate = need.map(|need| need.rate_pct_per_hour).filter(|rate| *rate > 0.0);
        status.target_soc = Some(target);
        status.since = slot.since;
        status.rate_pct_per_hour = rate;
        status.reason = Some(slot_headline(slot, target, purpose));
        if grid_on == Some(false) {
            status.state = GridChargeState::WaitingForGrid;
            status.until = slot.end;
            status.text = Some(format!("Waiting for the grid to come back — charging to {target:.0}%"));
        } else {
            status.state = GridChargeState::Charging;
            status.until = need.map(|need| need.done_at(now, target)).or(slot.end);
            let mut text = slot_headline(slot, target, purpose);
            if let Some(need) = need.filter(|need| need.rate_pct_per_hour > 0.0) {
                text.push_str(&format!(" · {}", rate_text(need.rate_pct_per_hour, need.rate_measured)));
            }
            if let Some(until) = status.until {
                text.push_str(&format!(" · until {}", clock_time(until)));
            }
            status.text = Some(text);
        }
    } else if slot.failed_on == Some(night) {
        if slot.failed_not_seen {
            status.state = GridChargeState::NotSeen;
            status.text = Some("Grid charging not seen on the battery monitor, stopped for tonight".into());
        } else {
            status.state = GridChargeState::Failed;
            status.text = Some("Grid charging failed (the inverter did not accept the setting)".into());
        }
        status.reason = slot.reason.clone();
    } else if paused_peak {
        status.state = GridChargeState::PausedPeak;
        status.target_soc = need.and_then(|need| need.target_soc);
        let until = config.peak_ends_at(now).map(|end| hour_label(end.hour())).unwrap_or_else(|| hour_label(config.peak_end_hour));
        status.text = Some(format!("Grid charging paused: peak hours until {until}"));
    } else if slot.user_off_on == Some(night) {
        status.text = Some("Grid charging was switched off by hand, so the app leaves it off for tonight".into());
    }
    status
}

pub(super) async fn grid_charge_step(
    engine: &Engine<'_>,
    memory: &mut EngineMemory,
    reading: &EngineReading,
    ctx: &Context,
    port: &dyn ChargerPort,
) -> Option<Duration> {
    if engine.state.timed.holds_charger() {
        return None;
    }
    let config = engine.config;
    let now = ctx.clock.now;
    let dry = config.dry_run;
    let window = ctx.clock.window();
    let night = ctx.clock.night();
    let planned = match window {
        Window::Night => memory.night.effective_mode,
        Window::Day => memory.day.effective_mode,
    };
    let mode = if dry {
        planned.or(reading.mode)
    } else if planned == Some(SBG_MODE) {
        planned
    } else {
        reading.mode
    };
    let g = &mut memory.grid;
    let step = Step { engine, port, reading, window, now, night, dry };
    g.ai_plan = g.ai_plan.take().filter(|plan| plan.live(now));
    let startup = std::mem::take(&mut g.startup_pending);
    if dry {
        g.roll_sim(night);
        g.advance_sim(now, reading.grid_on());
    } else if let Some(cap) = step.settle_real(g, startup).await {
        step.publish(g, None, false).await;
        return Some(cap);
    }

    let simulated;
    let view = if dry && g.sim_gain > 0.0 {
        simulated = EngineReading { soc: reading.soc.map(|soc| (soc + g.sim_gain).min(100.0)), ..reading.clone() };
        &simulated
    } else {
        reading
    };
    let need = grid_need(ctx, view, config, window, g.real.measured_charge_a);
    if let Some(need) = &need {
        g.sim_rate = need.rate_pct_per_hour;
    }
    let state = g.slot_ref(dry).clone();
    let ai = g.ai_plan.clone();
    let verdict = decide(&Facts {
        now,
        night,
        config,
        need: need.as_ref(),
        mode,
        grid_on: reading.grid_on(),
        real_soc: reading.soc.is_some(),
        state: &state,
        ai: ai.as_ref(),
    });
    let soc = need.as_ref().map(|need| need.soc);
    let mut paused_peak = verdict == Verdict::PausedPeak;
    let mut stop_failed = false;
    match verdict {
        Verdict::Idle | Verdict::PausedPeak => {}
        Verdict::Start(want) => {
            if let Some(need) = &need {
                step.start(g, &want, need).await;
            }
        }
        Verdict::Hold { target_soc } => {
            if let Some(cause) = step.hold(g, target_soc).await {
                stop_failed = !step.stop(g, cause, soc).await;
            }
        }
        Verdict::Stop(cause) => {
            let stopped = step.stop(g, cause, soc).await;
            paused_peak = stopped && cause == StopCause::Peak;
            stop_failed = !stopped;
        }
    }
    step.publish(g, need.as_ref(), paused_peak).await;

    let active = g.slot_ref(dry).active;
    if stop_failed {
        Some(FAST_TICK)
    } else if active {
        let measuring = !dry
            && config.battery_source == BatterySource::Ble
            && reading.battery_a.is_some()
            && reading.grid_on() == Some(true)
            && !g.verified;
        Some(if measuring { FAST_TICK } else { GRID_ACTIVE_TICK })
    } else if paused_peak {
        Some(until(now, config.peak_ends_at(now), normal_interval(config)))
    } else {
        None
    }
}

pub(super) async fn grid_charge_release(
    engine: &Engine<'_>,
    memory: &mut EngineMemory,
    reading: &EngineReading,
    now: NaiveDateTime,
    port: &dyn ChargerPort,
) -> Option<Duration> {
    if engine.state.timed.holds_charger() {
        return None;
    }
    let dry = engine.config.dry_run;
    let window = memory.window.unwrap_or(Window::Night);
    let g = &mut memory.grid;
    let step = Step { engine, port, reading, window, now, night: now.date(), dry };
    let mut cap = None;
    if g.slot_ref(dry).active && !step.stop(g, StopCause::Released, reading.soc).await {
        cap = Some(FAST_TICK);
    }
    if g.slot_ref(dry).active {
        step.publish(g, None, false).await;
    } else {
        let status = GridChargeStatus { charger_priority: reading.charger_priority, simulated: dry, ..GridChargeStatus::default() };
        engine.state.set_status(|current| current.grid_charge = status).await;
    }
    cap
}

/// `true` the first time a charge at its limit can't be switched off.
pub(super) async fn grid_charge_stop_offline(
    engine: &Engine<'_>,
    memory: &mut EngineMemory,
    reading: &EngineReading,
    now: NaiveDateTime,
    port: &dyn ChargerPort,
) -> bool {
    let dry = engine.config.dry_run;
    let cap = engine.config.grid_charge_max_soc;
    let window = memory.window.unwrap_or(Window::Night);
    let g = &mut memory.grid;
    let slot = g.slot_ref(dry);
    let target = slot.target_soc.unwrap_or(cap).min(cap);
    if !slot.active || reading.soc.is_none_or(|soc| soc < target) {
        return false;
    }
    let asked = std::mem::replace(&mut g.stop_alerted, true);
    let step = Step { engine, port, reading, window, now, night: now.date(), dry };
    !step.stop(g, StopCause::TargetReached, reading.soc).await && !asked
}

fn peak_window_text(config: &AutomationConfig) -> Option<String> {
    (config.avoid_grid_charge_peak && config.peak_start_hour != config.peak_end_hour)
        .then(|| format!("{:02}:00–{:02}:00", config.peak_start_hour, config.peak_end_hour))
}

fn brief_blocked_reason(need: &GridNeed, facts: &Facts<'_>, peak_until: Option<NaiveDateTime>) -> Option<String> {
    let Facts { now, night, config, state, .. } = *facts;
    if need.critical_soc.is_none() {
        return Some("no outage recorded".into());
    }
    if need.shortfall_pct <= 0.0 {
        return Some("the battery is already at or above the level a grid charge would aim at".into());
    }
    if !need.sun_cannot_fix() {
        return Some("the sun can still cover it".into());
    }
    match facts.mode {
        Some(SBG_MODE) => return Some("battery mode (SBG) is on".into()),
        Some(SOLAR_MODE) => {}
        _ => return Some("the house is not on Solar output mode".into()),
    }
    match facts.grid_on {
        Some(true) => {}
        Some(false) => return Some("the grid is off".into()),
        None => return Some("the grid status is unknown".into()),
    }
    if state.failed_on == Some(night) {
        return Some("already tried tonight and the battery did not charge".into());
    }
    if state.user_off_on == Some(night) {
        return Some("grid charging was switched off by hand tonight".into());
    }
    if state.starts_on(night) >= GRID_MAX_STARTS_PER_NIGHT {
        return Some(format!("it already started {GRID_MAX_STARTS_PER_NIGHT} times tonight"));
    }
    if peak_blocked(config, now, Some(need.soc)) {
        let until = peak_until.map_or_else(String::new, |end| format!(" until {}", hour_label(end.hour())));
        return Some(format!("peak hours {}{until}", peak_label(config)));
    }
    None
}

pub(super) fn grid_night_brief(
    ctx: &Context,
    reading: &EngineReading,
    config: &AutomationConfig,
    g: &GridMemory,
    planned_mode: Option<u32>,
) -> Option<agent::GridChargeBrief> {
    if !config.grid_charge_enabled {
        return None;
    }
    let dry = config.dry_run;
    let window = ctx.clock.window();
    let night = ctx.clock.night();
    let now = ctx.clock.now;
    let simulated;
    let view = if dry && g.sim_gain > 0.0 {
        simulated = EngineReading { soc: reading.soc.map(|soc| (soc + g.sim_gain).min(100.0)), ..reading.clone() };
        &simulated
    } else {
        reading
    };
    let need = grid_need(ctx, view, config, window, g.real.measured_charge_a)?;
    let state = g.slot_ref(dry);
    let mode = if dry {
        planned_mode.or(reading.mode)
    } else if planned_mode == Some(SBG_MODE) {
        planned_mode
    } else {
        reading.mode
    };
    let grid_on = reading.grid_on();
    let peak_until = config.peak_ends_at(now);
    let facts = Facts { now, night, config, need: Some(&need), mode, grid_on, real_soc: true, state, ai: None };
    let blocked_reason = brief_blocked_reason(&need, &facts, peak_until);
    Some(agent::GridChargeBrief {
        enabled: true,
        allowed: blocked_reason.is_none(),
        blocked_reason,
        charging_now: state.active,
        grid_on,
        required_soc: need.target_soc.unwrap_or(0.0),
        outage_reserve_soc: need.critical_soc,
        refill_reserve_soc: need.refill_reserve_soc,
        shortfall_pct: round1(need.shortfall_pct),
        rate_pct_per_hour: round1(need.rate_pct_per_hour),
        rate_measured: need.rate_measured,
        hours_left: round1(need.hours_left),
        reachable_soc: need.reachable_soc.round(),
        max_target_soc: need.cap_soc,
        sun_can_fix: (window == Window::Day).then(|| !need.sun_cannot_fix()),
        peak_window: peak_window_text(config),
        in_peak_now: config.in_peak(now.time()),
        peak_ends_at: peak_until.map(|end| hour_label(end.hour())),
        failed_tonight: state.failed_on == Some(night),
    })
}

pub(super) fn grid_charge_problems(
    answer: Option<&agent::GridChargeAnswer>,
    brief: &agent::GridChargeBrief,
    soc: f64,
    on_battery: bool,
    reserve_soc: f64,
    retry: bool,
) -> Vec<String> {
    let Some(answer) = answer else {
        return if retry { off_problems(brief, soc) } else { vec!["Answer grid_charge: {\"on\": true or false, \"target_soc\": the target or 0}.".into()] };
    };
    if !answer.on {
        return off_problems(brief, soc);
    }
    let mut problems = Vec::new();
    let cannot = if brief.outage_reserve_soc.is_none() {
        Some("no outage is recorded, so there is no critical reserve".to_string())
    } else if brief.shortfall_pct <= 0.0 {
        Some(format!("the battery ({soc:.0}%) is already at or above the {:.0}% a grid charge would aim at", brief.required_soc))
    } else if brief.sun_can_fix == Some(true) {
        Some("the sun left today can lift the battery to the reserve by sunset".to_string())
    } else if brief.failed_tonight {
        Some("grid charging already failed tonight".to_string())
    } else {
        None
    };
    if let Some(cause) = cannot {
        problems.push(format!("Grid charging can't be on: {cause}. The sun or the battery can still cover it, so answer grid_charge on false with target_soc 0."));
        return problems;
    }
    let highest = brief.max_target_soc.min(MAX_RESERVE_SOC);
    if !answer.target_soc.is_finite() || answer.target_soc > highest + 0.5 || answer.target_soc < brief.required_soc - 0.5 {
        problems.push(format!(
            "The grid_charge target_soc {:.0}% must be between {:.0}% (the reserve to reach) and {highest:.0}% (the cap).",
            answer.target_soc, brief.required_soc
        ));
    }
    if on_battery && soc > reserve_soc {
        problems.push(format!(
            "Grid charging only happens in \"solar\" mode, so grid_charge on true can't go with \"sbg\" while the battery ({soc:.0}%) is above your {reserve_soc:.0}% reserve: choose \"solar\"."
        ));
    }
    problems
}

fn off_problems(brief: &agent::GridChargeBrief, soc: f64) -> Vec<String> {
    let outage = brief.outage_reserve_soc;
    let wanted = brief.allowed && brief.shortfall_pct >= GRID_START_SHORTFALL_PTS;
    match outage {
        Some(outage) if wanted => vec![format!(
            "The battery is at {soc:.0}%, {:.0} points under the {:.0}% reserve (the longest recent outage needs {outage:.0}%, capped at {:.0}%), the sun can't fix it, the grid is on and charging is allowed now (about {:.0}%/h, {:.1} h left): answer grid_charge on true with target_soc {:.0}.",
            brief.shortfall_pct, brief.required_soc, brief.max_target_soc, brief.rate_pct_per_hour, brief.hours_left, brief.required_soc
        )],
        _ => Vec::new(),
    }
}

pub(super) fn store_ai_grid_plan(g: &mut GridMemory, plan: &ClampedPlan, now: NaiveDateTime) {
    g.ai_plan = plan.grid_charge.as_ref().map(|answer| AiGridPlan {
        on: answer.on,
        target_soc: answer.target_soc,
        valid_until: now + chrono::Duration::minutes(i64::from(plan.recheck_minutes)),
        reason: plan.reason.clone(),
        model: plan.model.clone(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::history::{HourLoad, NightProfile, Outage};
    use crate::inverter::types::{GridBasis, GridStatus};

    fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 9, day).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    fn night() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 9, 26).unwrap()
    }

    fn clock(now: NaiveDateTime, buffer_hours: i64) -> Clock {
        let date = now.date();
        Clock {
            now,
            sunrise_today: date.and_hms_opt(6, 0, 0).unwrap(),
            sunset_today: date.and_hms_opt(18, 0, 0).unwrap(),
            sunrise_tomorrow: date.succ_opt().unwrap().and_hms_opt(6, 0, 0).unwrap(),
            night_start_hour: 21,
            morning_buffer: chrono::Duration::hours(buffer_hours),
        }
    }

    fn context(now: NaiveDateTime, buffer_hours: i64, sleeping_w: f64) -> Context {
        let mut context = Context::build(clock(now, buffer_hours), 31.5, Vec::new(), None, &AutomationConfig::default());
        context.profile = NightProfile {
            nights_with_data: 3,
            hourly: (0..24).map(|hour| HourLoad { hour, load_w: sleeping_w, nights: 3 }).collect(),
        };
        context.long_outages = vec![Outage { start: at(25, 1, 0), minutes: 300.0, ongoing: false }];
        context
    }

    fn battery(soc: f64) -> EngineReading {
        EngineReading {
            soc: Some(soc),
            discharge_a: 0.0,
            charge_a: None,
            battery_a: Some(0.0),
            usable_capacity_ah: 50.0,
            rated_capacity_ah: 100.0,
            pv_w: Some(0.0),
            load_w: Some(300.0),
            batt_v: Some(25.6),
            grid: GridStatus { on: Some(true), basis: GridBasis::AcInput, voltage: Some(230.0), power_w: None },
            mode: Some(SOLAR_MODE),
            smart_load: Some(false),
            max_charge_a: Some(45.0),
            charger_priority: Some(0),
            utility_charge_a: Some(20.0),
            source: "bms",
            nominal_v: 25.6,
            estimates_draw: false,
        }
    }

    fn need_capped(soc: f64, critical: f64, cap: f64) -> GridNeed {
        let target = critical.ceil().min(cap);
        GridNeed {
            window: Window::Night,
            soc,
            critical_soc: Some(critical),
            refill_reserve_soc: 30.0,
            cap_soc: cap,
            target_soc: Some(target),
            shortfall_pct: (target - soc).max(0.0),
            rate_pct_per_hour: 16.0,
            rate_measured: false,
            end: at(27, 6, 0),
            hours_left: 8.0,
            reachable_soc: 100.0,
            sunset_soc: None,
            spare_sun_w: None,
        }
    }

    fn need(soc: f64, critical: f64) -> GridNeed {
        need_capped(soc, critical, 50.0)
    }

    fn by_day(need: GridNeed, sunset_soc: Option<f64>, spare_sun_w: Option<f64>) -> GridNeed {
        GridNeed { window: Window::Day, sunset_soc, spare_sun_w, ..need }
    }

    struct Setup {
        config: AutomationConfig,
        state: SavedGridCharge,
        ai: Option<AiGridPlan>,
        grid_on: Option<bool>,
        mode: Option<u32>,
        now: NaiveDateTime,
    }

    impl Setup {
        fn night(now: NaiveDateTime) -> Self {
            Self {
                config: AutomationConfig::default(),
                state: SavedGridCharge::default(),
                ai: None,
                grid_on: Some(true),
                mode: Some(SOLAR_MODE),
                now,
            }
        }

        fn active(mut self) -> Self {
            self.state = SavedGridCharge {
                active: true,
                since: Some(at(26, 22, 0)),
                target_soc: Some(50.0),
                end: Some(at(27, 6, 0)),
                ..SavedGridCharge::default()
            };
            self
        }

        fn adopted(mut self) -> Self {
            self.state = SavedGridCharge {
                active: true,
                adopted: true,
                since: Some(at(26, 22, 0)),
                target_soc: Some(50.0),
                end: Some(at(27, 10, 0)),
                ..SavedGridCharge::default()
            };
            self
        }

        fn verdict(&self, need: Option<&GridNeed>) -> Verdict {
            decide(&Facts {
                now: self.now,
                night: night(),
                config: &self.config,
                need,
                mode: self.mode,
                grid_on: self.grid_on,
                real_soc: true,
                state: &self.state,
                ai: self.ai.as_ref(),
            })
        }
    }

    fn plan(on: bool, target: f64) -> AiGridPlan {
        AiGridPlan { on, target_soc: target, valid_until: at(27, 6, 0), reason: "an outage is likely tonight.".into(), model: Some("test-model".into()) }
    }

    #[test]
    fn the_critical_reserve_is_the_outage_reserve_scaled_to_the_hours_left_and_the_target_is_capped() {
        let reading = battery(38.0);
        let config = AutomationConfig::default();
        let evening = grid_need(&context(at(26, 22, 0), 0, 120.0), &reading, &config, Window::Night, None).unwrap();
        assert_eq!(evening.hours_left, 8.0);
        assert_eq!(evening.critical_soc, Some(55.0));
        assert_eq!(evening.cap_soc, 50.0);
        assert_eq!(evening.target_soc, Some(50.0), "the reserve is above the cap: charge to the cap");
        assert_eq!(evening.shortfall_pct, 12.0);
        assert!(evening.allowed());
        let want = code_rule(&evening, at(26, 22, 0)).unwrap();
        assert_eq!(want.target_soc, 50.0);
        assert_eq!(want.purpose, "tonight's outage reserve (limited to 50%)");

        let near_morning = grid_need(&context(at(27, 4, 0), 0, 120.0), &reading, &config, Window::Night, None).unwrap();
        assert!(near_morning.critical_soc.unwrap() < 38.0, "{:?}", near_morning.critical_soc);
        assert!(!near_morning.allowed());
        assert!(code_rule(&near_morning, at(27, 4, 0)).is_none());
    }

    #[test]
    fn a_reserve_under_the_cap_is_the_target_and_the_setting_moves_the_cap() {
        let reading = battery(30.0);
        let quiet = context(at(26, 22, 0), 0, 40.0);
        let small = grid_need(&quiet, &reading, &AutomationConfig::default(), Window::Night, None).unwrap();
        let critical = small.critical_soc.unwrap();
        assert!(critical < 50.0, "{critical}");
        assert_eq!(small.target_soc, Some(critical.ceil()));
        assert_eq!(code_rule(&small, at(26, 22, 0)).unwrap().purpose, "tonight's outage reserve");

        let heavy = context(at(26, 22, 0), 0, 120.0);
        for (cap, target) in [(40.0, 40.0), (60.0, 55.0), (95.0, 55.0)] {
            let config = AutomationConfig { grid_charge_max_soc: cap, ..AutomationConfig::default() };
            assert_eq!(grid_need(&heavy, &reading, &config, Window::Night, None).unwrap().target_soc, Some(target), "cap {cap}");
        }
    }

    #[test]
    fn the_target_never_goes_above_95() {
        let config = AutomationConfig { grid_charge_max_soc: 100.0, ..AutomationConfig::default() };
        let need = grid_need(&context(at(26, 22, 0), 0, 3000.0), &battery(40.0), &config, Window::Night, None).unwrap();
        assert_eq!(need.critical_soc, Some(MAX_RESERVE_SOC));
        assert_eq!(need.target_soc, Some(MAX_RESERVE_SOC));
    }

    #[test]
    fn with_no_recorded_outage_there_is_no_critical_reserve_and_nothing_to_charge() {
        let mut quiet = context(at(26, 22, 0), 0, 120.0);
        quiet.long_outages.clear();
        let need = grid_need(&quiet, &battery(25.0), &AutomationConfig::default(), Window::Night, None).unwrap();
        assert_eq!(need.critical_soc, None);
        assert_eq!(need.target_soc, None);
        assert_eq!(need.shortfall_pct, 0.0);
        assert!(!need.allowed());
        assert!(code_rule(&need, at(26, 22, 0)).is_none());
        assert_eq!(Setup::night(at(26, 22, 0)).verdict(Some(&need)), Verdict::Idle);
    }

    #[test]
    fn a_refill_minimum_above_the_battery_never_triggers_grid_charging() {
        let mut wants_more = need(40.0, 35.0);
        wants_more.refill_reserve_soc = 65.0;
        assert!(!wants_more.below_critical());
        assert!(!wants_more.allowed());
        assert!(code_rule(&wants_more, at(26, 22, 0)).is_none());
        assert_eq!(Setup::night(at(26, 22, 0)).verdict(Some(&wants_more)), Verdict::Idle);
        let mut ai = Setup::night(at(26, 22, 0));
        ai.ai = Some(plan(true, 65.0));
        assert_eq!(ai.verdict(Some(&wants_more)), Verdict::Idle, "not even an AI on");
    }

    #[test]
    fn a_grid_return_with_under_two_hours_left_does_not_charge_a_battery_that_covers_them() {
        let reading = battery(38.0);
        let config = AutomationConfig::default();
        let at_night = grid_need(&context(at(27, 0, 10), 2, 120.0), &reading, &config, Window::Night, None).unwrap();
        assert!(at_night.hours_left > 7.0);
        let late = grid_need(&context(at(27, 6, 10), 2, 120.0), &reading, &config, Window::Night, None).unwrap();
        assert!((late.hours_left - 1.83).abs() < 0.05, "{}", late.hours_left);
        assert!(late.critical_soc.unwrap() < 38.0, "{:?}", late.critical_soc);
        assert!(code_rule(&late, at(27, 6, 10)).is_none());
        assert!(code_rule(&at_night, at(27, 0, 10)).is_some());
    }

    #[test]
    fn the_charge_rate_is_measured_then_eighty_percent_of_the_setting_then_of_twenty_amps() {
        let config = AutomationConfig::default();
        let context = context(at(26, 22, 0), 0, 120.0);
        let measured = grid_need(&context, &battery(38.0), &config, Window::Night, Some(15.5)).unwrap();
        assert!(measured.rate_measured);
        assert!((measured.rate_pct_per_hour - 15.5).abs() < 1e-9);
        let planned = grid_need(&context, &battery(38.0), &config, Window::Night, None).unwrap();
        assert!(!planned.rate_measured);
        assert!((planned.rate_pct_per_hour - 16.0).abs() < 1e-9);
        let from_setting = EngineReading { utility_charge_a: Some(10.0), ..battery(38.0) };
        assert!((grid_need(&context, &from_setting, &config, Window::Night, None).unwrap().rate_pct_per_hour - 8.0).abs() < 1e-9);
        let unknown = EngineReading { utility_charge_a: None, ..battery(38.0) };
        let expected = GRID_RATE_FRACTION * GRID_DEFAULT_UTILITY_A;
        assert!((grid_need(&context, &unknown, &config, Window::Night, None).unwrap().rate_pct_per_hour - expected).abs() < 1e-9);
        assert!(grid_need(&context, &EngineReading { soc: None, ..battery(38.0) }, &config, Window::Night, None).is_none());
        assert!(grid_need(&context, &EngineReading { rated_capacity_ah: 0.0, ..battery(38.0) }, &config, Window::Night, None).is_none());
    }

    fn day_context(watts: Option<f64>) -> Context {
        let now = at(26, 14, 30);
        let mut context = context(now, 0, 120.0);
        if let Some(watts) = watts {
            let midnight = now.date().and_hms_opt(0, 0, 0).unwrap();
            context.today_pv = (0..96)
                .map(|step| solar::PvPoint { at: midnight + chrono::Duration::minutes(step * 15), watts })
                .collect();
        }
        context
    }

    #[test]
    fn by_day_the_sun_must_be_unable_to_lift_the_battery_to_the_reserve_by_sunset() {
        let config = AutomationConfig { pv_array_watts: 3000.0, ..AutomationConfig::default() };
        let reading = battery(30.0);
        let dark = grid_need(&day_context(Some(250.0)), &reading, &config, Window::Day, None).unwrap();
        assert_eq!(dark.sunset_soc, Some(30.0));
        assert!(dark.sun_cannot_fix() && dark.allowed());
        let want = code_rule(&dark, at(26, 14, 30)).unwrap();
        assert!(want.purpose.contains("sun left today can't lift the battery"), "{}", want.purpose);

        let sunny = grid_need(&day_context(Some(3000.0)), &reading, &config, Window::Day, None).unwrap();
        assert!(sunny.sunset_soc.unwrap() >= sunny.target_soc.unwrap());
        assert!(!sunny.allowed());
        assert!(code_rule(&sunny, at(26, 14, 30)).is_none());

        let unknown = grid_need(&day_context(None), &reading, &config, Window::Day, None).unwrap();
        assert_eq!(unknown.sunset_soc, None);
        assert!(!unknown.allowed(), "no curve: not allowed by day");

        let as_night = grid_need(&day_context(Some(3000.0)), &reading, &config, Window::Night, None).unwrap();
        assert_eq!(as_night.sunset_soc, None);
        assert!(as_night.allowed(), "at night the sun cannot help");
    }

    #[test]
    fn spare_sun_by_day_means_the_sun_can_take_over() {
        let dark = by_day(need(30.0, 47.0), Some(30.0), Some(SPARE_SUN_W - 1.0));
        assert!(dark.allowed());
        let spare = by_day(need(30.0, 47.0), Some(30.0), Some(SPARE_SUN_W));
        assert!(!spare.allowed());
        assert!(by_day(need(30.0, 47.0), Some(30.0), None).allowed(), "no pv or load reading: the projection alone decides");
    }

    #[test]
    fn by_day_with_no_sleeping_profile_the_outage_term_is_skipped() {
        let config = AutomationConfig { pv_array_watts: 3000.0, ..AutomationConfig::default() };
        let mut context = day_context(Some(250.0));
        context.profile = NightProfile::default();
        let need = grid_need(&context, &battery(30.0), &config, Window::Day, None).unwrap();
        assert_eq!(need.critical_soc, None);
        assert!(!need.allowed());
        context.clock.now = at(26, 22, 0);
        let evening = grid_need(&context, &battery(30.0), &config, Window::Night, None).unwrap();
        assert!(evening.critical_soc.is_some(), "at night the current load stands in");
    }

    #[test]
    fn a_new_charge_starts_only_when_every_condition_holds() {
        let need = need(38.0, 47.0);
        let ready = Setup::night(at(26, 22, 0));
        let Verdict::Start(want) = ready.verdict(Some(&need)) else { panic!("should start") };
        assert_eq!(want.target_soc, 47.0);

        assert_eq!(Setup { grid_on: Some(false), ..Setup::night(at(26, 22, 0)) }.verdict(Some(&need)), Verdict::Idle);
        assert_eq!(Setup { grid_on: None, ..Setup::night(at(26, 22, 0)) }.verdict(Some(&need)), Verdict::Idle);
        assert_eq!(Setup { mode: Some(SBG_MODE), ..Setup::night(at(26, 22, 0)) }.verdict(Some(&need)), Verdict::Idle);
        assert_eq!(Setup { mode: None, ..Setup::night(at(26, 22, 0)) }.verdict(Some(&need)), Verdict::Idle);
        assert_eq!(ready.verdict(None), Verdict::Idle);
        assert_eq!(ready.verdict(Some(&self::need(46.0, 47.0))), Verdict::Idle, "1 point short is under the start threshold");
        assert_eq!(ready.verdict(Some(&self::need(47.0, 47.0))), Verdict::Idle, "at the reserve it is no longer critical");

        let mut failed = Setup::night(at(26, 22, 0));
        failed.state.failed_on = Some(night());
        assert_eq!(failed.verdict(Some(&need)), Verdict::Idle);
        failed.state.failed_on = NaiveDate::from_ymd_opt(2026, 9, 25);
        assert!(matches!(failed.verdict(Some(&need)), Verdict::Start(_)), "last night's failure does not carry over");

        let mut by_hand = Setup::night(at(26, 22, 0));
        by_hand.state.user_off_on = Some(night());
        assert_eq!(by_hand.verdict(Some(&need)), Verdict::Idle);

        let mut capped = Setup::night(at(26, 22, 0));
        capped.state.starts = GRID_MAX_STARTS_PER_NIGHT;
        capped.state.starts_night = Some(night());
        assert_eq!(capped.verdict(Some(&need)), Verdict::Idle);
        capped.state.starts_night = NaiveDate::from_ymd_opt(2026, 9, 25);
        assert!(matches!(capped.verdict(Some(&need)), Verdict::Start(_)), "the count belongs to its night");

        let mut recent = Setup::night(at(26, 22, 0));
        recent.state.last_stop_at = Some(at(26, 21, 50));
        assert_eq!(recent.verdict(Some(&need)), Verdict::Idle);
        recent.state.last_stop_at = Some(at(26, 21, 44));
        assert!(matches!(recent.verdict(Some(&need)), Verdict::Start(_)));
    }

    #[test]
    fn a_dark_day_starts_a_charge_and_a_spare_sun_or_a_sunny_projection_does_not() {
        let setup = Setup::night(at(26, 12, 0));
        let dark = by_day(need(26.0, 47.0), Some(30.0), Some(-100.0));
        assert!(matches!(setup.verdict(Some(&dark)), Verdict::Start(_)));
        assert_eq!(setup.verdict(Some(&by_day(need(26.0, 47.0), Some(80.0), Some(-100.0)))), Verdict::Idle);
        assert_eq!(setup.verdict(Some(&by_day(need(26.0, 47.0), Some(30.0), Some(600.0)))), Verdict::Idle);
        assert_eq!(setup.verdict(Some(&by_day(need(26.0, 47.0), None, Some(-100.0)))), Verdict::Idle);
    }

    #[test]
    fn an_active_charge_stops_for_each_stop_condition_and_otherwise_holds() {
        let need = need(40.0, 55.0);
        let holding = Setup::night(at(26, 23, 0)).active();
        assert_eq!(holding.verdict(Some(&need)), Verdict::Hold { target_soc: 50.0 });

        assert_eq!(holding.verdict(Some(&self::need(50.0, 55.0))), Verdict::Stop(StopCause::TargetReached));
        assert_eq!(holding.verdict(Some(&self::need(60.0, 55.0))), Verdict::Stop(StopCause::TargetReached));
        assert_eq!(Setup { mode: Some(SBG_MODE), ..Setup::night(at(26, 23, 0)).active() }.verdict(Some(&need)), Verdict::Stop(StopCause::ModeChanged));
        assert_eq!(Setup::night(at(27, 6, 0)).active().verdict(Some(&need)), Verdict::Stop(StopCause::PlanEnded));

        let mut failed = Setup::night(at(26, 23, 0)).active();
        failed.state.failed_on = Some(night());
        assert_eq!(failed.verdict(Some(&need)), Verdict::Stop(StopCause::FailedTonight));

        let no_reserve = GridNeed { critical_soc: None, target_soc: None, shortfall_pct: 0.0, ..need.clone() };
        assert_eq!(holding.verdict(Some(&no_reserve)), Verdict::Stop(StopCause::NoReserve));
    }

    #[test]
    fn by_day_an_active_charge_stops_when_the_sun_can_take_over() {
        let day = Setup::night(at(26, 14, 0)).active();
        let base = need(40.0, 55.0);
        assert_eq!(day.verdict(Some(&by_day(base.clone(), Some(30.0), Some(0.0)))), Verdict::Hold { target_soc: 50.0 });
        assert_eq!(day.verdict(Some(&by_day(base.clone(), Some(50.0), Some(0.0)))), Verdict::Stop(StopCause::SunCanFix));
        assert_eq!(day.verdict(Some(&by_day(base.clone(), Some(30.0), Some(SPARE_SUN_W)))), Verdict::Stop(StopCause::SunCanFix));
        assert_eq!(day.verdict(Some(&by_day(base.clone(), None, Some(0.0)))), Verdict::Stop(StopCause::SunCanFix), "the projection went away");
        assert_eq!(Setup::night(at(26, 23, 0)).active().verdict(Some(&GridNeed { spare_sun_w: Some(900.0), ..base })), Verdict::Hold { target_soc: 50.0 });
    }

    #[test]
    fn an_active_charge_follows_the_requirement_as_the_night_goes() {
        let holding = Setup::night(at(27, 3, 0)).active();
        assert_eq!(holding.verdict(Some(&need(40.0, 44.2))), Verdict::Hold { target_soc: 45.0 });
        assert_eq!(holding.verdict(Some(&need(40.0, 40.0))), Verdict::Stop(StopCause::TargetReached));
        assert_eq!(holding.verdict(None), Verdict::Hold { target_soc: 50.0 }, "no SOC reading: keep going to the saved target");
    }

    #[test]
    fn with_the_grid_off_an_active_charge_waits_and_stops_after_the_plan_end() {
        let need = need(40.0, 55.0);
        let mut waiting = Setup::night(at(27, 2, 0)).active();
        waiting.grid_on = Some(false);
        assert_eq!(waiting.verdict(Some(&need)), Verdict::Hold { target_soc: 50.0 });
        waiting.now = at(27, 6, 1);
        assert_eq!(waiting.verdict(Some(&need)), Verdict::Stop(StopCause::PlanEnded));
    }

    #[test]
    fn the_peak_window_blocks_a_start_and_stops_a_charge_unless_the_battery_is_nearly_empty() {
        let high = need(38.0, 55.0);
        let paused = Setup::night(at(26, 19, 0));
        assert_eq!(paused.verdict(Some(&high)), Verdict::PausedPeak);
        assert_eq!(Setup::night(at(26, 22, 0)).verdict(Some(&high)), Verdict::Start(code_rule(&high, at(26, 22, 0)).unwrap()));
        assert_eq!(Setup::night(at(26, 17, 59)).verdict(Some(&high)), Verdict::Start(code_rule(&high, at(26, 17, 59)).unwrap()));

        let low = need(25.0, 55.0);
        assert!(matches!(paused.verdict(Some(&low)), Verdict::Start(_)), "min 20 + 5: at 25% it charges even in the peak");
        assert_eq!(paused.verdict(Some(&need(25.1, 55.0))), Verdict::PausedPeak);

        let holding = Setup::night(at(26, 19, 0)).active();
        assert_eq!(holding.verdict(Some(&high)), Verdict::Stop(StopCause::Peak));
        assert_eq!(holding.verdict(Some(&low)), Verdict::Hold { target_soc: 50.0 });

        let mut off = Setup::night(at(26, 19, 0));
        off.config.avoid_grid_charge_peak = false;
        assert!(matches!(off.verdict(Some(&high)), Verdict::Start(_)));
    }

    #[test]
    fn the_peak_text_names_the_window() {
        let config = AutomationConfig::default();
        assert_eq!(peak_label(&config), "6–10 PM");
        assert_eq!(peak_label(&AutomationConfig { peak_start_hour: 22, peak_end_hour: 2, ..config.clone() }), "10 PM–2 AM");
        assert_eq!(peak_label(&AutomationConfig { peak_start_hour: 9, peak_end_hour: 11, ..config }), "9–11 AM");
    }

    #[test]
    fn an_ai_plan_chooses_on_and_target_but_only_inside_the_allowed_set() {
        let near = need_capped(54.0, 55.0, 70.0);
        assert_eq!(code_rule(&near, at(26, 22, 0)), None, "1 point short is under the code's threshold");
        let mut setup = Setup::night(at(26, 22, 0));
        setup.ai = Some(plan(true, 58.0));
        let Verdict::Start(want) = setup.verdict(Some(&near)) else { panic!("the AI's on starts it") };
        assert_eq!(want.target_soc, 58.0);
        assert_eq!(want.model.as_deref(), Some("test-model"));
        assert_eq!(want.purpose, "the AI's plan (an outage is likely tonight)");

        for (asked, used) in [(40.0, 55.0), (99.0, 60.0), (f64::NAN, 55.0), (56.2, 57.0)] {
            setup.ai = Some(plan(true, asked));
            let Verdict::Start(want) = setup.verdict(Some(&near)) else { panic!("should start") };
            assert_eq!(want.target_soc, used, "asked for {asked}");
        }

        let capped = need(49.0, 55.0);
        setup.ai = Some(plan(true, 58.0));
        let Verdict::Start(want) = setup.verdict(Some(&capped)) else { panic!("should start") };
        assert_eq!(want.target_soc, 50.0, "never above the cap");
    }

    #[test]
    fn an_ai_on_is_ignored_when_the_conditions_fail_and_an_ai_off_beats_the_code_rule() {
        let mut setup = Setup::night(at(26, 22, 0));
        setup.ai = Some(plan(true, 60.0));
        assert_eq!(setup.verdict(Some(&need(50.0, 55.0))), Verdict::Idle, "nothing missing up to the cap");
        assert_eq!(setup.verdict(Some(&need(70.0, 55.0))), Verdict::Idle);
        assert_eq!(setup.verdict(Some(&need(30.0, 25.0))), Verdict::Idle, "not below the critical reserve");
        let none = GridNeed { critical_soc: None, target_soc: None, shortfall_pct: 0.0, ..need(30.0, 55.0) };
        assert_eq!(setup.verdict(Some(&none)), Verdict::Idle);
        let mut sunny = Setup::night(at(26, 12, 0));
        sunny.ai = Some(plan(true, 50.0));
        assert_eq!(sunny.verdict(Some(&by_day(need(30.0, 47.0), Some(80.0), None))), Verdict::Idle, "the sun can fix it");

        let deficit = need(38.0, 55.0);
        assert!(code_rule(&deficit, at(26, 22, 0)).is_some());
        setup.ai = Some(plan(false, 55.0));
        assert_eq!(setup.verdict(Some(&deficit)), Verdict::Idle);
        setup.ai = None;
        assert!(matches!(setup.verdict(Some(&deficit)), Verdict::Start(_)), "with no plan the code rule decides");
    }

    #[test]
    fn an_active_charge_follows_the_ai_plan_inside_the_code_limits() {
        let deficit = need_capped(40.0, 55.0, 70.0);
        let mut setup = Setup::night(at(26, 23, 0)).active();
        setup.ai = Some(plan(true, 58.0));
        assert_eq!(setup.verdict(Some(&deficit)), Verdict::Hold { target_soc: 58.0 });
        assert_eq!(setup.verdict(Some(&need_capped(55.5, 55.0, 70.0))), Verdict::Stop(StopCause::TargetReached), "no shortfall: the AI on is ignored");
        setup.ai = Some(plan(false, 58.0));
        assert_eq!(setup.verdict(Some(&deficit)), Verdict::Stop(StopCause::AiOff));
    }

    #[test]
    fn an_adopted_charge_ignores_the_reserve_the_sun_and_the_peak_but_not_the_target_mode_or_end() {
        let adopted = Setup::night(at(26, 19, 0)).adopted();
        let none = GridNeed { critical_soc: None, target_soc: None, shortfall_pct: 0.0, ..need(30.0, 55.0) };
        assert_eq!(adopted.verdict(Some(&none)), Verdict::Hold { target_soc: 50.0 }, "no reserve needed, in the peak");
        assert_eq!(adopted.verdict(Some(&by_day(need(30.0, 55.0), Some(95.0), Some(900.0)))), Verdict::Hold { target_soc: 50.0 });
        assert_eq!(adopted.verdict(None), Verdict::Hold { target_soc: 50.0 });
        assert_eq!(adopted.verdict(Some(&need(50.0, 55.0))), Verdict::Stop(StopCause::TargetReached));
        assert_eq!(Setup { mode: Some(SBG_MODE), ..Setup::night(at(26, 19, 0)).adopted() }.verdict(None), Verdict::Stop(StopCause::ModeChanged));
        assert_eq!(Setup::night(at(27, 10, 0)).adopted().verdict(None), Verdict::Stop(StopCause::PlanEnded));
        let mut raised = Setup::night(at(26, 19, 0)).adopted();
        raised.config.grid_charge_max_soc = 60.0;
        assert_eq!(raised.verdict(Some(&need(52.0, 55.0))), Verdict::Hold { target_soc: 60.0 }, "the cap is read live");
    }

    fn status_input<'a>(need: Option<&'a GridNeed>, config: &'a AutomationConfig, grid_on: Option<bool>, paused_peak: bool) -> StatusInput<'a> {
        StatusInput { need, config, now: at(26, 22, 0), night: night(), dry: false, priority: Some(1), grid_on, paused_peak }
    }

    #[test]
    fn the_status_text_says_what_is_happening() {
        let config = AutomationConfig::default();
        let now = at(26, 22, 0);
        let need = need(38.0, 47.0);
        let active = SavedGridCharge {
            active: true,
            since: Some(now),
            target_soc: Some(47.0),
            reason: Some("tonight's outage reserve".into()),
            end: Some(at(27, 6, 0)),
            ..SavedGridCharge::default()
        };
        let input = |need, grid_on, paused_peak| status_input(need, &config, grid_on, paused_peak);
        let charging = build_status(&active, &input(Some(&need), Some(true), false));
        assert_eq!(charging.state, GridChargeState::Charging);
        assert_eq!(charging.text.as_deref(), Some("Charging from the grid to 47% for tonight's outage reserve · about 16%/h · until 10:33 PM"));
        assert_eq!(charging.until, Some(at(26, 22, 33) + chrono::Duration::seconds(45)));
        assert_eq!((charging.target_soc, charging.rate_pct_per_hour, charging.charger_priority, charging.simulated), (Some(47.0), Some(16.0), Some(1), false));

        let slow = GridNeed { rate_pct_per_hour: 0.5, ..need.clone() };
        let capped = build_status(&active, &input(Some(&slow), Some(true), false));
        assert_eq!(capped.until, Some(at(27, 6, 0)), "the plan end when the target is out of reach");

        let waiting = build_status(&active, &input(Some(&need), Some(false), false));
        assert_eq!(waiting.state, GridChargeState::WaitingForGrid);
        assert_eq!(waiting.text.as_deref(), Some("Waiting for the grid to come back — charging to 47%"));

        let adopted = SavedGridCharge { adopted: true, reason: Some("charging you started".into()), target_soc: Some(50.0), ..active.clone() };
        let kept = build_status(&adopted, &input(Some(&need), Some(true), false));
        assert!(kept.text.unwrap().starts_with("Charging you started: kept going to 50% · about 16%/h · until"));

        let idle = SavedGridCharge::default();
        let paused = build_status(&idle, &input(Some(&need), Some(true), true));
        assert_eq!(paused.state, GridChargeState::PausedPeak);
        assert_eq!(paused.text.as_deref(), Some("Grid charging paused: peak hours until 10 PM"));

        let mut failed = SavedGridCharge { failed_on: Some(night()), failed_not_seen: true, ..SavedGridCharge::default() };
        let not_seen = build_status(&failed, &input(None, Some(true), false));
        assert_eq!(not_seen.state, GridChargeState::NotSeen);
        assert_eq!(not_seen.text.as_deref(), Some("Grid charging not seen on the battery monitor, stopped for tonight"));
        failed.failed_not_seen = false;
        let rejected = build_status(&failed, &input(None, Some(true), false));
        assert_eq!(rejected.state, GridChargeState::Failed);
        assert_eq!(rejected.text.as_deref(), Some("Grid charging failed (the inverter did not accept the setting)"));

        assert_eq!(build_status(&idle, &input(None, Some(true), false)).state, GridChargeState::Off);
    }

    #[test]
    fn the_saved_state_survives_a_round_trip_and_an_empty_file() {
        let saved = SavedGridCharge {
            active: true,
            adopted: true,
            since: Some(at(26, 22, 0)),
            target_soc: Some(47.0),
            reason: Some("charging you started".into()),
            started_soc: Some(38.0),
            end: Some(at(27, 6, 0)),
            failed_on: Some(night()),
            starts: 2,
            starts_night: Some(night()),
            measured_charge_a: Some(16.1),
            ..SavedGridCharge::default()
        };
        let again: SavedGridCharge = serde_json::from_value(serde_json::to_value(&saved).unwrap()).unwrap();
        assert_eq!(again, saved);
        let empty: SavedGridCharge = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(empty, SavedGridCharge::default());
    }
}
