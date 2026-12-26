//! Questions waiting for an answer from an Android notification's buttons. The
//! watch service shows them and hands the tap back here.

use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::automation::loads::{AskAbout, EditState, LoadEdit, LoadKind, GEYSER_TITLE};
use crate::automation::{AutomationState, AutomationStatus};

/// A question is asked a little before the status shows it.
const SETTLING: Duration = Duration::from_secs(3 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    Loads,
    Tank,
    GeyserCloudy,
    GeyserNow,
}

pub enum Reply {
    Ask(Box<dyn FnOnce(Option<bool>) + Send>),
    GeyserNow,
}

struct Pending {
    id: u64,
    topic: Topic,
    title: String,
    body: String,
    buttons: [&'static str; 2],
    asked: Instant,
    seen_open: bool,
    reply: Reply,
}

impl Pending {
    fn live(&mut self, status: &AutomationStatus, now: Instant) -> bool {
        let loads = &status.loads;
        let open = match self.topic {
            Topic::Loads => loads.question.as_ref().is_some_and(|question| question.text == self.body),
            Topic::Tank => loads.tank_question.is_some(),
            Topic::GeyserCloudy => loads.geyser.asking_since.is_some(),
            Topic::GeyserNow => loads.geyser.needs_answer,
        };
        self.seen_open |= open;
        open || (!self.seen_open && now.duration_since(self.asked) < SETTLING)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Shown {
    pub id: u64,
    pub topic: Topic,
    pub title: String,
    pub body: String,
    /// The answer buttons, in the order their index is sent back.
    pub buttons: [&'static str; 2],
    pub open_app: bool,
}

#[derive(Default)]
pub struct Board {
    last_id: u64,
    pending: Vec<Pending>,
}

impl Board {
    fn add(&mut self, topic: Topic, title: &str, body: &str, buttons: [&'static str; 2], reply: Reply, now: Instant) {
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        self.last_id = millis.max(self.last_id + 1);
        self.pending.retain(|pending| pending.topic != topic);
        self.pending.push(Pending {
            id: self.last_id,
            topic,
            title: title.to_string(),
            body: body.to_string(),
            buttons,
            asked: now,
            seen_open: false,
            reply,
        });
    }

    pub fn ask(&mut self, title: &str, body: &str, buttons: (&'static str, &'static str), reply: Box<dyn FnOnce(Option<bool>) + Send>) {
        let topic = if buttons == AskAbout::Geyser.buttons() {
            Topic::GeyserCloudy
        } else if title == crate::automation::water::TITLE {
            Topic::Tank
        } else {
            Topic::Loads
        };
        self.add(topic, title, body, [buttons.0, buttons.1], Reply::Ask(reply), Instant::now());
    }

    pub fn ask_geyser_now(&mut self, body: &str) {
        self.add(Topic::GeyserNow, GEYSER_TITLE, body, ["It's off", "It's on"], Reply::GeyserNow, Instant::now());
    }

    pub fn shown(&mut self, status: &AutomationStatus, now: Instant) -> Vec<Shown> {
        self.pending.retain_mut(|pending| pending.live(status, now));
        self.pending
            .iter()
            .map(|pending| Shown {
                id: pending.id,
                topic: pending.topic,
                title: pending.title.clone(),
                body: pending.body.clone(),
                buttons: pending.buttons,
                open_app: pending.topic == Topic::GeyserNow,
            })
            .collect()
    }

    /// `None` for a question that was answered, replaced or is no longer open.
    pub fn take(&mut self, id: u64, status: &AutomationStatus, now: Instant) -> Option<Reply> {
        let index = self.pending.iter().position(|pending| pending.id == id)?;
        let mut pending = self.pending.remove(index);
        pending.live(status, now).then_some(pending.reply)
    }
}

pub fn board() -> MutexGuard<'static, Board> {
    static BOARD: Mutex<Board> = Mutex::new(Board { last_id: 0, pending: Vec::new() });
    BOARD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The engine's "say what the geyser is doing" notices.
pub fn asks_what_the_geyser_is_doing(title: &str, body: &str) -> bool {
    title == GEYSER_TITLE
        && (body.starts_with("Is the geyser on?") || body.starts_with("The app can't tell what the geyser is doing, so it presses nothing"))
}

pub async fn open_questions(app: &AppHandle) -> Vec<Shown> {
    let Some(state) = app.try_state::<AutomationState>() else {
        return Vec::new();
    };
    if state.mirroring_mac.load(Ordering::SeqCst) {
        return Vec::new();
    }
    let status = state.status().await;
    board().shown(&status, Instant::now())
}

/// A tap on answer button `choice`. `false` when the question had gone.
pub async fn answer(app: &AppHandle, id: u64, choice: usize) -> bool {
    let Some(state) = app.try_state::<AutomationState>() else {
        return false;
    };
    if choice > 1 || state.mirroring_mac.load(Ordering::SeqCst) {
        return false;
    }
    let status = state.status().await;
    let Some(reply) = board().take(id, &status, Instant::now()) else {
        return false;
    };
    match reply {
        Reply::Ask(answered) => answered(Some(choice == 0)),
        Reply::GeyserNow => {
            let edit = LoadEdit {
                load: LoadKind::Geyser,
                state: if choice == 0 { EditState::Off } else { EditState::On },
                watts: None,
                kwh: None,
                soc: None,
            };
            if let Err(error) = crate::automation::commands::edit_load(app.clone(), app.state(), edit).await {
                tracing::warn!("could not take the geyser answer: {error}");
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noop() -> Box<dyn FnOnce(Option<bool>) + Send> {
        Box::new(|_| {})
    }

    #[test]
    fn a_closed_question_cannot_be_answered() {
        let mut board = Board::default();
        let start = Instant::now();
        let mut status = AutomationStatus::default();
        board.ask("Geyser", "Cloudy today?", AskAbout::Geyser.buttons(), noop());
        let shown = board.shown(&status, start);
        assert_eq!(shown[0].topic, Topic::GeyserCloudy);
        status.loads.geyser.asking_since = Some(chrono::Local::now().naive_local());
        assert_eq!(board.shown(&status, start).len(), 1);
        status.loads.geyser.asking_since = None;
        assert!(board.take(shown[0].id, &status, start).is_none());
    }

    #[test]
    fn a_newer_question_replaces_the_older_one() {
        let mut board = Board::default();
        let start = Instant::now();
        let status = AutomationStatus::default();
        board.ask_geyser_now("Is the geyser on?");
        let old = board.shown(&status, start)[0].id;
        board.ask_geyser_now("Is the geyser on?");
        assert!(board.take(old, &status, start).is_none());
        assert_eq!(board.shown(&status, start).len(), 1);
    }

    #[test]
    fn an_open_question_answers_once() {
        let mut board = Board::default();
        let start = Instant::now();
        let mut status = AutomationStatus::default();
        status.loads.geyser.needs_answer = true;
        board.ask_geyser_now("Is the geyser on?");
        let id = board.shown(&status, start)[0].id;
        assert!(board.take(id, &status, start).is_some());
        assert!(board.take(id, &status, start).is_none());
    }

    #[test]
    fn a_question_the_status_never_showed_expires() {
        let mut board = Board::default();
        board.ask_geyser_now("Is the geyser on?");
        assert!(board.shown(&AutomationStatus::default(), Instant::now() + SETTLING).is_empty());
    }

    #[test]
    fn only_the_geyser_truth_notices_get_buttons() {
        assert!(asks_what_the_geyser_is_doing("Geyser", "Is the geyser on? About 800 W has come on"));
        assert!(!asks_what_the_geyser_is_doing("Geyser", "The geyser remote didn't answer."));
        assert!(!asks_what_the_geyser_is_doing("Scooter", "Is the geyser on?"));
    }
}
