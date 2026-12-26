use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
use tauri::Manager;
use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;

use crate::automation::config::BatterySource;
use crate::battery::types::BatterySnapshot;

const LOW_SOC_FLOOR_PERCENT: f64 = 20.0;
const LOW_SOC_CLEAR_PERCENT: f64 = 25.0;

/// A partial telemetry reading. `None` fields mean "no data this round" and are
/// merged into whatever is already latched.
#[derive(Debug, Clone, Default)]
pub struct Reading {
    /// State of charge, 0–100.
    pub soc: Option<f64>,
    /// Battery current in amps, positive = charging, negative = discharging.
    pub current_a: Option<f64>,
    /// Whether the grid input is present.
    pub grid_on: Option<bool>,
    /// Hottest cell temperature in °C.
    pub max_temp_c: Option<f64>,
    /// Raw JBD protection status; `Some(0)` means no protection is active.
    pub protection: Option<u16>,
}

impl Reading {
    pub fn merge(&mut self, patch: &Reading) {
        if patch.soc.is_some() {
            self.soc = patch.soc;
        }
        if patch.current_a.is_some() {
            self.current_a = patch.current_a;
        }
        if patch.grid_on.is_some() {
            self.grid_on = patch.grid_on;
        }
        if patch.max_temp_c.is_some() {
            self.max_temp_c = patch.max_temp_c;
        }
        if patch.protection.is_some() {
            self.protection = patch.protection;
        }
    }

    pub fn clear_battery(&mut self) {
        self.soc = None;
        self.current_a = None;
        self.max_temp_c = None;
        self.protection = None;
    }

    pub fn from_bms(snapshot: &BatterySnapshot) -> Reading {
        let max_temp = snapshot
            .temperatures
            .iter()
            .copied()
            .fold(None, |acc, temp| Some(acc.map_or(temp, |current: f64| current.max(temp))));
        Reading {
            soc: Some(snapshot.soc as f64),
            current_a: Some(snapshot.current),
            grid_on: None,
            max_temp_c: max_temp,
            protection: Some(snapshot.protection_status),
        }
    }
}

/// Why a message may raise a system notification. Only the family having to
/// answer or do something, or something failing or being unsafe, does; the
/// rest shows in the app only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Importance {
    /// Routine status, confirmations and automatic changes.
    Info,
    /// The family needs to know every time it happens, such as the grid going
    /// off or coming back. The rule's latch already stops repeats.
    Change,
    /// The family must answer or switch something by hand. Its owner decides
    /// how often it repeats.
    Action,
    /// Something failed or is unsafe. Said once until the situation changes.
    Alert,
}

/// The same alert about the same thing is not raised again within this long.
const ALERT_REPEAT: Duration = Duration::from_secs(3 * 60 * 60);

/// The one place that decides which messages raise a notification.
#[derive(Debug, Default)]
pub struct Gate {
    alerts: HashMap<(String, String), Instant>,
}

impl Gate {
    pub fn allows(&mut self, importance: Importance, title: &str, body: &str, now: Instant) -> bool {
        match importance {
            Importance::Info => false,
            Importance::Action | Importance::Change => true,
            Importance::Alert => {
                self.alerts.retain(|_, at| now.duration_since(*at) < ALERT_REPEAT);
                let key = (title.to_string(), body.to_string());
                if self.alerts.contains_key(&key) {
                    return false;
                }
                self.alerts.insert(key, now);
                true
            }
        }
    }

    /// The situation behind an alert is over: the same words may be raised again.
    pub fn clear(&mut self, title: &str) {
        self.alerts.retain(|(alerted, _), _| alerted != title);
    }
}

struct Rule {
    key: &'static str,
    title: &'static str,
    importance: Importance,
    fires: fn(&Reading) -> Option<bool>,
    clears: fn(&Reading) -> Option<bool>,
    body: fn(&Reading) -> String,
}

