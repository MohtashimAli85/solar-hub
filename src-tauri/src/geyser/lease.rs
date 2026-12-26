use chrono::{Duration, NaiveDateTime};
use serde::{Deserialize, Serialize};

use super::{Button, GeyserRemote, RemoteStatus};

const DAY_LEASE_MINUTES: u32 = 60;
const NIGHT_LEASE_MINUTES: u32 = 20;
const DAY_RENEW_MINUTES: u32 = 15;
const NIGHT_RENEW_MINUTES: u32 = 5;
const LONGER_THAN_WANTED_S: u64 = 90;
pub const RETRY_S: i64 = 60;
const RECENT_FIRING_S: u64 = 10 * 60;
const SAME_FIRING_S: i64 = 30;
const UNARMED_WARN_MINUTES: i64 = 10;
/// A run the family switched on by hand is only leased until its end plus
/// this, so the app's own off press comes first and the timer is the backstop.
pub const RUN_MARGIN_MINUTES: i64 = 6;

/// Which of the geyser's two elements: 800 W is one bit, 1200 W the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Mask(u8);

impl Mask {
    pub const NONE: Mask = Mask(0);

    pub const fn of(low: bool, high: bool) -> Self {
        Mask(low as u8 | (high as u8) << 1)
    }

    pub fn from_buttons(buttons: &[Button]) -> Self {
        Self::of(buttons.contains(&Button::W800), buttons.contains(&Button::W1200))
    }

    pub fn parse(list: &str) -> Self {
        let mut mask = Mask::NONE;
        for token in list.split(',') {
            match token.trim() {
                "800" => mask.0 |= 1,
                "1200" => mask.0 |= 2,
                _ => return Mask::NONE,
            }
        }
        mask
    }

    pub fn name(self) -> &'static str {
        match self.0 {
            1 => "800",
            2 => "1200",
            3 => "800,1200",
            _ => "",
        }
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn and(self, other: Mask) -> Mask {
        Mask(self.0 & other.0)
    }

    pub fn or(self, other: Mask) -> Mask {
        Mask(self.0 | other.0)
    }

    pub fn minus(self, other: Mask) -> Mask {
        Mask(self.0 & !other.0)
    }

    pub fn has_low(self) -> bool {
        self.0 & 1 != 0
    }

    pub fn has_high(self) -> bool {
        self.0 & 2 != 0
    }

    pub fn buttons(self) -> Vec<Button> {
        [(self.has_low(), Button::W800), (self.has_high(), Button::W1200)]
            .into_iter()
            .filter_map(|(on, button)| on.then_some(button))
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Pressed,
    Interrupted,
}

/// The board's own report that its timer ran out and pressed (or died trying).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fired {
    pub outcome: Outcome,
    pub mask: Mask,
    pub at: NaiveDateTime,
    pub age_known: bool,
}

impl Fired {
    fn same_as(&self, other: &Fired) -> bool {
        self.outcome == other.outcome
            && self.mask == other.mask
            && (!self.age_known || !other.age_known || (self.at - other.at).num_seconds().abs() <= SAME_FIRING_S)
    }
}

/// A firing the app hasn't handled yet. After a board reboot the age is
/// unknown: an "interrupted" one is taken as new only while the board is
/// freshly up, a "pressed" one is never taken as recent.
pub fn fired(status: &RemoteStatus, now: NaiveDateTime, handled: Option<&Fired>) -> Option<Fired> {
    if !status.auto_off_supported {
        return None;
    }
    let outcome = match status.last_auto_off_outcome.as_str() {
        "pressed" => Outcome::Pressed,
        "interrupted" => Outcome::Interrupted,
        _ => return None,
    };
    let mask = Mask::parse(&status.last_auto_off_buttons);
    if mask.is_empty() {
        return None;
    }
    let (ago, age_known) = match (status.last_auto_off_s_ago, outcome, status.uptime_s) {
        (Some(ago), _, _) if ago <= RECENT_FIRING_S => (ago, true),
        (None, Outcome::Interrupted, Some(uptime)) if uptime <= RECENT_FIRING_S => (uptime, false),
        _ => return None,
    };
    let event = Fired { outcome, mask, at: now - Duration::seconds(ago as i64), age_known };
    (!handled.is_some_and(|done| done.same_as(&event))).then_some(event)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Belief {
    /// The elements the app believes are switched on, whether or not they draw.
    pub selected: Mask,
    /// Neither unknown nor unsure.
    pub sure: bool,
    pub pending: bool,
    /// The last press check confirmed, and nothing has changed the belief since.
    pub confirmed: bool,
    /// The load shows the geyser drawing at the believed level.
    pub drawing: bool,
    /// When the run the family switched on by hand is due to end.
    pub run_until: Option<NaiveDateTime>,
}

pub struct Input<'a> {
    pub now: NaiveDateTime,
    pub night: bool,
    /// `None` when the board didn't answer or the app doesn't control the geyser.
    pub board: Option<&'a RemoteStatus>,
    pub belief: Belief,
    /// Buttons the app itself pressed since the board's lease was last armed or cancelled.
    pub own_pressed: Mask,
    pub evening_run: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Arm { mask: Mask, minutes: u32 },
    Cancel,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub action: Option<Action>,
    pub wake_s: Option<u64>,
    pub warn: Option<String>,
}

