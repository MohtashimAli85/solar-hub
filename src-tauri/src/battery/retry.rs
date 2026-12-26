use std::collections::VecDeque;
use std::time::{Duration, Instant};

use tokio::sync::Notify;

const FIRST_DELAY: Duration = Duration::from_secs(2);
const MAX_DELAY: Duration = Duration::from_secs(60);
const TURN_ON_TRIES: usize = 3;
const TURN_ON_WINDOW: Duration = Duration::from_secs(3600);

pub struct Backoff {
    next: Duration,
}

impl Backoff {
    pub fn new() -> Self {
        Self { next: FIRST_DELAY }
    }

    /// True when the kick cut the wait short, which also starts the delays over.
    pub async fn wait(&mut self, kick: &Notify) -> bool {
        tokio::select! {
            _ = tokio::time::sleep(self.next) => {
                self.next = (self.next * 2).min(MAX_DELAY);
                false
            }
            _ = kick.notified() => {
                self.next = FIRST_DELAY;
                true
            }
        }
    }
}

/// Someone who keeps switching Bluetooth off means it, so it is only forced on a few times an hour.
#[derive(Default)]
pub struct TurnOnBudget {
    used: VecDeque<Instant>,
}

impl TurnOnBudget {
    pub fn take(&mut self, now: Instant) -> bool {
        while self.used.front().is_some_and(|at| now.duration_since(*at) >= TURN_ON_WINDOW) {
            self.used.pop_front();
        }
        if self.used.len() >= TURN_ON_TRIES {
            return false;
        }
        self.used.push_back(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn retry_delays_double_up_to_a_minute_and_start_over_on_a_kick() {
        let kick = Notify::new();
        let mut backoff = Backoff::new();
        for expected in [2, 4, 8, 16, 32, 60, 60] {
            let started = tokio::time::Instant::now();
            assert!(!backoff.wait(&kick).await);
            assert_eq!(started.elapsed().as_secs(), expected);
        }
        kick.notify_one();
        let started = tokio::time::Instant::now();
        assert!(backoff.wait(&kick).await);
        assert_eq!(started.elapsed().as_secs(), 0);
        backoff.wait(&kick).await;
        assert_eq!(started.elapsed().as_secs(), 2);
    }

    #[test]
    fn retry_forces_bluetooth_on_only_three_times_an_hour() {
        let mut budget = TurnOnBudget::default();
        let start = Instant::now();
        assert!((0..3).all(|n| budget.take(start + Duration::from_secs(n))));
        assert!(!budget.take(start + Duration::from_secs(60)));
        assert!(budget.take(start + TURN_ON_WINDOW));
    }
}