const RULES: &[Rule] = &[
    Rule {
        key: "battery_full",
        importance: Importance::Info,
        title: "Battery full",
        fires: |reading| reading.soc.map(|soc| soc >= 100.0),
        clears: |reading| reading.soc.map(|soc| soc <= 95.0),
        body: |reading| format!("Battery is fully charged ({:.0}%).", reading.soc.unwrap_or(0.0)),
    },
    Rule {
        key: "high_discharge",
        importance: Importance::Info,
        title: "High discharge",
        fires: |reading| reading.current_a.map(|current| current <= -40.0),
        clears: |reading| reading.current_a.map(|current| current >= -30.0),
        body: |reading| {
            format!(
                "Battery pulling {:.1} A.",
                reading.current_a.unwrap_or(0.0).abs()
            )
        },
    },
    Rule {
        key: "battery_90",
        importance: Importance::Info,
        title: "Battery at 90%",
        fires: |reading| match (reading.soc, reading.current_a) {
            (Some(soc), Some(current)) => Some(soc <= 90.0 && current < 0.0),
            _ => None,
        },
        clears: |reading| reading.soc.map(|soc| soc >= 95.0),
        body: |reading| {
            format!(
                "Battery down to {:.0}% and discharging.",
                reading.soc.unwrap_or(0.0)
            )
        },
    },
    Rule {
        key: "half_battery",
        importance: Importance::Info,
        title: "Half battery",
        fires: |reading| match (reading.soc, reading.current_a) {
            (Some(soc), Some(current)) => Some(soc <= 50.0 && current < 0.0),
            _ => None,
        },
        clears: |reading| reading.soc.map(|soc| soc >= 55.0),
        body: |reading| {
            format!(
                "Battery at {:.0}% and discharging.",
                reading.soc.unwrap_or(0.0)
            )
        },
    },
    Rule {
        key: "low_soc",
        importance: Importance::Alert,
        title: "Low battery",
        fires: |reading| match (reading.soc, reading.current_a) {
            (Some(soc), Some(current)) => Some(soc <= LOW_SOC_FLOOR_PERCENT && current < 0.0),
            (Some(soc), None) => Some(soc <= LOW_SOC_FLOOR_PERCENT),
            _ => None,
        },
        clears: |reading| reading.soc.map(|soc| soc >= LOW_SOC_CLEAR_PERCENT),
        body: |reading| match reading.current_a {
            Some(_) => format!("Battery low at {:.0}% while discharging.", reading.soc.unwrap_or(0.0)),
            None => format!("Battery low at {:.0}%.", reading.soc.unwrap_or(0.0)),
        },
    },
    Rule {
        key: "grid_off",
        importance: Importance::Change,
        title: "Grid off",
        fires: |reading| reading.grid_on.map(|on| !on),
        clears: |reading| reading.grid_on,
        body: |_| "Grid input has dropped; running on battery.".to_string(),
    },
    Rule {
        key: "grid_back",
        importance: Importance::Change,
        title: "Grid back",
        fires: |reading| reading.grid_on,
        clears: |reading| reading.grid_on.map(|on| !on),
        body: |_| "Grid input has returned.".to_string(),
    },
    Rule {
        key: "battery_hot",
        importance: Importance::Alert,
        title: "Battery temperature",
        fires: |reading| reading.max_temp_c.map(|temp| temp >= 45.0),
        clears: |reading| reading.max_temp_c.map(|temp| temp <= 40.0),
        body: |reading| {
            format!(
                "Battery cell temperature is {:.0}°C.",
                reading.max_temp_c.unwrap_or(0.0)
            )
        },
    },
    Rule {
        key: "bms_protection",
        importance: Importance::Alert,
        title: "BMS protection",
        fires: |reading| reading.protection.map(|protection| protection != 0),
        clears: |reading| reading.protection.map(|protection| protection == 0),
        body: |_| "BMS protection is active.".to_string(),
    },
];

const BATTERY_RULES: [&str; 7] =
    ["battery_full", "high_discharge", "battery_90", "half_battery", "low_soc", "battery_hot", "bms_protection"];

pub fn rule_applies(key: &str, source: BatterySource) -> bool {
    match key {
        "battery_hot" | "bms_protection" => source == BatterySource::Ble,
        key if BATTERY_RULES.contains(&key) => source.reads_battery(),
        _ => true,
    }
}