#[derive(Debug, Default)]
pub struct Lease {
    unarmed_since: Option<NaiveDateTime>,
    warned: bool,
}

pub fn renew_minutes(night: bool) -> i64 {
    i64::from(if night { NIGHT_RENEW_MINUTES } else { DAY_RENEW_MINUTES })
}

fn lease_minutes(night: bool) -> u32 {
    if night { NIGHT_LEASE_MINUTES } else { DAY_LEASE_MINUTES }
}

/// Seconds until the lease should be renewed; `None` means now.
fn renew_in(board: &RemoteStatus, night: bool) -> Option<u64> {
    if board.auto_off_from_boot {
        return None;
    }
    let left = board.auto_off_s_left?;
    let minutes = u64::from(lease_minutes(night));
    if left > minutes * 60 + LONGER_THAN_WANTED_S {
        return None;
    }
    let renew_at = (minutes - renew_minutes(night) as u64) * 60;
    left.checked_sub(renew_at).filter(|wait| *wait > 0)
}

impl Lease {
    /// What to tell the board. The lease may only ever name elements the app
    /// is sure are on: it shrinks or is cancelled the moment that stops being
    /// true, and grows only after a press check confirmed the elements. The
    /// board drops an element itself when the app presses it, so a press never
    /// leaves a wrong lease behind; it is armed again after the confirmation.
    pub fn plan(&mut self, input: &Input) -> Plan {
        let Some(board) = input.board.filter(|board| board.auto_off_supported) else {
            *self = Lease::default();
            return Plan::default();
        };
        let belief = input.belief;
        let armed = if board.auto_off_armed { Mask::parse(&board.auto_off_buttons) } else { Mask::NONE };
        let warn = self.watch(input, board.auto_off_armed);
        let live = belief.sure && !belief.selected.is_empty();
        let keep = if live { armed.and(belief.selected) } else { Mask::NONE };
        let unexplained = !Mask::parse(&board.auto_off_dropped).minus(input.own_pressed).is_empty();
        let may_add = live && belief.confirmed && !belief.pending && (!unexplained || belief.drawing);
        let want = if may_add { belief.selected } else { keep };
        let mut minutes = lease_minutes(input.night);
        let mut renew = renew_in(board, input.night);
        let mut run_over = false;
        if let Some(until) = belief.run_until {
            let left = (until + Duration::minutes(RUN_MARGIN_MINUTES) - input.now).num_seconds();
            run_over = left <= 0;
            minutes = minutes.min(((left.max(0) as u64).div_ceil(60) as u32).max(1));
            let timer = board.auto_off_s_left.filter(|_| !board.auto_off_from_boot).map(|seconds| seconds as i64);
            renew = match timer {
                Some(timer) if timer > left + LONGER_THAN_WANTED_S as i64 => None,
                Some(timer) if timer + LONGER_THAN_WANTED_S as i64 >= left => Some(left.max(1) as u64),
                _ => renew,
            };
        }
        let known_off = belief.selected.is_empty() && (belief.sure || belief.confirmed);
        let action = if !belief.sure && !known_off {
            None
        } else if want.is_empty() {
            board.auto_off_armed.then_some(Action::Cancel)
        } else if run_over {
            None
        } else if want != armed || renew.is_none() {
            Some(Action::Arm { mask: want, minutes })
        } else {
            None
        };
        let wake_s = if action.is_none() && !want.is_empty() && !run_over { renew } else { None };
        Plan { action, wake_s, warn }
    }

