use std::future::Future;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::{Attempt, Button, GeyserRemote, RemoteStatus};

/// How long and how often a press is retried. The ESP32 toggles on every
/// request that reaches it, so a retry only ever follows a request that
/// provably did nothing.
pub struct Plan {
    pub backoff: &'static [Duration],
    pub budget: Duration,
    pub settle: Duration,
}

pub const MANUAL_PLAN: Plan = Plan {
    backoff: &[Duration::from_secs(5), Duration::from_secs(10), Duration::from_secs(20)],
    budget: Duration::from_secs(120),
    settle: Duration::from_secs(2),
};

pub const AUTOMATIC_PLAN: Plan = Plan {
    backoff: &[Duration::from_secs(5), Duration::from_secs(10), Duration::from_secs(20)],
    budget: Duration::from_secs(45),
    settle: Duration::from_secs(2),
};

const SLICE: Duration = Duration::from_secs(1);

impl Plan {
    fn delay(&self, tries: usize) -> Duration {
        self.backoff.get(tries).or(self.backoff.last()).copied().unwrap_or_default()
    }
}

pub trait Link: Sync {
    fn send(&self, button: Button) -> impl Future<Output = Attempt> + Send;
    fn status(&self) -> impl Future<Output = Result<RemoteStatus, String>> + Send;
    fn pause(&self, wait: Duration) -> impl Future<Output = ()> + Send;
    fn now(&self) -> Duration;
}

fn origin() -> Instant {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    *ORIGIN.get_or_init(Instant::now)
}

impl Link for GeyserRemote {
    async fn send(&self, button: Button) -> Attempt {
        GeyserRemote::send(self, button).await
    }

    async fn status(&self) -> Result<RemoteStatus, String> {
        GeyserRemote::status(self).await
    }

    async fn pause(&self, wait: Duration) {
        tokio::time::sleep(wait).await;
    }