fn evaluate(
    latest: &Reading,
    latches: &mut HashMap<&'static str, Option<bool>>,
    source: BatterySource,
) -> Vec<(Importance, &'static str, String)> {
    let mut raised = Vec::new();
    for rule in RULES.iter().filter(|rule| rule_applies(rule.key, source)) {
        let fires = (rule.fires)(latest);
        let clears = (rule.clears)(latest);
        if step_rule(latches.entry(rule.key).or_insert(None), fires, clears) {
            raised.push((rule.importance, rule.title, (rule.body)(latest)));
        }
    }
    raised
}

/// Advance one rule's latch given this round's `fires` and (when latched)
/// `clears`. Returns whether an alert should be emitted right now.
///
/// The first time a rule sees data it is primed to its current value without
/// firing; an unlatched rule fires on the false → true edge; a latched rule
/// only unlatches when its `clears` condition becomes true (hysteresis).
pub(crate) fn step_rule(latch: &mut Option<bool>, fires: Option<bool>, clears: Option<bool>) -> bool {
    let Some(fired) = fires else {
        return false;
    };
    let latched = latch.get_or_insert(fired);
    if !*latched && fired {
        *latched = true;
        return true;
    }
    if *latched && clears == Some(true) {
        *latched = false;
    }
    false
}

/// Lets callers that only need to send a notification (the automation runner)
/// depend on this instead of the concrete `Notifier`, so tests can swap in a
/// fake that doesn't need a real `AppHandle`.
pub trait NotificationSink: Send + Sync {
    fn send(&self, importance: Importance, title: &str, body: &str);

    fn clear_alerts(&self, _title: &str) {}
}

impl NotificationSink for Notifier {
    fn send(&self, importance: Importance, title: &str, body: &str) {
        Notifier::send(self, importance, title, body);
    }

    fn clear_alerts(&self, title: &str) {
        Notifier::clear_alerts(self, title);
    }
}

struct NotifierInner {
    app: AppHandle,
    enabled: AtomicBool,
    latch: StdMutex<(Reading, HashMap<&'static str, Option<bool>>)>,
    gate: StdMutex<Gate>,
    source: StdMutex<BatterySource>,
    asks: StdMutex<PendingAsks>,
}

#[derive(Debug, Default)]
struct PendingAsks {
    waiting: usize,
    shown: usize,
}

impl PendingAsks {
    fn begin(&mut self) {
        self.waiting += 1;
    }

    fn end(&mut self) {
        self.waiting = self.waiting.saturating_sub(1);
    }