    fn watch(&mut self, input: &Input, armed: bool) -> Option<String> {
        let exposed = input.evening_run && input.belief.sure && !input.belief.selected.is_empty() && !armed;
        if !exposed {
            self.unarmed_since = None;
            self.warned = false;
            return None;
        }
        let since = *self.unarmed_since.get_or_insert(input.now);
        if self.warned || input.now - since < Duration::minutes(UNARMED_WARN_MINUTES) {
            return None;
        }
        self.warned = true;
        Some(format!("geyser auto-off timer could not be armed for {UNARMED_WARN_MINUTES} minutes during the evening run, though the ESP32 answers"))
    }
}

pub struct Sync<'a> {
    pub host: &'a str,
    /// The app controls the geyser: enabled, automatic, a host set, not a dry run.
    pub controlled: bool,
    pub now: NaiveDateTime,
    pub night: bool,
    /// What the board's `/status` said this tick, if it answered.
    pub board: Option<RemoteStatus>,
    /// The app pressed this tick, so the board's status is read again.
    pub pressed: bool,
    pub belief: Belief,
    pub evening_run: bool,
}

#[derive(Default)]
pub struct LeaseState {
    plan: Lease,
    pub handled: Option<Fired>,
    pub handled_loaded: bool,
    pub own_pressed: Mask,
    armed_host: Option<String>,
}