    fn now(&self) -> Duration {
        origin().elapsed()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Sending,
    NotReached,
    Verifying,
    NotGone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// The ESP32 pressed it. `checked` means it never answered but its status showed the press.
    Pressed { checked: bool },
    Rejected(String),
    /// Gave up, and nothing went out: every request never arrived or was shown not to have taken effect.
    NotPressed(String),
    /// Gave up on a request that may have gone out and could not be checked.
    Unverified(String),
    Cancelled { may_have_gone: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landing {
    Landed,
    NotLanded,
    Unverifiable,
}

/// Whether a press sent `ago` ago went out, from the ESP32's own status.
/// The firmware keeps the last pressed button and how long ago it was (whole
/// seconds); there is no counter and no request id.
pub fn landing(status: &RemoteStatus, button: Button, ago: Duration) -> Landing {
    let ago = ago.as_secs();
    if status.uptime_s.is_some_and(|uptime| uptime < ago) {
        return Landing::Unverifiable;
    }
    if !status.last_pressed_s_ago.is_some_and(|since| since <= ago) {
        return Landing::NotLanded;
    }
    match status.last_button.as_deref() {
        Some(name) if name == button.as_str() => Landing::Landed,
        _ => Landing::Unverifiable,
    }
}

enum Check {
    Landing(Landing),
    Cancelled,
}

async fn wait<L: Link>(link: &L, total: Duration, cancelled: &(dyn Fn() -> bool + Sync)) -> bool {
    let mut left = total;
    while !left.is_zero() {
        if cancelled() {
            return false;
        }
        let slice = left.min(SLICE);
        link.pause(slice).await;
        left -= slice;
    }
    !cancelled()
}

async fn verify<L: Link>(
    link: &L,
    button: Button,
    sent_at: Duration,
    deadline: Duration,
    plan: &Plan,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Check {
    if !wait(link, plan.settle, cancelled).await {
        return Check::Cancelled;
    }
    let mut tries = 0;
    loop {
        match link.status().await {
            Ok(status) => return Check::Landing(landing(&status, button, link.now().saturating_sub(sent_at))),
            Err(_) => {
                let delay = plan.delay(tries);
                tries += 1;
                if link.now() + delay >= deadline {
                    return Check::Landing(Landing::Unverifiable);
                }
                if !wait(link, delay, cancelled).await {
                    return Check::Cancelled;
                }
            }
        }
    }
}

/// Presses `button` and keeps going until it is known to have gone out, was
/// refused, or the plan runs out. A request that never arrived is sent again
/// after a backoff. A request that was sent but unanswered is never repeated
/// on a guess: the ESP32's status is read first, and only a status that shows
/// no press since the request was sent allows the next one.
pub async fn press_reliably<L: Link>(
    link: &L,
    button: Button,
    plan: &Plan,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut (dyn FnMut(Step) + Send),
) -> End {
    let deadline = link.now() + plan.budget;
    let mut tries = 0;
    loop {
        if cancelled() {
            return End::Cancelled { may_have_gone: false };
        }
        progress(Step::Sending);
        let sent_at = link.now();
        let last = match link.send(button).await {
            Attempt::Landed => return End::Pressed { checked: false },
            Attempt::Rejected(error) => return End::Rejected(error),
            Attempt::NotSent(error) => {
                progress(Step::NotReached);
                error
            }
            Attempt::Unknown(error) => {
                progress(Step::Verifying);
                match verify(link, button, sent_at, deadline, plan, cancelled).await {
                    Check::Landing(Landing::Landed) => return End::Pressed { checked: true },
                    Check::Landing(Landing::NotLanded) => {
                        progress(Step::NotGone);
                        error
                    }
                    Check::Landing(Landing::Unverifiable) => return End::Unverified(error),
                    Check::Cancelled => return End::Cancelled { may_have_gone: true },
                }
            }
        };
        let delay = plan.delay(tries);
        tries += 1;
        if link.now() + delay >= deadline {
            return End::NotPressed(last);
        }
        if !wait(link, delay, cancelled).await {
            return End::Cancelled { may_have_gone: false };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    #[derive(Clone, Copy)]
    enum Script {
        Ok,
        Refused,
        Rejected,
        TimeoutPressed,
        TimeoutNotPressed,
    }

    struct Fake {
        state: Mutex<FakeState>,
    }

    struct FakeState {
        now: Duration,
        script: VecDeque<Script>,
        statuses: VecDeque<Result<(), ()>>,
        sends: Vec<Button>,
        pressed: Vec<(Button, Duration)>,
        pauses: Vec<Duration>,
        reboot_at: Option<Duration>,
        other_press: Option<(Button, Duration)>,
    }

    impl Fake {
        fn new(script: &[Script]) -> Self {
            Self {
                state: Mutex::new(FakeState {
                    now: Duration::from_secs(1000),
                    script: script.iter().copied().collect(),
                    statuses: VecDeque::new(),
                    sends: Vec::new(),
                    pressed: Vec::new(),
                    pauses: Vec::new(),
                    reboot_at: None,
                    other_press: None,
                }),
            }
        }

        fn status_script(self, statuses: &[Result<(), ()>]) -> Self {
            self.state.lock().unwrap().statuses = statuses.iter().copied().collect();
            self
        }

        fn rebooted(self) -> Self {
            self.state.lock().unwrap().reboot_at = Some(Duration::from_secs(1003));
            self
        }

        fn sends(&self) -> usize {
            self.state.lock().unwrap().sends.len()
        }

        fn pressed(&self) -> usize {
            self.state.lock().unwrap().pressed.len()
        }
    }

    impl Link for Fake {
        async fn send(&self, button: Button) -> Attempt {
            let mut state = self.state.lock().unwrap();
            state.sends.push(button);
            let at = state.now;
            match state.script.pop_front().unwrap_or(Script::Refused) {
                Script::Ok => {
                    state.pressed.push((button, at));
                    Attempt::Landed
                }
                Script::Refused => Attempt::NotSent("refused".into()),
                Script::Rejected => Attempt::Rejected("unknown button".into()),
                Script::TimeoutPressed => {
                    state.pressed.push((button, at));
                    state.now += Duration::from_secs(5);
                    Attempt::Unknown("timeout".into())
                }
                Script::TimeoutNotPressed => {
                    state.now += Duration::from_secs(5);
                    Attempt::Unknown("timeout".into())
                }
            }
        }

        async fn status(&self) -> Result<RemoteStatus, String> {
            let mut state = self.state.lock().unwrap();
            if let Some(Err(())) = state.statuses.pop_front() {
                return Err("no answer".into());
            }
            let last = state.pressed.last().copied().into_iter().chain(state.other_press).max_by_key(|(_, at)| *at);
            Ok(RemoteStatus {
                ip: None,
                rssi: Some(-60),
                uptime_s: Some(state.now.as_secs() - state.reboot_at.map_or(0, |at| at.as_secs())),
                last_button: last.map(|(button, _)| button.as_str().to_string()),
                last_pressed_s_ago: last.map(|(_, at)| (state.now - at).as_secs()),
                last_heard: None,
                last_heard_s_ago: None,
                ..RemoteStatus::default()
            })
        }

        async fn pause(&self, wait: Duration) {
            let mut state = self.state.lock().unwrap();
            state.pauses.push(wait);
            state.now += wait;
        }

        fn now(&self) -> Duration {
            self.state.lock().unwrap().now
        }
    }

    async fn run(link: &Fake, button: Button) -> End {
        press_reliably(link, button, &MANUAL_PLAN, &|| false, &mut |_| {}).await
    }

    #[tokio::test]
    async fn a_timeout_after_a_press_that_went_out_is_not_pressed_again() {
        let fake = Fake::new(&[Script::TimeoutPressed, Script::Ok]);
        assert_eq!(run(&fake, Button::W800).await, End::Pressed { checked: true });
        assert_eq!(fake.sends(), 1);
        assert_eq!(fake.pressed(), 1);
    }

    #[tokio::test]
    async fn a_refused_connection_is_pressed_again_after_the_backoff() {
        let fake = Fake::new(&[Script::Refused, Script::Refused, Script::Ok]);
        assert_eq!(run(&fake, Button::W1200).await, End::Pressed { checked: false });
        assert_eq!(fake.sends(), 3);
        assert_eq!(fake.pressed(), 1);
        let waited: u64 = fake.state.lock().unwrap().pauses.iter().map(Duration::as_secs).sum();
        assert_eq!(waited, 15);
    }

    #[tokio::test]
    async fn a_timeout_with_no_press_in_the_status_is_pressed_once_more() {
        let fake = Fake::new(&[Script::TimeoutNotPressed, Script::Ok]);
        assert_eq!(run(&fake, Button::W800).await, End::Pressed { checked: false });
        assert_eq!(fake.sends(), 2);
        assert_eq!(fake.pressed(), 1);
    }

    #[tokio::test]
    async fn a_timeout_that_cannot_be_checked_is_never_pressed_again() {
        let fake = Fake::new(&[Script::TimeoutPressed, Script::Ok]).status_script(&[Err(()); 40]);
        assert!(matches!(run(&fake, Button::TempUp).await, End::Unverified(_)));
        assert_eq!(fake.sends(), 1);
    }

    #[tokio::test]
    async fn a_rebooted_esp32_cannot_vouch_for_the_press() {
        let fake = Fake::new(&[Script::TimeoutNotPressed, Script::Ok]).rebooted();
        assert!(matches!(run(&fake, Button::TempDown).await, End::Unverified(_)));
        assert_eq!(fake.sends(), 1);
    }

    #[tokio::test]
    async fn another_button_in_the_window_leaves_the_outcome_unknown() {
        let fake = Fake::new(&[Script::TimeoutNotPressed, Script::Ok]);
        fake.state.lock().unwrap().other_press = Some((Button::W1200, Duration::from_secs(1003)));
        assert!(matches!(run(&fake, Button::W800).await, End::Unverified(_)));
        assert_eq!(fake.sends(), 1);
    }

    #[tokio::test]
    async fn a_status_that_fails_once_is_read_again_before_deciding() {
        let fake = Fake::new(&[Script::TimeoutPressed, Script::Ok]).status_script(&[Err(()), Ok(())]);
        assert_eq!(run(&fake, Button::W800).await, End::Pressed { checked: true });
        assert_eq!(fake.sends(), 1);
    }

    #[tokio::test]
    async fn every_unanswered_press_is_checked_before_the_next() {
        let fake = Fake::new(&[Script::TimeoutNotPressed, Script::TimeoutNotPressed, Script::TimeoutPressed, Script::Ok]);
        assert_eq!(run(&fake, Button::W800).await, End::Pressed { checked: true });
        assert_eq!(fake.sends(), 3);
        assert_eq!(fake.pressed(), 1);
    }

    #[tokio::test]
    async fn a_remote_that_stays_away_is_given_up_on_after_the_budget() {
        let fake = Fake::new(&[]);
        let end = run(&fake, Button::W800).await;
        assert_eq!(end, End::NotPressed("refused".into()));
        let state = fake.state.lock().unwrap();
        assert_eq!(state.pressed.len(), 0);
        let waited = state.now - Duration::from_secs(1000);
        assert!(waited <= MANUAL_PLAN.budget && waited >= MANUAL_PLAN.budget - Duration::from_secs(20), "{waited:?}");
        assert!(state.sends.len() >= 6);
    }

    #[tokio::test]
    async fn the_backoff_grows_then_holds() {
        let plan = &MANUAL_PLAN;
        let delays: Vec<u64> = (0..5).map(|tries| plan.delay(tries).as_secs()).collect();
        assert_eq!(delays, [5, 10, 20, 20, 20]);
    }

    #[tokio::test]
    async fn a_refusal_from_the_esp32_is_final() {
        let fake = Fake::new(&[Script::Rejected, Script::Ok]);
        assert_eq!(run(&fake, Button::W800).await, End::Rejected("unknown button".into()));
        assert_eq!(fake.sends(), 1);
    }

    #[tokio::test]
    async fn a_newer_press_cancels_the_retry() {
        let fake = Fake::new(&[Script::Refused, Script::Ok]);
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let cancelled = || calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 3;
        let end = press_reliably(&fake, Button::W800, &MANUAL_PLAN, &cancelled, &mut |_| {}).await;
        assert_eq!(end, End::Cancelled { may_have_gone: false });
        assert_eq!(fake.pressed(), 0);
    }

    #[tokio::test]
    async fn cancelling_while_checking_an_unanswered_press_says_it_may_have_gone_out() {
        let fake = Fake::new(&[Script::TimeoutPressed]).status_script(&[Err(()); 40]);
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let cancelled = || calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 6;
        let end = press_reliably(&fake, Button::W800, &MANUAL_PLAN, &cancelled, &mut |_| {}).await;
        assert_eq!(end, End::Cancelled { may_have_gone: true });
    }

    #[test]
    fn an_earlier_press_of_the_same_button_is_not_this_one() {
        let status = |button: &str, ago: u64| RemoteStatus {
            ip: None,
            rssi: None,
            uptime_s: Some(3600),
            last_button: Some(button.into()),
            last_pressed_s_ago: Some(ago),
            last_heard: None,
            last_heard_s_ago: None,
            ..RemoteStatus::default()
        };
        let sent = Duration::from_secs(8);
        assert_eq!(landing(&status("800", 6), Button::W800, sent), Landing::Landed);
        assert_eq!(landing(&status("800", 40), Button::W800, sent), Landing::NotLanded);
        assert_eq!(landing(&status("1200", 5), Button::W800, sent), Landing::Unverifiable);
        assert_eq!(landing(&status("up", 600), Button::W800, sent), Landing::NotLanded);
        let never = RemoteStatus { last_button: Some(String::new()), last_pressed_s_ago: None, ..status("", 0) };
        assert_eq!(landing(&never, Button::W800, sent), Landing::NotLanded);
        let rebooted = RemoteStatus { uptime_s: Some(3), ..status("800", 2) };
        assert_eq!(landing(&rebooted, Button::W800, sent), Landing::Unverifiable);
    }
}