    fn changed(&mut self) -> Option<Option<i64>> {
        if self.waiting == self.shown {
            return None;
        }
        self.shown = self.waiting;
        Some((self.waiting > 0).then_some(self.waiting as i64))
    }
}

#[derive(Clone)]
pub struct Notifier {
    inner: Arc<NotifierInner>,
}

impl Notifier {
    pub fn new(app: AppHandle) -> Self {
        let source = crate::storage::load_household(&app).battery_source();
        Self {
            inner: Arc::new(NotifierInner {
                app,
                enabled: AtomicBool::new(true),
                latch: StdMutex::new((Reading::default(), HashMap::new())),
                gate: StdMutex::new(Gate::default()),
                source: StdMutex::new(source),
                asks: StdMutex::new(PendingAsks::default()),
            }),
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.inner.enabled.store(enabled, Ordering::Relaxed);
    }

    /// Merges a patch and evaluates every rule. Battery alerts arrive from the
    /// BMS publisher in real time; the engine feeds grid status on each tick.
    pub async fn observe(&self, patch: Reading) {
        let source = *self.inner.source.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let raised = {
            let mut guard = self
                .inner
                .latch
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.0.merge(&patch);
            if !self.inner.enabled.load(Ordering::Relaxed) {
                return;
            }
            let latest = guard.0.clone();
            evaluate(&latest, &mut guard.1, source)
        };
        for (importance, title, body) in raised {
            self.send(importance, title, &body);
        }
    }

    pub fn set_battery_source(&self, source: BatterySource) {
        let mut current = self.inner.source.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if *current == source {
            return;
        }
        *current = source;
        let mut guard = self.inner.latch.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.0.clear_battery();
        for key in BATTERY_RULES {
            guard.1.remove(key);
        }
    }

    /// Raises a system notification when `importance` earns one; anything
    /// else is left to the app's own screens. The banner is also skipped while
    /// notifications are disabled in the config.
    pub fn send(&self, importance: Importance, title: &str, body: &str) {
        let allowed = self
            .inner
            .gate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .allows(importance, title, body, Instant::now());
        if !allowed {
            tracing::info!("in the app only ({importance:?}): {title}: {body}");
            return;
        }
        if cfg!(target_os = "android")
            && importance == Importance::Action
            && self.inner.enabled.load(Ordering::Relaxed)
            && crate::phone_questions::asks_what_the_geyser_is_doing(title, body)
        {
            crate::phone_questions::board().ask_geyser_now(body);
            return;
        }
        self.emit(title, body, false);
    }

    pub fn clear_alerts(&self, title: &str) {
        self.inner.gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clear(title);
    }

    /// Manual test alert from the UI. Always shows the banner so delivery can
    /// be verified even while notifications are disabled in the config.
    pub fn send_test(&self, title: &str, body: &str) {
        self.emit(title, body, true);
    }

    fn emit(&self, title: &str, body: &str, force: bool) {
        let app = self.inner.app.clone();
        let enabled = force || self.inner.enabled.load(Ordering::Relaxed);
        if !enabled {
            return;
        }
        #[cfg(feature = "e2e")]
        return crate::e2e::notified(title, body);
        play_alert_sound();
        let title = title.to_string();
        let body = body.to_string();
        tauri::async_runtime::spawn(async move {
            if let Err(error) = app
                .notification()
                .builder()
                .title(&title)
                .body(&body)
                .show()
            {
                tracing::warn!("failed to send notification: {error}");
            }
        });
    }
}

impl Notifier {
    /// A yes/no question as a notification with buttons, so the family can
    /// answer without opening the app. `answered` gets the reply, or nothing
    /// unless an answer button was tapped: dismissing or opening it is no answer.
    pub fn ask(&self, title: &str, body: &str, buttons: (&'static str, &'static str), answered: impl FnOnce(Option<bool>) + Send + 'static) {
        if !self.inner.enabled.load(Ordering::Relaxed) {
            return;
        }
        #[cfg(feature = "e2e")]
        return crate::e2e::asked(title, body, buttons, Box::new(answered));
        play_alert_sound();
        tracing::info!("asking: {title}: {body}");
        if cfg!(target_os = "android") {
            crate::phone_questions::board().ask(title, body, buttons, Box::new(answered));
            return;
        }
        #[cfg(not(target_os = "macos"))]
        self.send(Importance::Action, title, body);
        let (title, body) = (title.to_string(), body.to_string());
        self.track_ask(true);
        let notifier = self.clone();
        std::thread::spawn(move || {
            let reply = ask_blocking(&title, &body, buttons);
            notifier.track_ask(false);
            answered(reply);
        });
    }