impl LeaseState {
    /// Arms, renews or cancels the board's timer, with short calls that come
    /// after the tick's own presses. Returns when to look again.
    pub async fn sync(&mut self, call: Sync<'_>) -> Option<NaiveDateTime> {
        if !call.controlled {
            self.plan = Lease::default();
            if let Some(host) = self.armed_host.take() {
                if let Err(error) = GeyserRemote::quick(&host).cancel_auto_off().await {
                    tracing::warn!("geyser auto-off: could not cancel the timer after control was switched off: {error}");
                }
            }
            return None;
        }
        let remote = GeyserRemote::quick(call.host);
        let board = if call.pressed { remote.status().await.ok() } else { call.board };
        let plan = self.plan.plan(&Input {
            now: call.now,
            night: call.night,
            board: board.as_ref(),
            belief: call.belief,
            own_pressed: self.own_pressed,
            evening_run: call.evening_run,
        });
        if let Some(warning) = &plan.warn {
            tracing::warn!("{warning}");
        }
        let retry = call.now + Duration::seconds(RETRY_S);
        match plan.action {
            Some(Action::Arm { mask, minutes }) => match remote.arm_auto_off(mask.name(), minutes).await {
                Ok(()) => {
                    tracing::info!("geyser auto-off: armed for {} W, {minutes} min", mask.name());
                    self.own_pressed = Mask::NONE;
                    self.armed_host = Some(call.host.to_string());
                    Some(call.now + Duration::minutes(renew_minutes(call.night)))
                }
                Err(error) => {
                    tracing::warn!("geyser auto-off: could not arm the timer, trying again next tick: {error}");
                    Some(retry)
                }
            },
            Some(Action::Cancel) => match remote.cancel_auto_off().await {
                Ok(()) => {
                    tracing::info!("geyser auto-off: timer cancelled");
                    self.own_pressed = Mask::NONE;
                    self.armed_host = None;
                    None
                }
                Err(error) => {
                    tracing::warn!("geyser auto-off: could not cancel the timer, trying again next tick: {error}");
                    Some(retry)
                }
            },
            None => plan.wake_s.map(|seconds| call.now + Duration::seconds(seconds as i64)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn at(hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 16).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    fn board() -> RemoteStatus {
        RemoteStatus { auto_off_supported: true, uptime_s: Some(7200), ..RemoteStatus::default() }
    }

    fn armed(buttons: &str, left: u64) -> RemoteStatus {
        RemoteStatus { auto_off_armed: true, auto_off_buttons: buttons.into(), auto_off_s_left: Some(left), ..board() }
    }

    fn on(selected: Mask) -> Belief {
        Belief { selected, sure: true, pending: false, confirmed: true, drawing: true, run_until: None }
    }

    fn plan(board: Option<&RemoteStatus>, belief: Belief, night: bool) -> Plan {
        Lease::default().plan(&Input { now: at(21, 40), night, board, belief, own_pressed: Mask::NONE, evening_run: false })
    }

    const LOW: Mask = Mask(1);
    const HIGH: Mask = Mask(2);
    const BOTH: Mask = Mask(3);

    #[test]
    fn masks_parse_and_name_the_firmware_lists() {
        assert_eq!(Mask::parse("800,1200"), BOTH);
        assert_eq!(Mask::parse("1200"), HIGH);
        assert_eq!(Mask::parse(""), Mask::NONE);
        assert_eq!(Mask::parse("800,power"), Mask::NONE);
        assert_eq!(BOTH.name(), "800,1200");
        assert_eq!(Mask::from_buttons(&[Button::W1200, Button::W800]), BOTH);
        assert_eq!(BOTH.buttons(), vec![Button::W800, Button::W1200]);
    }

    #[test]
    fn old_firmware_or_no_answer_means_nothing_to_do() {
        let old = RemoteStatus { auto_off_supported: false, ..armed("800", 600) };
        assert_eq!(plan(Some(&old), on(LOW), true), Plan::default());
        assert_eq!(plan(None, on(LOW), true), Plan::default());
    }

    #[test]
    fn it_arms_only_once_the_elements_are_confirmed_on() {
        let idle = board();
        assert_eq!(plan(Some(&idle), on(LOW), true).action, Some(Action::Arm { mask: LOW, minutes: 20 }));
        for belief in [
            Belief { confirmed: false, ..on(LOW) },
            Belief { pending: true, ..on(LOW) },
            Belief { sure: false, ..on(LOW) },
            on(Mask::NONE),
        ] {
            assert_eq!(plan(Some(&idle), belief, true).action, None, "{belief:?}");
        }
    }

    #[test]
    fn the_lease_is_twenty_minutes_at_night_and_an_hour_by_day() {
        let idle = board();
        assert_eq!(plan(Some(&idle), on(BOTH), true).action, Some(Action::Arm { mask: BOTH, minutes: 20 }));
        assert_eq!(plan(Some(&idle), on(BOTH), false).action, Some(Action::Arm { mask: BOTH, minutes: 60 }));
    }

    #[test]
    fn it_renews_well_before_the_lease_runs_out() {
        let night = |left| plan(Some(&armed("800", left)), on(LOW), true);
        assert_eq!(night(1190).action, None);
        assert_eq!(night(1190).wake_s, Some(1190 - 900));
        assert_eq!(night(900).action, Some(Action::Arm { mask: LOW, minutes: 20 }));
        let day = |left| plan(Some(&armed("800", left)), on(LOW), false);
        assert_eq!(day(3500).action, None);
        assert_eq!(day(2700).action, Some(Action::Arm { mask: LOW, minutes: 60 }));
        assert_eq!(plan(Some(&armed("800", 3000)), on(LOW), true).action, Some(Action::Arm { mask: LOW, minutes: 20 }), "sunset shortens a day lease");
    }

    #[test]
    fn it_arms_again_at_once_when_the_confirmed_elements_change() {
        assert_eq!(plan(Some(&armed("800", 1190)), on(BOTH), true).action, Some(Action::Arm { mask: BOTH, minutes: 20 }));
        assert_eq!(plan(Some(&armed("800,1200", 1190)), on(HIGH), true).action, Some(Action::Arm { mask: HIGH, minutes: 20 }));
    }

    #[test]
    fn elements_off_cancel_the_lease_and_an_unsure_level_leaves_the_timer_running() {
        let lease = armed("800,1200", 1000);
        assert_eq!(plan(Some(&lease), Belief { sure: false, confirmed: false, ..on(BOTH) }, true).action, None);
        assert_eq!(plan(Some(&lease), on(Mask::NONE), true).action, Some(Action::Cancel));
        let confirmed_off = Belief { sure: false, ..on(Mask::NONE) };
        assert_eq!(plan(Some(&lease), confirmed_off, true).action, Some(Action::Cancel));
    }

    #[test]
    fn a_leased_element_the_app_believes_off_is_taken_out_before_anything_else() {
        let wrong = armed("800,1200", 1000);
        let unconfirmed = Belief { confirmed: false, ..on(LOW) };
        assert_eq!(plan(Some(&wrong), unconfirmed, true).action, Some(Action::Arm { mask: LOW, minutes: 20 }));
        let pending = Belief { pending: true, ..on(HIGH) };
        assert_eq!(plan(Some(&wrong), pending, true).action, Some(Action::Arm { mask: HIGH, minutes: 20 }));
    }

    #[test]
    fn an_unconfirmed_belief_only_keeps_what_is_already_leased() {
        let restarted = Belief { confirmed: false, ..on(BOTH) };
        assert_eq!(plan(Some(&armed("800", 1190)), restarted, true).action, None, "the app restarted: no new element is added");
        assert_eq!(plan(Some(&armed("800", 600)), restarted, true).action, Some(Action::Arm { mask: LOW, minutes: 20 }), "but the lease it has is renewed");
        assert_eq!(plan(Some(&board()), restarted, true).action, None);
    }

    #[test]
    fn a_dropped_lease_is_armed_again_when_the_app_is_still_sure() {
        let dropped = RemoteStatus { auto_off_dropped: "800".into(), ..board() };
        let own = |pressed| Lease::default().plan(&Input { now: at(21, 40), night: true, board: Some(&dropped), belief: on(LOW), own_pressed: pressed, evening_run: false });
        assert_eq!(own(Mask::NONE).action, Some(Action::Arm { mask: LOW, minutes: 20 }), "the load agrees");
        let silent = Lease::default().plan(&Input {
            now: at(21, 40),
            night: true,
            board: Some(&dropped),
            belief: Belief { drawing: false, ..on(LOW) },
            own_pressed: Mask::NONE,
            evening_run: false,
        });
        assert_eq!(silent.action, None, "a drop nobody explains waits for the load to show the geyser still on");
        let explained = Lease::default().plan(&Input {
            now: at(21, 40),
            night: true,
            board: Some(&dropped),
            belief: Belief { drawing: false, ..on(LOW) },
            own_pressed: LOW,
            evening_run: false,
        });
        assert_eq!(explained.action, Some(Action::Arm { mask: LOW, minutes: 20 }), "the app's own press explains it");
    }

    #[test]
    fn a_lease_from_before_a_board_reboot_is_renewed_cancelled_or_left_at_once() {
        let rebooted = RemoteStatus { auto_off_from_boot: true, auto_off_s_left: Some(290), ..armed("800", 290) };
        assert_eq!(plan(Some(&rebooted), on(LOW), true).action, Some(Action::Arm { mask: LOW, minutes: 20 }));
        assert_eq!(plan(Some(&rebooted), Belief { confirmed: false, ..on(LOW) }, true).action, Some(Action::Arm { mask: LOW, minutes: 20 }));
        assert_eq!(plan(Some(&rebooted), Belief { sure: false, ..on(LOW) }, true).action, None);
        assert_eq!(plan(Some(&rebooted), on(Mask::NONE), true).action, Some(Action::Cancel));
        assert_eq!(plan(Some(&rebooted), on(HIGH), true).action, Some(Action::Arm { mask: HIGH, minutes: 20 }), "a lease naming an element believed off is replaced");
    }

    #[test]
    fn a_timer_that_cannot_be_armed_for_ten_minutes_warns_once() {
        let idle = board();
        let mut lease = Lease::default();
        let belief = Belief { confirmed: false, ..on(LOW) };
        let at_time = |lease: &mut Lease, now, run| lease.plan(&Input { now, night: true, board: Some(&idle), belief, own_pressed: Mask::NONE, evening_run: run });
        assert_eq!(at_time(&mut lease, at(21, 30), true).warn, None);
        assert_eq!(at_time(&mut lease, at(21, 39), true).warn, None);
        assert!(at_time(&mut lease, at(21, 40), true).warn.is_some());
        assert_eq!(at_time(&mut lease, at(21, 50), true).warn, None, "once");
        assert_eq!(at_time(&mut lease, at(21, 55), false).warn, None);
        assert_eq!(at_time(&mut lease, at(22, 0), true).warn, None, "the clock starts over");
    }

    fn fired_status(outcome: &str, buttons: &str, ago: Option<u64>) -> RemoteStatus {
        RemoteStatus { last_auto_off_outcome: outcome.into(), last_auto_off_buttons: buttons.into(), last_auto_off_s_ago: ago, ..board() }
    }

    #[test]
    fn a_recent_firing_is_seen_once() {
        let status = fired_status("pressed", "800", Some(40));
        let first = fired(&status, at(21, 41), None).expect("recent and new");
        assert_eq!((first.outcome, first.mask, first.at), (Outcome::Pressed, LOW, at(21, 41) - Duration::seconds(40)));
        let later = fired_status("pressed", "800", Some(160));
        assert_eq!(fired(&later, at(21, 43), Some(&first)), None, "the same firing seen again");
        assert!(fired(&fired_status("pressed", "800", Some(900)), at(21, 55), None).is_none(), "too old");
        assert!(fired(&fired_status("", "", None), at(21, 41), None).is_none());
        assert!(fired(&RemoteStatus { auto_off_supported: false, ..status }, at(21, 41), None).is_none());
    }

    #[test]
    fn a_second_firing_is_not_mistaken_for_the_first() {
        let first = fired(&fired_status("pressed", "800", Some(40)), at(21, 41), None).unwrap();
        let second = fired(&fired_status("pressed", "800", Some(30)), at(22, 20), Some(&first));
        assert!(second.is_some());
    }

    #[test]
    fn after_a_board_reboot_a_handled_firing_stays_handled() {
        let first = fired(&fired_status("pressed", "800", Some(40)), at(21, 41), None).unwrap();
        assert!(fired(&fired_status("pressed", "800", None), at(21, 50), Some(&first)).is_none());
        assert!(fired(&fired_status("pressed", "800", None), at(21, 50), None).is_none(), "its age can't be told");
    }

    #[test]
    fn an_interrupted_firing_counts_only_while_the_board_is_freshly_up() {
        let fresh = RemoteStatus { uptime_s: Some(20), ..fired_status("interrupted", "800,1200", None) };
        let seen = fired(&fresh, at(21, 41), None).expect("new");
        assert_eq!((seen.outcome, seen.mask), (Outcome::Interrupted, BOTH));
        assert!(fired(&fresh, at(21, 42), Some(&seen)).is_none());
        let old = RemoteStatus { uptime_s: Some(86_400), ..fired_status("interrupted", "800,1200", None) };
        assert!(fired(&old, at(21, 41), None).is_none());
    }

    use axum::extract::{Query, State};
    use axum::http::StatusCode;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::{json, Value};
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Fake {
        status: Value,
        calls: Vec<String>,
        failing: bool,
    }

    type Shared = Arc<Mutex<Fake>>;

    async fn serve(status: Value) -> (String, Shared) {
        let shared: Shared = Arc::new(Mutex::new(Fake { status, ..Fake::default() }));
        let router = Router::new()
            .route("/status", get(|State(fake): State<Shared>| async move { Json(fake.lock().unwrap().status.clone()) }))
            .route(
                "/auto-off",
                post(|State(fake): State<Shared>, Query(params): Query<BTreeMap<String, String>>| async move {
                    let mut fake = fake.lock().unwrap();
                    fake.calls.push(format!("arm {} {}", params["buttons"], params["minutes"]));
                    if fake.failing {
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"ok": false})));
                    }
                    (StatusCode::OK, Json(json!({"ok": true})))
                }),
            )
            .route(
                "/auto-off/cancel",
                post(|State(fake): State<Shared>| async move {
                    fake.lock().unwrap().calls.push("cancel".into());
                    Json(json!({"ok": true}))
                }),
            )
            .with_state(shared.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        (address, shared)
    }

