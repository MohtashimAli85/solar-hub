use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::press::{End, Step};

const KEEP_FINISHED: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobPhase {
    Queued,
    Working,
    Done,
    Note,
    Failed,
}

impl JobPhase {
    fn finished(self) -> bool {
        matches!(self, JobPhase::Done | JobPhase::Note | JobPhase::Failed)
    }
}

/// One panel action in flight or just finished: what to show for it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Job {
    pub key: String,
    pub phase: JobPhase,
    pub message: String,
}

struct Entry {
    id: u64,
    job: Job,
    engine: bool,
    awaiting_check: bool,
    changed: Instant,
}

#[derive(Default)]
struct Inner {
    entries: Vec<Entry>,
    next_id: u64,
}

/// The panel's presses, by button: at most one at a time per key, and a new
/// press for a key replaces the old one, which then stops retrying. Presses
/// the loads engine works out (the element buttons, On and Off) carry an
/// `engine` mark; a newer one of those stops the older one's retries too.
#[derive(Default)]
pub struct Jobs {
    inner: Mutex<Inner>,
    engine_epoch: AtomicU64,
    corrections: AtomicU64,
}

impl Jobs {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn begin(&self, key: &str, engine: bool, message: &str) -> u64 {
        let mut inner = self.lock();
        inner.next_id += 1;
        let id = inner.next_id;
        inner.entries.retain(|entry| entry.job.key != key && !(engine && entry.engine && entry.job.phase == JobPhase::Queued));
        if engine {
            self.engine_epoch.fetch_add(1, Ordering::SeqCst);
        }
        inner.entries.push(Entry {
            id,
            job: Job { key: key.into(), phase: if engine { JobPhase::Queued } else { JobPhase::Working }, message: message.into() },
            engine,
            awaiting_check: false,
            changed: Instant::now(),
        });
        id
    }

    pub fn correct(&self) {
        self.corrections.fetch_add(1, Ordering::SeqCst);
        self.engine_epoch.fetch_add(1, Ordering::SeqCst);
        let mut inner = self.lock();
        for entry in inner.entries.iter_mut().filter(|entry| entry.engine && !entry.job.phase.finished()) {
            entry.job.phase = JobPhase::Note;
            entry.job.message = "Dropped: you said what the geyser is doing.".into();
            entry.awaiting_check = false;
            entry.changed = Instant::now();
        }
    }

    pub fn corrections(&self) -> u64 {
        self.corrections.load(Ordering::SeqCst)
    }

    pub fn engine_epoch(&self) -> u64 {
        self.engine_epoch.load(Ordering::SeqCst)
    }

    pub fn is_current(&self, key: &str, id: u64) -> bool {
        self.lock().entries.iter().any(|entry| entry.job.key == key && entry.id == id)
    }

    pub fn id_of(&self, key: &str) -> Option<u64> {
        self.lock().entries.iter().find(|entry| entry.job.key == key).map(|entry| entry.id)
    }

    pub fn update(&self, key: &str, id: u64, phase: JobPhase, message: impl Into<String>) {
        let mut inner = self.lock();
        if let Some(entry) = inner.entries.iter_mut().find(|entry| entry.job.key == key && entry.id == id) {
            entry.job.phase = phase;
            entry.job.message = message.into();
            entry.changed = Instant::now();
            if phase.finished() {
                entry.awaiting_check = false;
            }
        }
    }

    pub fn await_check(&self, key: &str, id: u64, message: impl Into<String>) {
        self.update(key, id, JobPhase::Working, message);
        if let Some(entry) = self.lock().entries.iter_mut().find(|entry| entry.job.key == key && entry.id == id) {
            entry.awaiting_check = true;
        }
    }

    /// The jobs whose press went out and wait for the load to show it, with how long they have waited.
    pub fn awaiting_check(&self) -> Vec<(String, u64, Duration)> {
        self.lock()
            .entries
            .iter()
            .filter(|entry| entry.awaiting_check)
            .map(|entry| (entry.job.key.clone(), entry.id, entry.changed.elapsed()))
            .collect()
    }

    pub fn snapshot(&self) -> Vec<Job> {
        let mut inner = self.lock();
        inner.entries.retain(|entry| !entry.job.phase.finished() || entry.changed.elapsed() < KEEP_FINISHED);
        inner.entries.iter().map(|entry| entry.job.clone()).collect()
    }
}

pub fn step_text(step: Step) -> String {
    match step {
        Step::Sending => "Pressing…".into(),
        Step::NotReached => "Couldn't reach the geyser remote — trying again…".into(),
        Step::Verifying => "No answer from the geyser remote — checking whether the press went through…".into(),
        Step::NotGone => "The press didn't go through — trying again…".into(),
    }
}

pub fn failure_text(end: &End) -> String {
    match end {
        End::Rejected(error) => format!("The geyser remote refused it: {error}."),
        End::NotPressed(_) => "Couldn't reach the geyser remote for 2 minutes — nothing was pressed. Check it is powered and on Wi-Fi, then try again.".into(),
        End::Unverified(_) => "The geyser remote may have pressed it but never confirmed. Check the geyser before trying again.".into(),
        End::Cancelled { .. } => "Replaced by a newer press.".into(),
        End::Pressed { .. } => String::new(),
    }
}

pub fn finish_direct(jobs: &Jobs, key: &str, id: u64, end: &End) {
    match end {
        End::Pressed { checked: false } => jobs.update(key, id, JobPhase::Done, "Done."),
        End::Pressed { checked: true } => jobs.update(key, id, JobPhase::Done, "Pressed — the geyser remote confirmed it."),
        End::Cancelled { .. } => {}
        other => jobs.update(key, id, JobPhase::Failed, failure_text(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_press_for_a_key_replaces_the_old_one() {
        let jobs = Jobs::default();
        let first = jobs.begin("up", false, "Pressing");
        let second = jobs.begin("up", false, "Pressing");
        assert!(!jobs.is_current("up", first));
        assert!(jobs.is_current("up", second));
        jobs.update("up", first, JobPhase::Failed, "late");
        assert_eq!(jobs.snapshot().len(), 1);
        assert_eq!(jobs.snapshot()[0].phase, JobPhase::Working);
    }

    #[test]
    fn a_queued_engine_press_is_dropped_by_a_newer_one() {
        let jobs = Jobs::default();
        let before = jobs.engine_epoch();
        jobs.begin("800", true, "Waiting");
        jobs.begin("off", true, "Waiting");
        assert!(jobs.engine_epoch() > before);
        let keys: Vec<String> = jobs.snapshot().into_iter().map(|job| job.key).collect();
        assert_eq!(keys, ["off"]);
    }

    #[test]
    fn a_press_waiting_for_the_load_is_listed_until_it_finishes() {
        let jobs = Jobs::default();
        let id = jobs.begin("1200", true, "Waiting");
        jobs.await_check("1200", id, "Pressed, checking the load");
        assert_eq!(jobs.awaiting_check().len(), 1);
        jobs.update("1200", id, JobPhase::Done, "Confirmed");
        assert!(jobs.awaiting_check().is_empty());
    }
}