    fn track_ask(&self, begun: bool) {
        let change = {
            let mut asks = self.inner.asks.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if begun {
                asks.begin();
            } else {
                asks.end();
            }
            asks.changed()
        };
        #[cfg(target_os = "macos")]
        if let Some(count) = change {
            if let Some(window) = self.inner.app.get_webview_window("main") {
                if let Err(error) = window.set_badge_count(count) {
                    tracing::warn!("could not set the Dock badge: {error}");
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = change;
    }
}

fn tapped_answer(tapped: &str, buttons: (&str, &str)) -> Option<bool> {
    if tapped == buttons.0 {
        Some(true)
    } else if tapped == buttons.1 {
        Some(false)
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn ask_blocking(title: &str, body: &str, buttons: (&str, &str)) -> Option<bool> {
    use mac_notification_sys::{MainButton, Notification, NotificationResponse};
    let _ = mac_notification_sys::set_application(APP_ID);
    let response = Notification::new()
        .title(title)
        .message(body)
        .main_button(MainButton::DropdownActions("Answer", &[buttons.0, buttons.1]))
        .wait_for_click(true)
        .send();
    match response {
        Ok(NotificationResponse::ActionButton(name)) => tapped_answer(&name, buttons),
        Ok(_) => None,
        Err(error) => {
            tracing::warn!("question notification failed: {error}");
            None
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn ask_blocking(_title: &str, _body: &str, _buttons: (&str, &str)) -> Option<bool> {
    None
}

#[cfg(target_os = "macos")]
const APP_ID: &str = "com.mohtashimali.solarhub";

/// Plays the macOS Glass alert sound directly. Banner-attached sounds are
/// suppressed whenever the app is frontmost, so the sound is emitted here to
/// guarantee exactly one audible cue per notification, focused or not.
fn play_alert_sound() {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("afplay")
            .arg("/System/Library/Sounds/Glass.aiff")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_follows_the_waiting_questions() {
        let mut asks = PendingAsks::default();
        assert_eq!(asks.changed(), None);
        asks.begin();
        assert_eq!(asks.changed(), Some(Some(1)));
        assert_eq!(asks.changed(), None);
        asks.begin();
        asks.begin();
        assert_eq!(asks.changed(), Some(Some(3)));
        asks.end();
        assert_eq!(asks.changed(), Some(Some(2)));
        asks.end();
        asks.end();
        assert_eq!(asks.changed(), Some(None));
        asks.end();
        assert_eq!(asks.changed(), None);
    }

    #[test]
    fn a_question_answered_before_the_badge_updates_leaves_none() {
        let mut asks = PendingAsks::default();
        asks.begin();
        asks.end();
        assert_eq!(asks.changed(), None);
    }

    #[test]
    fn only_a_tap_on_an_answer_button_answers() {
        let buttons = ("On now", "Not today");
        assert_eq!(tapped_answer("On now", buttons), Some(true));
        assert_eq!(tapped_answer("Not today", buttons), Some(false));
        assert_eq!(tapped_answer("Close", buttons), None);
        assert_eq!(tapped_answer("", buttons), None);
    }

    #[test]
    fn only_questions_chores_and_failures_raise_a_notification() {
        let mut gate = Gate::default();
        let now = Instant::now();
        assert!(!gate.allows(Importance::Info, "Geyser", "Confirmed: the geyser is on at 1200 W", now));
        assert!(gate.allows(Importance::Action, "Water tank", "Good sun: turn on the motor.", now));
        assert!(gate.allows(Importance::Alert, "Geyser", "The ESP32 geyser remote didn't answer.", now));
    }

    #[test]
    fn a_chore_reminder_repeats_on_its_owners_cadence() {
        let mut gate = Gate::default();
        let now = Instant::now();
        for minutes in [0, 30, 60] {
            assert!(gate.allows(Importance::Action, "Scooter", "Plug in the scooter.", now + Duration::from_secs(minutes * 60)));
        }
    }

    #[test]
    fn the_same_alert_is_said_once_until_the_situation_changes() {
        let mut gate = Gate::default();
        let now = Instant::now();
        assert!(gate.allows(Importance::Alert, "Geyser", "The ESP32 didn't answer.", now));
        assert!(!gate.allows(Importance::Alert, "Geyser", "The ESP32 didn't answer.", now + Duration::from_secs(60)));
        assert!(gate.allows(Importance::Alert, "Geyser", "Check the geyser panel.", now + Duration::from_secs(120)), "a different message");
        assert!(gate.allows(Importance::Alert, "Scooter", "The ESP32 didn't answer.", now + Duration::from_secs(120)), "another thing");
        gate.clear("Geyser");
        assert!(gate.allows(Importance::Alert, "Geyser", "The ESP32 didn't answer.", now + Duration::from_secs(180)));
        assert!(gate.allows(Importance::Alert, "Scooter", "The ESP32 didn't answer.", now + ALERT_REPEAT + Duration::from_secs(300)), "long after");
    }

    #[test]
    fn battery_status_stays_in_the_app_but_unsafe_readings_alert() {
        for rule in RULES {
            let expected = matches!(rule.key, "low_soc" | "battery_hot" | "bms_protection");
            assert_eq!(rule.importance == Importance::Alert, expected, "{}", rule.key);
            assert_ne!(rule.importance, Importance::Action, "{}", rule.key);
            assert_eq!(rule.importance == Importance::Change, matches!(rule.key, "grid_off" | "grid_back"), "{}", rule.key);
        }
    }

    #[test]
    fn grid_changes_notify_every_time_even_the_same_afternoon() {
        let mut gate = Gate::default();
        let now = Instant::now();
        for minutes in [0, 20, 40, 60] {
            let at = now + Duration::from_secs(minutes * 60);
            assert!(gate.allows(Importance::Change, "Grid off", "Grid input has dropped; running on battery.", at));
            assert!(gate.allows(Importance::Change, "Grid back", "Grid input has returned.", at));
        }
    }

    #[test]
    fn grid_notifies_on_each_change_only_and_unknown_is_no_change() {
        let mut latches = HashMap::new();
        let mut titles = Vec::new();
        for reading in [grid(true), grid(false), grid(false), Reading::default(), grid(false), grid(true), grid(true), grid(false), grid(true)] {
            for (importance, title, _) in evaluate(&reading, &mut latches, BatterySource::None) {
                assert_eq!(importance, Importance::Change);
                titles.push(title);
            }
        }
        assert_eq!(titles, ["Grid off", "Grid back", "Grid off", "Grid back"]);
    }

    #[test]
    fn rules_prime_without_firing() {
        let mut latch = None;
        assert!(!step_rule(&mut latch, Some(true), Some(false)));
        assert_eq!(latch, Some(true));
        assert!(!step_rule(&mut latch, Some(true), Some(false)));
        assert_eq!(latch, Some(true));
    }

    #[test]
    fn unlatched_rule_fires_on_false_to_true_edge() {
        let mut latch = None;
        assert!(!step_rule(&mut latch, Some(false), Some(true)));
        assert_eq!(latch, Some(false));
        assert!(step_rule(&mut latch, Some(true), Some(true)));
        assert_eq!(latch, Some(true));
    }

    #[test]
    fn latched_rule_only_clears_via_clears_condition() {
        let mut latch = Some(true);
        assert!(!step_rule(&mut latch, Some(false), Some(false)));
        assert_eq!(latch, Some(true), "hysteresis: no unlatch without clears");
        assert!(!step_rule(&mut latch, Some(false), Some(true)));
        assert_eq!(latch, Some(false));
    }

    #[test]
    fn no_data_rounds_leave_the_latch_untouched() {
        let mut latch = Some(true);
        assert!(!step_rule(&mut latch, None, None));
        assert_eq!(latch, Some(true));
        let mut latch = Some(false);
        assert!(!step_rule(&mut latch, None, None));
        assert_eq!(latch, Some(false));
    }

    #[test]
    fn from_bms_reads_cells_and_protection() {
        let mut snapshot = BatterySnapshot::new("bms".into(), "test".into());
        snapshot.soc = 55;
        snapshot.current = -12.5;
        snapshot.temperatures = vec![22.0, 31.0, 28.0];
        snapshot.protection_status = 0;
        let reading = Reading::from_bms(&snapshot);
        assert_eq!(reading.soc, Some(55.0));
        assert_eq!(reading.current_a, Some(-12.5));
        assert_eq!(reading.max_temp_c, Some(31.0));
        assert_eq!(reading.protection, Some(0));

        snapshot.protection_status = 0b10;
        let reading = Reading::from_bms(&snapshot);
        assert_eq!(reading.protection, Some(0b10));
    }

    #[test]
    fn empty_snapshot_yields_no_cell_temperature() {
        let snapshot = BatterySnapshot::new("bms".into(), "test".into());
        let reading = Reading::from_bms(&snapshot);
        assert_eq!(reading.max_temp_c, None);
    }

    fn raised_titles(source: BatterySource, readings: &[Reading]) -> Vec<&'static str> {
        let mut latest = Reading::default();
        let mut latches = HashMap::new();
        let mut titles = Vec::new();
        for patch in readings {
            latest.merge(patch);
            titles.extend(evaluate(&latest, &mut latches, source).into_iter().map(|(_, title, _)| title));
        }
        titles
    }

    fn soc(soc: f64) -> Reading {
        Reading { soc: Some(soc), ..Reading::default() }
    }

    fn bms(soc: f64, current_a: f64) -> Reading {
        Reading { soc: Some(soc), current_a: Some(current_a), ..Reading::default() }
    }

    fn grid(on: bool) -> Reading {
        Reading { grid_on: Some(on), ..Reading::default() }
    }

    #[test]
    fn bluetooth_keeps_every_battery_alert() {
        let hot = Reading { max_temp_c: Some(46.0), ..Reading::default() };
        let protection = Reading { protection: Some(0b10), ..Reading::default() };
        let calm = Reading { max_temp_c: Some(30.0), protection: Some(0), ..Reading::default() };
        let titles = raised_titles(BatterySource::Ble, &[bms(60.0, -5.0), calm, bms(19.0, -5.0), hot, protection]);
        assert_eq!(titles, ["Half battery", "Low battery", "Battery temperature", "BMS protection"]);
        assert!(raised_titles(BatterySource::Ble, &[bms(60.0, 5.0), bms(15.0, 5.0)]).is_empty(), "charging at 15% is no low-battery alert");
    }

    #[test]
    fn an_inverter_battery_raises_a_low_battery_alert_from_its_percent_alone() {
        let titles = raised_titles(BatterySource::Inverter, &[soc(60.0), soc(25.0), soc(19.0)]);
        assert_eq!(titles, ["Low battery"], "without current only the low-battery alert can tell");
        let (importance, _, body) = {
            let latest = soc(19.0);
            evaluate(&latest, &mut HashMap::from([("low_soc", Some(false))]), BatterySource::Inverter).remove(0)
        };
        assert_eq!(importance, Importance::Alert);
        assert_eq!(body, "Battery low at 19%.");
        let with_current = raised_titles(BatterySource::Inverter, &[bms(60.0, -4.0), bms(19.0, -4.0)]);
        assert_eq!(with_current, ["Half battery", "Low battery"]);
    }

    #[test]
    fn an_inverter_battery_never_raises_the_bms_only_alerts() {
        let hot = Reading { max_temp_c: Some(60.0), protection: Some(0b1), ..Reading::default() };
        let calm = Reading { max_temp_c: Some(25.0), protection: Some(0), ..Reading::default() };
        assert!(raised_titles(BatterySource::Inverter, &[calm, hot]).is_empty());
    }

    #[test]
    fn with_no_battery_only_the_grid_speaks() {
        for source in [BatterySource::None, BatterySource::Unset] {
            let hot = Reading { soc: Some(10.0), current_a: Some(-30.0), max_temp_c: Some(60.0), protection: Some(1), ..Reading::default() };
            let titles = raised_titles(source, &[bms(60.0, -5.0), hot, grid(true), grid(false)]);
            assert_eq!(titles, ["Grid off"], "{source:?}");
        }
    }

    #[test]
    fn grid_alerts_are_the_same_for_every_source() {
        for source in [BatterySource::Ble, BatterySource::Inverter, BatterySource::None, BatterySource::Unset] {
            assert_eq!(raised_titles(source, &[grid(true), grid(false), grid(true)]), ["Grid off", "Grid back"], "{source:?}");
        }
    }

    #[test]
    fn the_rules_each_source_may_raise_are_the_ones_it_can_vouch_for() {
        for rule in RULES {
            assert!(rule_applies(rule.key, BatterySource::Ble), "{}", rule.key);
            let battery = BATTERY_RULES.contains(&rule.key);
            assert_eq!(rule_applies(rule.key, BatterySource::Inverter), !matches!(rule.key, "battery_hot" | "bms_protection"), "{}", rule.key);
            assert_eq!(rule_applies(rule.key, BatterySource::None), !battery, "{}", rule.key);
        }
    }
}