    fn firmware(armed: &str, left: u64) -> Value {
        json!({
            "ok": true, "ip": "192.168.1.100", "rssi": -60, "uptime_s": 7200,
            "last_button": "", "last_pressed_s_ago": null, "last_heard": "", "last_heard_s_ago": null,
            "auto_off_supported": true, "auto_off_armed": !armed.is_empty(), "auto_off_buttons": armed,
            "auto_off_s_left": if armed.is_empty() { Value::Null } else { json!(left) },
            "auto_off_from_boot": false, "auto_off_dropped": "", "last_auto_off_buttons": "",
            "last_auto_off_s_ago": null, "last_auto_off_outcome": ""
        })
    }

    async fn tick(state: &mut LeaseState, host: &str, belief: Belief, night: bool, controlled: bool) -> Option<NaiveDateTime> {
        let board = GeyserRemote::new(host).status().await.ok();
        state.sync(Sync { host, controlled, now: at(21, 40), night, board, pressed: false, belief, evening_run: false }).await
    }

    fn calls(fake: &Shared) -> Vec<String> {
        fake.lock().unwrap().calls.clone()
    }

    #[test]
    fn an_old_status_reply_still_parses_and_says_unsupported() {
        let old = r#"{"ok":true,"ip":"192.168.1.100","rssi":-68,"uptime_s":3600,"last_button":"800","last_pressed_s_ago":12,"last_heard":"800","last_heard_s_ago":12,"learning":false,"learn_result":"","learned":0}"#;
        let status: RemoteStatus = serde_json::from_str(old).unwrap();
        assert!(!status.auto_off_supported && !status.auto_off_armed);
        assert_eq!(status.last_auto_off_s_ago, None);
        assert_eq!(status.last_auto_off_outcome, "");
    }

    #[test]
    fn the_new_status_keys_parse() {
        let status: RemoteStatus = serde_json::from_value(json!({
            "ok": true, "uptime_s": 9, "auto_off_supported": true, "auto_off_armed": true, "auto_off_buttons": "800,1200",
            "auto_off_s_left": 640, "auto_off_from_boot": true, "auto_off_dropped": "1200",
            "last_auto_off_buttons": "800", "last_auto_off_s_ago": 33, "last_auto_off_outcome": "pressed"
        }))
        .unwrap();
        assert_eq!(
            (status.auto_off_buttons.as_str(), status.auto_off_s_left, status.auto_off_from_boot, status.auto_off_dropped.as_str()),
            ("800,1200", Some(640), true, "1200")
        );
        assert_eq!((status.last_auto_off_outcome.as_str(), status.last_auto_off_s_ago), ("pressed", Some(33)));
    }

    #[tokio::test]
    async fn old_firmware_gets_no_calls_at_all() {
        let (host, fake) = serve(json!({"ok": true, "ip": "x", "uptime_s": 5})).await;
        let mut state = LeaseState::default();
        assert_eq!(tick(&mut state, &host, on(LOW), true, true).await, None);
        assert_eq!(tick(&mut state, &host, Belief { sure: false, ..on(LOW) }, true, true).await, None);
        assert!(calls(&fake).is_empty());
    }

    #[tokio::test]
    async fn it_arms_over_http_only_after_the_press_check() {
        let (host, fake) = serve(firmware("", 0)).await;
        let mut state = LeaseState::default();
        tick(&mut state, &host, Belief { confirmed: false, pending: true, ..on(LOW) }, true, true).await;
        assert!(calls(&fake).is_empty());
        let next = tick(&mut state, &host, on(LOW), true, true).await;
        assert_eq!(calls(&fake), vec!["arm 800 20"]);
        assert_eq!(next, Some(at(21, 40) + Duration::minutes(5)));
    }

    #[tokio::test]
    async fn the_lease_is_an_hour_by_day_and_twenty_minutes_in_the_evening() {
        let (host, fake) = serve(firmware("", 0)).await;
        let mut state = LeaseState::default();
        let day = tick(&mut state, &host, on(BOTH), false, true).await;
        let night = tick(&mut state, &host, on(BOTH), true, true).await;
        assert_eq!(calls(&fake), vec!["arm 800,1200 60", "arm 800,1200 20"]);
        assert_eq!((day, night), (Some(at(21, 55)), Some(at(21, 45))), "renewed every 15 minutes by day and 5 after sunset");
    }

    #[tokio::test]
    async fn a_change_of_confirmed_elements_arms_at_once_and_only_off_cancels() {
        let (host, fake) = serve(firmware("800", 1190)).await;
        let mut state = LeaseState::default();
        tick(&mut state, &host, on(LOW), true, true).await;
        assert!(calls(&fake).is_empty(), "nothing to do while it holds");
        tick(&mut state, &host, on(BOTH), true, true).await;
        tick(&mut state, &host, Belief { sure: false, ..on(BOTH) }, true, true).await;
        tick(&mut state, &host, on(Mask::NONE), true, true).await;
        assert_eq!(calls(&fake), vec!["arm 800,1200 20", "cancel"]);
    }

    #[tokio::test]
    async fn a_dropped_lease_is_armed_again_while_the_app_is_still_sure() {
        let mut dropped = firmware("", 0);
        dropped["auto_off_dropped"] = json!("800");
        let (host, fake) = serve(dropped).await;
        let mut state = LeaseState::default();
        tick(&mut state, &host, Belief { drawing: false, ..on(LOW) }, true, true).await;
        assert!(calls(&fake).is_empty(), "an unexplained drop waits for the load");
        tick(&mut state, &host, on(LOW), true, true).await;
        assert_eq!(calls(&fake), vec!["arm 800 20"]);
        let (host, fake) = serve(json!({"auto_off_supported": true, "auto_off_dropped": "800", "uptime_s": 9000})).await;
        let mut own = LeaseState { own_pressed: LOW, ..LeaseState::default() };
        tick(&mut own, &host, Belief { drawing: false, ..on(LOW) }, true, true).await;
        assert_eq!(calls(&fake), vec!["arm 800 20"], "the app's own press explains the drop");
    }

    #[tokio::test]
    async fn a_lease_from_before_a_board_reboot_is_renewed_inside_the_window_and_left_when_unsure() {
        let mut boot = firmware("800", 280);
        boot["auto_off_from_boot"] = json!(true);
        let (host, fake) = serve(boot).await;
        let mut state = LeaseState::default();
        tick(&mut state, &host, on(LOW), true, true).await;
        tick(&mut state, &host, Belief { sure: false, ..on(LOW) }, true, true).await;
        assert_eq!(calls(&fake), vec!["arm 800 20"]);
    }

    #[tokio::test]
    async fn a_dry_run_or_a_switched_off_app_makes_no_calls_and_cleans_up_only_its_own_lease() {
        let (host, fake) = serve(firmware("", 0)).await;
        let mut state = LeaseState::default();
        assert_eq!(tick(&mut state, &host, on(LOW), true, false).await, None);
        assert!(calls(&fake).is_empty());
        tick(&mut state, &host, on(LOW), true, true).await;
        assert_eq!(calls(&fake), vec!["arm 800 20"]);
        tick(&mut state, &host, on(LOW), true, false).await;
        tick(&mut state, &host, on(LOW), true, false).await;
        assert_eq!(calls(&fake), vec!["arm 800 20", "cancel"], "one cancel, once");
    }

    #[tokio::test]
    async fn a_failed_arm_is_retried_on_the_next_tick() {
        let (host, fake) = serve(firmware("", 0)).await;
        fake.lock().unwrap().failing = true;
        let mut state = LeaseState::default();
        let next = tick(&mut state, &host, on(LOW), true, true).await;
        assert_eq!(next, Some(at(21, 40) + Duration::seconds(RETRY_S)));
        fake.lock().unwrap().failing = false;
        tick(&mut state, &host, on(LOW), true, true).await;
        assert_eq!(calls(&fake), vec!["arm 800 20", "arm 800 20"]);
    }

    #[tokio::test]
    async fn after_the_apps_own_press_the_board_is_asked_again_before_anything_is_decided() {
        let (host, fake) = serve(firmware("800,1200", 1190)).await;
        let mut stale = firmware("800,1200", 1190);
        stale["auto_off_armed"] = json!(true);
        let mut state = LeaseState::default();
        fake.lock().unwrap().status = firmware("", 0);
        let board: Option<RemoteStatus> = serde_json::from_value(stale).ok();
        state.sync(Sync { host: &host, controlled: true, now: at(21, 40), night: true, board, pressed: true, belief: on(LOW), evening_run: false }).await;
        assert_eq!(calls(&fake), vec!["arm 800 20"], "the fresh answer shows nothing armed, so only the believed element is armed");
    }

    #[test]
    fn a_handled_firing_survives_a_restart_through_its_saved_form() {
        let status = fired_status("pressed", "800", Some(40));
        let first = fired(&status, at(21, 41), None).unwrap();
        let saved: Fired = serde_json::from_str(&serde_json::to_string(&first).unwrap()).unwrap();
        let after_restart = fired_status("pressed", "800", Some(130));
        assert_eq!(fired(&after_restart, at(21, 42) + Duration::seconds(30), Some(&saved)), None);
        assert!(fired(&after_restart, at(21, 42) + Duration::seconds(30), None).is_some(), "without the saved mark it would be handled twice");
    }
}
