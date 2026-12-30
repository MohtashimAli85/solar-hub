use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, Timelike};
use serde::{Deserialize, Serialize};

use crate::automation::agent::{EvDayRow, LoadsAiInput};
use crate::automation::config::AutomationConfig;
use crate::automation::history::{Sample, CLOUD_SOURCE, CLOUD_SOURCE_DRAW};
use crate::automation::solar::{self, PvPoint};
use crate::automation::telemetry::{soc_per_ah, FULL_SOC};
use crate::automation::weather::{Forecast, PERFORMANCE_RATIO};
use crate::notifications::Importance;
use crate::geyser::lease::{self, Mask};
use crate::geyser::Button;

mod ai;
mod belief;
mod boost;
mod saved;
mod topups;

pub use belief::{By, GeyserNow, NowKind};
pub use boost::GeyserBoost;
pub use topups::{GeyserTopups, TopUpInput};

pub use saved::{CatchUp, CaughtUp, SavedDay};
pub use ai::{AiMode, AiStatus, Checker, LoadsQuestion, Verified};

pub const GEYSER_TITLE: &str = "Geyser";
pub const EV_TITLE: &str = "Scooter";
pub const HOTPLATE_TITLE: &str = "Hotplate";
pub const OTHER_TITLE: &str = "Other loads";
pub const LOADS_TITLE: &str = "Solar loads";

const STEP_MINUTES: i64 = 15;
const FLOOR_MARGIN_SOC: f64 = 5.0;
const MIN_RUN_MINUTES: i64 = 30;
const CHARGER_EFFICIENCY: f64 = 0.9;
const INVERTER_EFFICIENCY: f64 = 0.9;
/// Load steps smaller than this are fans and fridges, not one of the loads.
const MIN_STEP_W: f64 = 400.0;
const MAX_GAP_MINUTES: i64 = 20;
const LOST_MARGIN_W: f64 = 250.0;
/// A load the app just asked for wins a close match against one it didn't.
const EXPECTED_BONUS_W: f64 = 100.0;
const STICKY_SHARE: f64 = 0.5;
const IDLE_CHECK_SHARE: f64 = 0.6;
const EXPECT_MINUTES: i64 = 20;
const STOP_NOTIFY_AFTER_MINUTES: i64 = 10;
const READY_AFTER_STOP_MINUTES: i64 = 20;
/// A charger that switches itself off above this estimate has filled the pack.
const EV_FULL_GUESS_SOC: f64 = 80.0;
const EV_READ_MINUTES: i64 = 30;
const EV_NIGHT_READ_MINUTES: i64 = 120;
const EV_LIVE_READ_MINUTES: i64 = 60;
/// Two live reads this far apart or closer can tell charging from not.
const EV_COMPARE_HOURS: i64 = 6;
/// The scooter reads in 0.5% steps; a rise of this much is the charger.
const EV_RISE_PCT: f64 = 1.0;
const EV_CHECK_ATTEMPTS: u32 = 3;
const EV_CHECK_RETRY_MINUTES: i64 = 30;
/// Today's sun counts as able to charge the scooter when it gives this share.
const EV_SUNNY_SHARE: f64 = 0.9;
/// A motor run this long that stops makes the app ask if the tank is full.
const TANK_ASK_AFTER_MINUTES: i64 = 5;
/// Near full and barely charging, the inverter holds the panels back to the
/// house load, so live solar says nothing about what the panels could give.
const NEARLY_FULL_SOC: f64 = 95.0;
const EV_NEARLY_FULL_PCT: f64 = 95.0;
/// A morning this cold means cold water: the geyser heats today whatever the
/// sun, with the grid topping up.
const OFF_SEASON_NOTE: &str = "Outside winter the app leaves the geyser alone; switch it on by hand if you want it.";
const NEARLY_FULL_IDLE_A: f64 = 5.0;
const EV_FULL_MESSAGE: &str = "Scooter full — switch the charger off at the wall first, then unplug the battery.";
const ACTIVE_TICK_MINUTES: i64 = 2;
const IDLE_TICK_MINUTES: i64 = 5;
const RATIO_MIN_SAMPLES: usize = 12;
const RATIO_MIN_FLOORS: usize = 6;
/// Most held-back readings only show the house's load; the highest few show
/// how much the sun gave at least.
const RATIO_FLOOR_PERCENTILE: f64 = 0.9;
/// Charging at this share of the highest current seen is the inverter's limit,
/// as long as that current is at least this many amps.
const CHARGE_CAP_SHARE: f64 = 0.9;
const CHARGE_CAP_MIN_A: f64 = 20.0;
const RATIO_RANGE: (f64, f64) = (0.35, 2.0);
const RATIO_MIN_RADIATION: f64 = 300.0;
const RATIO_PERCENTILE: f64 = 0.75;
const GEYSER_COMMAND_WAIT_MINUTES: i64 = 4;
const GEYSER_COMMAND_GAP_MINUTES: i64 = 5;
const GEYSER_WATCH_MINUTES: i64 = 10;
/// A geyser that goes off by itself is taken as hot only after this share of
/// the day's need, and at least this much, has gone in.
const GEYSER_SET_C: f64 = 78.0;
const GEYSER_COOL_C_PER_HOUR: f64 = 2.3;
const GEYSER_COLDEST_C: f64 = 20.0;
const WH_PER_LITRE_C: f64 = 1.163;
const GEYSER_HOT_SHARE: f64 = 0.8;
/// Battery flow (W) still counted as "not draining" while the geyser runs on sun.
const GEYSER_SUN_DRAIN_W: f64 = 150.0;
const GRID_SHARE_MARGIN_W: f64 = 150.0;
const GEYSER_UNKNOWN_LOAD_W: f64 = 400.0;
/// With the battery full the geyser goes for the biggest level within this
/// much of the spare sun; a drain steps it down again.
const GEYSER_LEND_W: f64 = 400.0;
/// A level up waits this long after the last press, and longer after a step down.
const GEYSER_STEP_UP_MINUTES: i64 = 10;
const GEYSER_UP_AFTER_DOWN_MINUTES: i64 = 30;
/// What the app believed is on is picked up again after a restart if it was
/// saved this recently.
const SAVED_LOADS_FRESH_MINUTES: i64 = 20;
/// Load readings to see after a start before the app presses on its own: the
/// first one may be from before the restart.
const READINGS_BEFORE_PRESSING: u32 = 2;
const READINGS_BEFORE_STEP_UP: u32 = 4;
const GEYSER_NOT_HOTPLATE_MINUTES: i64 = 90;
const GEYSER_ASK_GAP_MINUTES: i64 = 30;
/// With the ESP32 in charge, a step in the load is only read as the geyser
/// coming on or changing level this long after the app pressed or the
/// family's remote was heard; otherwise it is another load.
const GEYSER_FREE_MINUTES: i64 = 10;
/// The share of the inverter's maximum the house is kept under.
const INVERTER_BUDGET: f64 = 0.9;
/// Load the app can't place above this is taken as the hotplate, which can be
/// turned up to its top level at any moment. A step read as the water motor
/// may be the hotplate too: the load alone can't tell them apart.
const HOTPLATE_SEEN_W: f64 = 600.0;
const HOTPLATE_GEYSER_OFF_W: f64 = 3300.0;
const HOTPLATE_GEYSER_ON_W: f64 = 3000.0;
const HOTPLATE_KEEP_BELOW_W: f64 = 1800.0;
/// A drain this big with the geyser on turns it down at once, watch or not.
const GEYSER_DRAIN_ACT_W: f64 = 300.0;
const OFF_KNOWN_HOURS: i64 = 14;
/// A press is read on the battery when its draw moves by at least this share
/// of the pressed elements' power.
const BATTERY_CHECK_SHARE: f64 = 0.5;
/// How long the AI gets to answer a drain before the app turns the geyser down itself.
const GEYSER_DRAIN_GRACE_MINUTES: i64 = 3;
const PV_HELD_BACK_MARGIN_W: f64 = 100.0;
/// The inverter cloud only reports every few minutes; a press is judged on a
/// reading taken at least this long after it.
const GEYSER_SETTLE_SECONDS: i64 = 90;
const AUTO_OFF_SETTLE_MINUTES: i64 = 10;
/// Without a verdict by the deadline the level is unknown; later readings may still settle it until the late limit.
const JUDGE_DEADLINE_MINUTES: i64 = 10;
const JUDGE_LATE_MINUTES: i64 = 40;
const JUDGE_MAX_READINGS: usize = 24;
const JUDGE_NEED_MATCHES: usize = 2;
/// The inverter cloud can hand a reading over this long after it was measured,
/// so only one that arrives later than that is sure to be newer than an event.
const READING_LAG_MINUTES: i64 = 6;
const OWN_ECHO_SECONDS: i64 = 120;
const JUDGE_MOVED_W: f64 = 150.0;
const ELEMENT_DRAW_SHARE: f64 = 0.7;
const UNKNOWN_OVERLOAD_NOTE: &str =
    "The house is near the inverter's limit and the app doesn't know which of the geyser's elements are on, so it presses nothing. Check its panel and switch an element off.";
const GEYSER_DECISION_WAIT_MINUTES: i64 = 3;
const GEYSER_TOP_UP_MINUTES: i64 = 30;
/// Once hot, the geyser is heated once more on spare sun in the last hours
/// of its window, so the tank goes into the night at the thermostat's top.
const GEYSER_REHEAT_HOURS_BEFORE_END: i64 = 3;
const NIGHT_READY_HOUR: u32 = 6;
const NIGHT_READY_MINUTE: u32 = 30;
const NIGHT_HEAT_CAP_HOUR: u32 = 8;
const NIGHT_HEAT_MIN_H: f64 = 1.5;
const NIGHT_HEAT_MAX_H: f64 = 4.0;
/// "Sun up" is the panels' average over this long, not one reading.
const SUN_UP_WINDOW_MINUTES: i64 = 30;
const SUN_UP_MIN_READINGS: usize = 3;
/// On a cloudy morning the family is asked from this time, an hour apart, up
/// to this many times; from the start hour the geyser goes on unasked.
const CLOUDY_FIRST_ASK: (u32, u32) = (9, 30);
const CLOUDY_ASK_GAP_MINUTES: i64 = 60;
const CLOUDY_MAX_ASKS: u32 = 3;
const RAINY_BURST_HOURS: [u32; 3] = [12, 15, 17];
const BURST_WINDOW_MINUTES: i64 = 60;
const UNSURE_SAFETY_NOTE: &str =
    "The geyser should go off now to protect the inverter or the battery, but the app can't tell what it is doing, so it presses nothing: switch it off on the panel.";
const HOLD_HEAT_MINUTES: i64 = 15;
const NIGHT_RUN_TRAIL_MINUTES: i64 = 5;
const RUN_OFF_PRESSES: u8 = 3;
const RUN_GIVE_UP_MINUTES: i64 = 30;
const RUN_PAST_SUNSET_MINUTES: i64 = 15;
const LEVEL_DOWN_AFTER_MINUTES: i64 = 10;
const OFF_BEFORE_SUNSET_MINUTES: i64 = 30;
const HOT_AT_NIGHT_OFF_MINUTES: i64 = 30;
const HOLD_REPLACES_BURST_MINUTES: i64 = 60;
const HOLD_START_MINUTES: i64 = 10;
const HOLD_CHECK_MINUTES: i64 = 3;
const CLOUDY_QUESTION: &str = "Cloudy today: do you need the geyser?";
const GEYSER_REHEAT_LAST_MINUTES: i64 = 30;
const GEYSER_REHEAT_AFTER_HOT_MINUTES: i64 = 60;
const UNPLACED_MINUTES: i64 = 60;
const STRANGER_MINUTES: i64 = 10;
const BOOST_HOT_SKIP_HOURS: i64 = 3;
const OTHER_MAX_MINUTES: i64 = 120;
const OTHER_LONG_FACTOR: f64 = 2.0;
const OTHER_LONG_MARGIN_MINUTES: f64 = 5.0;
const BATTERY_IDLE_W: f64 = 30.0;
const HEARD_SAME_PRESS_SECONDS: i64 = 5;
const HOTPLATE_MAX_W: f64 = 2200.0;
const HOTPLATE_MIN_W: f64 = 400.0;
/// The settings on the hotplate's panel, highest first.
pub(super) const HOTPLATE_SETTINGS: [f64; 9] = [2000.0, 1800.0, 1600.0, 1400.0, 1200.0, 1000.0, 800.0, 400.0, 200.0];
/// The hotplate counts as off once its share of the load stays under this.
const HOTPLATE_OFF_W: f64 = 200.0;
const HOTPLATE_OFF_MINUTES: i64 = 10;
/// After a "no", the app waits this long before asking about the hotplate again.
const HOTPLATE_ASK_GAP_MINUTES: i64 = 60;
const HOTPLATE_CONFIRM_MINUTES: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoadKind {
    Water,
    Geyser,
    Ev,
    Hotplate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LoadPhase {
    #[default]
    Off,
    Waiting,
    Ready,
    Running,
    Stop,
    Done,
    Skipped,
    Ask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SocBasis {
    Read,
    Live,
    Estimated,
    Full,
    Set,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditState {
    On,
    Off,
    Done,
    Hot,
}

/// The family setting a load's state by hand: always taken as fact.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LoadEdit {
    pub load: LoadKind,
    pub state: EditState,
    #[serde(default)]
    pub watts: Option<f64>,
    #[serde(default)]
    pub kwh: Option<f64>,
    #[serde(default)]
    pub soc: Option<f64>,
}

/// An appliance the family named once (a kettle, an iron): the app knows it
/// by the size of its jump, so it isn't taken for one of the loads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Appliance {
    pub name: String,
    pub watts: f64,
    #[serde(default)]
    pub minutes: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OtherRun {
    pub name: String,
    pub watts: f64,
    pub since: NaiveDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvCharge {
    Yes,
    IfSpare,
}

impl EvCharge {
    pub fn parse(text: &str) -> EvCharge {
        match text.trim().to_ascii_lowercase().as_str() {
            "yes" => EvCharge::Yes,
            _ => EvCharge::IfSpare,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadsAnswer {
    Yes,
    No,
    HotplateDone,
    GeyserOnNow,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Slot {
    pub kind: LoadKind,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub watts: f64,
    pub partial: bool,
    /// More than the spare sun: the grid tops it up in Solar mode.
    pub topped_up: bool,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct LoadRow {
    pub phase: LoadPhase,
    pub note: Option<String>,
    pub watts: Option<f64>,
    pub from: Option<NaiveDateTime>,
    pub until: Option<NaiveDateTime>,
    pub running_w: Option<f64>,
    pub running_since: Option<NaiveDateTime>,
    pub last_reminded_at: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Refusal {
    pub text: String,
    pub at: NaiveDateTime,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct GeyserStatus {
    #[serde(flatten)]
    pub row: LoadRow,
    pub delivered_kwh: f64,
    pub need_kwh: f64,
    pub heated_at: Option<NaiveDateTime>,
    pub auto: bool,
    pub check: Option<GeyserCheck>,
    pub watch_until: Option<NaiveDateTime>,
    pub elements: Option<GeyserElements>,
    /// When the cloudy-morning question was last put to the family and is still open.
    pub asking_since: Option<NaiveDateTime>,
    /// No sun today: the geyser heats in short bursts on the grid, and "Not today" skips them.
    pub rainy_plan: bool,
    pub now: GeyserNow,
    pub held_off_until: Option<NaiveDateTime>,
    pub needs_answer: bool,
    pub last_refusal: Option<Refusal>,
    pub run_until: Option<NaiveDateTime>,
    #[serde(skip)]
    pub refuse_on: Option<String>,
    #[serde(skip)]
    pub refuse_off: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Checking,
    Confirmed,
    NotConfirmed,
}

/// The last thing the ESP32 was asked to do and whether the load showed it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GeyserCheck {
    pub action: String,
    pub sent_at: NaiveDateTime,
    pub state: CheckState,
    pub checked_at: Option<NaiveDateTime>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct EvStatus {
    #[serde(flatten)]
    pub row: LoadRow,
    pub soc: Option<f64>,
    pub soc_at: Option<NaiveDateTime>,
    pub soc_basis: Option<SocBasis>,
    pub hours_to_full: Option<f64>,
    pub decision: Option<EvCharge>,
    pub decision_reason: Option<String>,
    pub decision_model: Option<String>,
    pub reading: bool,
    pub read_error: Option<String>,
    /// What the last two live reads say: charging or not.
    pub charge_check: Option<String>,
    /// The family's rule for today: charge or not, and why.
    pub charge_today: Option<bool>,
    pub charge_rule: Option<String>,
    /// Today's automatic live read, or that it couldn't reach the scooter.
    pub checked_at: Option<NaiveDateTime>,
    pub check_failed: bool,
}

/// One hour of today's sun for the spare-sun chart: what the panels should
/// give, what the house itself takes, and what the loads on now take.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SunHour {
    pub at: NaiveDateTime,
    pub sun_w: f64,
    pub house_w: f64,
    pub loads_w: f64,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct HotplateStatus {
    #[serde(flatten)]
    pub row: LoadRow,
    pub cooking_day: bool,
    pub asking_w: Option<f64>,
    pub asking_since: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct LoadsStatus {
    pub geyser: GeyserStatus,
    /// Appliances on now that aren't one of the loads.
    pub others: Vec<OtherRun>,
    /// Load nothing the app knows explains.
    pub unknown_w: f64,
    pub appliances: Vec<Appliance>,
    pub ev: EvStatus,
    pub hotplate: HotplateStatus,
    /// The water tank's row when the AI plans it.
    pub water: LoadRow,
    /// Why the geyser heats ahead of the hotplate today, if it does.
    pub geyser_first: Option<String>,
    pub question: Option<LoadsQuestion>,
    pub ai: AiStatus,
    pub water_running_since: Option<NaiveDateTime>,
    pub spare_kwh: Option<f64>,
    pub sunset_target_soc: Option<f64>,
    pub projected_sunset_soc: Option<f64>,
    pub full_by: Option<NaiveDateTime>,
    pub pv_ratio: Option<f64>,
    pub plan: Vec<Slot>,
    pub sun_hours: Vec<SunHour>,
    /// The motor ran and stopped: is the tank filled?
    pub tank_question: Option<NaiveDateTime>,
    /// A load on now takes more than the sun and the battery can't lend it:
    /// Solar mode, so the grid tops it up.
    pub grid_now: bool,
    pub grid_kwh: Option<f64>,
    /// Why the geyser runs today whatever the sun, when it does.
    pub geyser_required: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EvReading {
    pub soc: f64,
    pub at: NaiveDateTime,
    pub live: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvDecision {
    pub charge: EvCharge,
    pub reason: String,
    pub model: Option<String>,
    pub at: NaiveDateTime,
    pub soc: f64,
    pub recheck_at: NaiveDateTime,
}

/// The live battery's draw (discharge positive) just before a night press and
/// shortly after it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BatteryCheck {
    pub before_w: f64,
    pub after_w: f64,
}

/// How a press went: answered, sent but never answered (it may have gone
/// out, so the load decides), or never reached the ESP32.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    Pressed,
    Unsure,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum GeyserIntent {
    On(f64),
    Off,
}

pub fn smart_load_changed(geyser: &mut GeyserStatus, on: bool) {
    if on {
        geyser.refuse_on = Some(belief::REFUSE_SMART_LOAD.into());
    } else if geyser.refuse_on.as_deref() == Some(belief::REFUSE_SMART_LOAD) {
        geyser.refuse_on = None;
    }
}

/// What the family asked for on the card: a level, or one element's button.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GeyserRequest {
    For { watts: f64, minutes: u32 },
    Switch(GeyserIntent),
    Toggle(Button),
}

/// The element buttons are toggles, one per heating element; the geyser stays powered on.
#[derive(Debug, Clone, PartialEq)]
pub struct GeyserCommand {
    pub intent: GeyserIntent,
    /// Pressed in this order.
    pub buttons: Vec<Button>,
}

pub struct LoadsInput<'a> {
    pub now: NaiveDateTime,
    pub daytime: bool,
    pub sunset: NaiveDateTime,
    pub soc: Option<f64>,
    pub rated_ah: f64,
    pub volts: f64,
    pub max_charge_a: Option<f64>,
    pub charge_a: Option<f64>,
    /// Signed battery power: positive charging, negative draining.
    pub battery_w: Option<f64>,
    pub pv_w: Option<f64>,
    pub load_w: Option<f64>,
    pub forecast: Option<&'a Forecast>,
    pub pv_ratio: f64,
    /// Today's expected panel output, already pulled towards the last
    /// readings; empty falls back to the plain forecast.
    pub pv_curve: &'a [PvPoint],
    pub sky_factor: Option<f64>,
    pub typical_load: &'a dyn Fn(u32) -> Option<f64>,
    pub tonight_needs_soc: Option<f64>,
    pub config: &'a AutomationConfig,
    pub water_pending: bool,
    pub geyser_done_on: Option<NaiveDate>,
    /// The family said "Not today": no geyser heating that day, day or night.
    pub geyser_skip_on: Option<NaiveDate>,
    pub geyser_asks: Option<GeyserAsks>,
    pub ev_skip_on: Option<NaiveDate>,
    pub hotplate_on: Option<NaiveDate>,
    pub hotplate_skip_on: Option<NaiveDate>,
    /// The day the scooter's daily live read was last done.
    pub ev_checked_on: Option<NaiveDate>,
    pub answer: Option<LoadsAnswer>,
    pub edits: &'a [LoadEdit],
    pub ai_available: bool,
    /// The last readings, oldest first, for the AI to read the load's history.
    pub recent: &'a [Sample],
    pub ev_reading: Option<EvReading>,
    pub ev_reader_busy: bool,
    pub remote_ready: bool,
    /// The ESP32 answers, so a run the family started can be ended even when nothing else may press.
    pub end_ready: bool,
    /// The family asked the ESP32 to switch the geyser on at a level, or off.
    pub geyser_request: Option<GeyserRequest>,
    /// When the ESP32 last heard the family's own remote.
    pub geyser_heard_at: Option<NaiveDateTime>,
    /// Which button that was, when the ESP32 could tell.
    pub geyser_heard_button: Option<Button>,
    pub appliances: &'a [Appliance],
    /// Names the family gave the load that's on now.
    pub namings: &'a [String],
    pub grid_on: Option<bool>,
    pub solar_mode: bool,
    pub no_battery: bool,
    pub press_on_load: bool,
    pub automatic: bool,
    pub topups: TopUpInput,
    /// The ESP32 reported that its auto-off timer ran out, and the app hasn't handled that yet.
    pub auto_off: Option<lease::Fired>,
    pub smart_load_on: bool,
    pub resume: bool,
    pub boost: GeyserBoost,
    pub history: &'a [Sample],
}

/// What a yes/no answer to a question is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskAbout {
    /// The AI's question, or whether a new load is the hotplate.
    Loads,
    /// Whether the tank is full now that the motor has stopped.
    Tank,
    /// The cloudy-morning geyser question: "On now" or "Not today".
    Geyser,
}

impl AskAbout {
    pub fn buttons(self) -> (&'static str, &'static str) {
        match self {
            AskAbout::Geyser => ("On now", "Not today"),
            _ => ("Yes", "No"),
        }
    }
}

/// A question the family can answer from the notification itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub title: &'static str,
    pub body: String,
    pub about: AskAbout,
}

/// A message for the family and how much it matters: only chores, questions
/// and failures raise a system notification, the rest stays in the app.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub title: &'static str,
    pub body: String,
    pub importance: Importance,
}

impl Notice {
    pub fn info(title: &'static str, body: String) -> Notice {
        Notice { title, body, importance: Importance::Info }
    }

    pub fn action(title: &'static str, body: String) -> Notice {
        Notice { title, body, importance: Importance::Action }
    }

    pub fn alert(title: &'static str, body: String) -> Notice {
        Notice { title, body, importance: Importance::Alert }
    }
}

#[derive(Debug, Default)]
pub struct LoadsStep {
    pub refused: Option<String>,
    pub accepted: bool,
    pub status: LoadsStatus,
    pub notify: Vec<Notice>,
    pub asks: Vec<Ask>,
    pub geyser_command: Option<GeyserCommand>,
    /// Some(power_cycle) asks for a scooter read.
    pub ev_read: Option<bool>,
    pub ai_request: Option<(LoadsAiInput, Checker)>,
    /// The hotplate is on today: the day counts as a cooking day.
    pub hotplate_cooked: bool,
    /// Today's daily scooter read is done: the runner saves the day.
    pub ev_checked: bool,
    /// Appliances learned or updated this step: the runner saves them.
    pub learned: Vec<Appliance>,
    pub next_at: Option<NaiveDateTime>,
    /// One line for the loads log: what the app saw, believed and did.
    pub log: Option<serde_json::Value>,
}

pub fn geyser_levels(config: &AutomationConfig) -> Vec<f64> {
    let (low, high) = (config.geyser_low_watts, config.geyser_high_watts);
    let mut levels = vec![low + high, high.max(low), high.min(low)];
    levels.dedup_by(|a, b| (*a - *b).abs() < 1.0);
    levels
}

pub fn ev_rate_pct_per_hour(config: &AutomationConfig) -> f64 {
    config.ev_charger_watts * CHARGER_EFFICIENCY / (config.ev_battery_kwh * 1000.0) * 100.0
}

pub fn ev_need_wh(soc: f64, config: &AutomationConfig) -> f64 {
    (100.0 - soc).max(0.0) / 100.0 * config.ev_battery_kwh * 1000.0 / CHARGER_EFFICIENCY
}

fn clock_time(at: NaiveDateTime) -> String {
    at.format("%-I:%M %p").to_string()
}

fn duration_text(hours: f64) -> String {
    let minutes = (hours * 60.0).round().max(0.0) as i64;
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

fn at_hour(date: NaiveDate, hour: u32) -> NaiveDateTime {
    date.and_hms_opt(hour.min(23), 0, 0).unwrap_or_else(|| date.and_time(chrono::NaiveTime::MIN))
}

/// How the panels compare with their nameplate under the forecast's
/// radiation, learned from the last days. A full battery holds the panels
/// down, so only samples where it was still charging count; one charging at
/// its limit counts too, as a floor on what the panels could give.
/// How much of the forecast the panels really give. Only readings where the
/// panels ran free count as the measure: while the battery charges at the
/// inverter's current limit, or is full, the panels are held back, so those
/// readings only say the sun gave at least that much.
pub fn pv_ratio(samples: &[Sample], forecast: &Forecast, pv_array_watts: f64, since: NaiveDateTime) -> Option<f64> {
    if pv_array_watts <= 0.0 {
        return None;
    }
    let recent: Vec<&Sample> = samples.iter().filter(|s| s.at >= since).collect();
    let cap = recent.iter().filter_map(|s| s.battery_a).fold(0.0, f64::max);
    let capped = |s: &Sample| cap >= CHARGE_CAP_MIN_A && s.battery_a.is_some_and(|amps| amps >= cap * CHARGE_CAP_SHARE);
    let ratio = |s: &Sample| {
        let pv = s.pv_w.filter(|pv| *pv >= 300.0)?;
        let radiation = forecast.radiation_during(s.at).filter(|r| *r >= RATIO_MIN_RADIATION)?;
        Some(pv / (radiation * pv_array_watts / 1000.0))
    };
    let free: Vec<f64> = recent
        .iter()
        .filter(|s| {
            s.source == CLOUD_SOURCE_DRAW
                || s.soc.map_or(s.source == CLOUD_SOURCE, |soc| soc < 95.0) && s.battery_a.is_some_and(|amps| amps >= 1.0) && !capped(s)
        })
        .filter_map(|s| ratio(s))
        .collect();
    let floors: Vec<f64> = recent
        .iter()
        .filter(|s| capped(s) || s.soc.is_some_and(|soc| soc >= 95.0))
        .filter_map(|s| ratio(s))
        .collect();
    let pick = |mut ratios: Vec<f64>, least: usize, percentile: f64| {
        (ratios.len() >= least).then(|| {
            ratios.sort_by(f64::total_cmp);
            ratios[((ratios.len() - 1) as f64 * percentile).round() as usize]
        })
    };
    let learned = match (pick(free, RATIO_MIN_SAMPLES, RATIO_PERCENTILE), pick(floors, RATIO_MIN_FLOORS, RATIO_FLOOR_PERCENTILE)) {
        (Some(free), Some(floor)) => free.max(floor),
        (one, other) => one.or(other)?,
    };
    Some(learned.clamp(RATIO_RANGE.0, RATIO_RANGE.1))
}

pub fn default_pv_ratio() -> f64 {
    PERFORMANCE_RATIO
}

#[derive(Debug, Clone, Copy)]
struct Step {
    start: NaiveDateTime,
    hours: f64,
    surplus_w: f64,
    pv_w: f64,
    house_w: f64,
}

impl Step {
    fn end(&self) -> NaiveDateTime {
        self.start + Duration::seconds((self.hours * 3600.0).round() as i64)
    }
}

struct Sun<'a> {
    now: NaiveDateTime,
    sunset: NaiveDateTime,
    soc: f64,
    rated_ah: f64,
    volts: f64,
    max_charge_a: Option<f64>,
    floor: f64,
    day_low: f64,
    pv_now_w: Option<f64>,
    house_now_w: Option<f64>,
    pv_at: &'a dyn Fn(NaiveDateTime) -> Option<f64>,
    house_at: &'a dyn Fn(u32) -> Option<f64>,
    spare_only: bool,
}

fn steps(sun: &Sun) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    let mut at = sun.now;
    while at < sun.sunset {
        let hour_start = at.date().and_hms_opt(at.hour(), 0, 0).unwrap_or(at);
        let boundary = hour_start + Duration::minutes((at.minute() as i64 / STEP_MINUTES + 1) * STEP_MINUTES);
        let end = boundary.min(sun.sunset);
        let first = out.is_empty();
        let pv = if first { sun.pv_now_w.or_else(|| (sun.pv_at)(at)) } else { (sun.pv_at)(at) };
        let house = if first {
            sun.house_now_w.or_else(|| (sun.house_at)(at.hour()))
        } else {
            (sun.house_at)(at.hour()).or(sun.house_now_w)
        };
        let (pv_w, house_w) = (pv.unwrap_or(0.0), house.unwrap_or(0.0));
        out.push(Step { start: at, hours: (end - at).num_seconds() as f64 / 3600.0, surplus_w: pv_w - house_w, pv_w, house_w });
        at = end;
    }
    out
}

struct Run {
    end_soc: f64,
    low_soc: f64,
    curtailed_wh: f64,
    /// When the battery last climbed back to full.
    full_at: Option<NaiveDateTime>,
}

/// The battery after a step with `net` watts to spare, and what it couldn't take.
fn charge(sun: &Sun, soc: f64, net: f64, hours: f64) -> (f64, f64) {
    let per_ah = soc_per_ah(sun.rated_ah);
    let amps = net / sun.volts;
    let taken = sun.max_charge_a.map_or(amps, |max| amps.min(max));
    let room_ah = (100.0 - soc).max(0.0) / per_ah.max(f64::EPSILON);
    let charged_ah = (taken * hours).min(room_ah);
    ((soc + charged_ah * per_ah).min(100.0), (net * hours - charged_ah * sun.volts).max(0.0))
}

fn lend(sun: &Sun, soc: f64, net: f64, hours: f64) -> f64 {
    (soc + net / sun.volts / INVERTER_EFFICIENCY * hours * soc_per_ah(sun.rated_ah)).max(0.0)
}

fn simulate(sun: &Sun, steps: &[Step], extra: &[f64]) -> Run {
    let mut soc = sun.soc;
    let mut low = soc;
    let mut curtailed_wh = 0.0;
    let mut full_at = (soc >= FULL_SOC).then_some(sun.now);
    for (step, extra) in steps.iter().zip(extra) {
        let before = soc;
        let net = step.surplus_w - extra;
        if net >= 0.0 {
            let (after, wasted) = charge(sun, soc, net, step.hours);
            curtailed_wh += wasted;
            soc = after;
        } else {
            soc = lend(sun, soc, net, step.hours);
        }
        if soc >= FULL_SOC && before < FULL_SOC {
            full_at = Some(step.end());
        }
        low = low.min(soc);
    }
    Run { end_soc: soc, low_soc: low, curtailed_wh, full_at }
}

struct Limits {
    target: f64,
    low: f64,
}

fn fits(sun: &Sun, steps: &[Step], extra: &[f64], limits: &Limits) -> bool {
    let run = simulate(sun, steps, extra);
    run.end_soc >= limits.target - 1e-6 && run.low_soc >= limits.low - 1e-6
}

struct Hybrid {
    end_soc: f64,
    full_at: Option<NaiveDateTime>,
    grid_wh: f64,
    /// The loads on now need the grid: Solar mode.
    grid_now: bool,
    grid_steps: Vec<bool>,
}

/// The family's rule when a load takes more than the sun: the battery lends
/// (SBG) only while what the sun leaves later still fills it; otherwise Solar
/// mode, so the grid tops the load up and the battery is left alone.
fn simulate_hybrid(sun: &Sun, steps: &[Step], extra: &[f64], low: f64) -> Hybrid {
    let refill = |from: usize, soc: f64| {
        steps[from..].iter().zip(&extra[from..]).fold(soc, |soc, (step, extra)| {
            let net = step.surplus_w - extra;
            if net > 0.0 { charge(sun, soc, net, step.hours).0 } else { soc }
        })
    };
    let mut soc = sun.soc;
    let mut grid_wh = 0.0;
    let mut grid_now = false;
    let mut grid_steps = vec![false; steps.len()];
    let mut full_at = (soc >= FULL_SOC).then_some(sun.now);
    for (index, (step, extra)) in steps.iter().zip(extra).enumerate() {
        let before = soc;
        let net = step.surplus_w - extra;
        if net >= 0.0 {
            soc = charge(sun, soc, net, step.hours).0;
        } else {
            let lent = lend(sun, soc, net, step.hours);
            let can_lend = *extra <= 0.0 || (lent >= low - 1e-6 && refill(index + 1, lent) >= FULL_SOC - 1e-6);
            if can_lend {
                soc = lent;
            } else {
                grid_wh += -net * step.hours;
                grid_now |= index == 0;
                grid_steps[index] = true;
            }
        }
        if soc >= FULL_SOC && before < FULL_SOC {
            full_at = Some(step.end());
        }
    }
    Hybrid { end_soc: soc, full_at, grid_wh, grid_now, grid_steps }
}

#[derive(Debug, Clone)]
pub struct Need {
    pub kind: LoadKind,
    pub levels: Vec<f64>,
    pub need_wh: f64,
    pub from: NaiveDateTime,
    pub until: NaiveDateTime,
    pub running_w: Option<f64>,
    pub partial: bool,
    /// A session of this many hours at whichever level fits, instead of a
    /// fixed amount of energy.
    pub session_h: Option<f64>,
    /// Runs today whatever the sun: the grid tops up what it can't carry.
    pub required: bool,
}

struct Candidate {
    start: usize,
    end: usize,
    watts: f64,
    need_wh: f64,
    delivered_wh: f64,
    battery_wh: f64,
}

fn better(a: &Candidate, b: &Candidate) -> bool {
    let tolerance = 1.0;
    if (a.delivered_wh - b.delivered_wh).abs() > tolerance {
        return a.delivered_wh > b.delivered_wh;
    }
    if a.start != b.start {
        return a.start < b.start;
    }
    if (a.battery_wh - b.battery_wh).abs() > tolerance {
        return a.battery_wh < b.battery_wh;
    }
    a.watts > b.watts
}

/// The best contiguous run for one load: as much of its need as fits, as early
/// as it can start, the battery still as full by sunset as the sun alone
/// would leave it.
fn place(sun: &Sun, steps: &[Step], extra: &mut [f64], limits: &Limits, need: &Need) -> Option<Slot> {
    if need.need_wh <= 0.0 || need.levels.is_empty() {
        return None;
    }
    let inside = |i: usize| steps[i].start < need.until && steps[i].end() > need.from;
    let starts: Vec<usize> = match need.running_w {
        Some(_) => (0..steps.len().min(1)).filter(|i| inside(*i)).collect(),
        None => (0..steps.len()).filter(|i| inside(*i)).collect(),
    };
    let levels: Vec<f64> = match need.running_w {
        Some(running) => need.levels.iter().copied().filter(|w| *w <= running + 1.0).collect(),
        None => need.levels.clone(),
    };
    let min_hours = MIN_RUN_MINUTES as f64 / 60.0;
    let mut best: Option<Candidate> = None;
    let mut trial = extra.to_vec();
    for &start in &starts {
        for &watts in &levels {
            let need_wh = need.session_h.map_or(need.need_wh, |hours| watts * hours);
            let mut energy = 0.0;
            let mut hours = 0.0;
            let mut battery_wh = 0.0;
            let mut end = start;
            while end < steps.len() && inside(end) {
                let step = steps[end];
                energy += watts * step.hours;
                hours += step.hours;
                battery_wh += (watts - (step.surplus_w - extra[end]).max(0.0)).max(0.0) * step.hours;
                let full = energy >= need_wh - 1.0;
                let long_enough = hours >= min_hours - 1e-6 || need.running_w.is_some();
                if full || (need.partial && long_enough) {
                    for i in start..=end {
                        trial[i] = extra[i] + watts;
                    }
                    let candidate = Candidate { start, end, watts, need_wh, delivered_wh: energy.min(need_wh), battery_wh };
                    let allowed = if sun.spare_only {
                        (start..=end).all(|i| steps[i].surplus_w - extra[i] >= watts - 1e-6)
                    } else {
                        fits(sun, steps, &trial, limits)
                    };
                    if allowed && best.as_ref().is_none_or(|b| better(&candidate, b)) {
                        best = Some(candidate);
                    }
                    trial[start..=end].copy_from_slice(&extra[start..=end]);
                }
                if full {
                    break;
                }
                end += 1;
            }
        }
    }
    let best = match best {
        Some(best) if !need.required || sun.spare_only || best.delivered_wh >= best.need_wh - 1.0 => best,
        _ if need.required && !sun.spare_only => return place_topped_up(sun, steps, extra, limits, need),
        _ => return None,
    };
    for value in &mut extra[best.start..=best.end] {
        *value += best.watts;
    }
    Some(Slot {
        kind: need.kind,
        start: steps[best.start].start,
        end: steps[best.end].end(),
        watts: best.watts,
        partial: best.delivered_wh < best.need_wh - 1.0,
        topped_up: false,
    })
}

/// A load that runs today whatever the sun: its whole need where it takes the
/// least from the grid, earliest on a tie.
fn place_topped_up(sun: &Sun, steps: &[Step], extra: &mut [f64], limits: &Limits, need: &Need) -> Option<Slot> {
    let inside = |i: usize| steps[i].start < need.until && steps[i].end() > need.from;
    let starts: Vec<usize> = match need.running_w {
        Some(_) => (0..steps.len().min(1)).filter(|i| inside(*i)).collect(),
        None => (0..steps.len()).filter(|i| inside(*i)).collect(),
    };
    let levels: Vec<f64> = match need.running_w {
        Some(running) => need.levels.iter().copied().filter(|w| *w <= running + 1.0).collect(),
        None => need.levels.clone(),
    };
    let mut best: Option<(usize, usize, f64, f64, f64)> = None;
    let mut trial = extra.to_vec();
    for &start in &starts {
        for &watts in &levels {
            let mut energy = 0.0;
            let mut end = start;
            while end + 1 < steps.len() && inside(end + 1) && energy + watts * steps[end].hours < need.need_wh - 1.0 {
                energy += watts * steps[end].hours;
                end += 1;
            }
            energy += watts * steps[end].hours;
            let delivered = energy.min(need.need_wh);
            for i in start..=end {
                trial[i] = extra[i] + watts;
            }
            let grid_wh = simulate_hybrid(sun, steps, &trial, limits.low).grid_wh;
            trial[start..=end].copy_from_slice(&extra[start..=end]);
            let better = best.is_none_or(|(b_start, _, _, b_delivered, b_grid)| {
                if (delivered - b_delivered).abs() > 1.0 {
                    delivered > b_delivered
                } else if (grid_wh - b_grid).abs() > 1.0 {
                    grid_wh < b_grid
                } else {
                    start < b_start
                }
            });
            if better {
                best = Some((start, end, watts, delivered, grid_wh));
            }
        }
    }
    let (start, end, watts, delivered, grid_wh) = best?;
    for value in &mut extra[start..=end] {
        *value += watts;
    }
    Some(Slot {
        kind: need.kind,
        start: steps[start].start,
        end: steps[end].end(),
        watts,
        partial: delivered < need.need_wh - 1.0,
        topped_up: grid_wh > 1.0,
    })
}

struct Plan {
    slots: Vec<Slot>,
    sun_only_soc: f64,
    end_soc: f64,
    full_at: Option<NaiveDateTime>,
    spare_wh: f64,
    spare_before_ev_wh: f64,
    grid_wh: f64,
    grid_now: bool,
}

fn plan_on_spare_sun(sun: &Sun, needs: &[Need]) -> Option<Plan> {
    let steps = steps(sun);
    if steps.is_empty() {
        return None;
    }
    let limits = Limits { target: 0.0, low: 0.0 };
    let spare = |extra: &[f64]| steps.iter().zip(extra).map(|(step, extra)| (step.surplus_w - extra).max(0.0) * step.hours).sum::<f64>();
    let mut extra = vec![0.0; steps.len()];
    let mut slots = Vec::new();
    let mut spare_before_ev_wh = None;
    for need in needs {
        if need.kind == LoadKind::Ev && need.need_wh > 0.0 && spare_before_ev_wh.is_none() {
            spare_before_ev_wh = Some(spare(&extra));
        }
        if let Some(slot) = place(sun, &steps, &mut extra, &limits, need) {
            slots.push(slot);
        }
    }
    Some(Plan {
        slots,
        sun_only_soc: 0.0,
        end_soc: 0.0,
        full_at: None,
        spare_wh: spare(&extra),
        spare_before_ev_wh: spare_before_ev_wh.unwrap_or_else(|| spare(&extra)),
        grid_wh: 0.0,
        grid_now: false,
    })
}

fn plan(sun: &Sun, needs: &[Need]) -> Option<Plan> {
    if sun.spare_only {
        return plan_on_spare_sun(sun, needs);
    }
    if sun.volts <= 0.0 || sun.rated_ah <= 0.0 {
        return None;
    }
    let steps = steps(sun);
    if steps.is_empty() {
        return None;
    }
    let mut extra = vec![0.0; steps.len()];
    let baseline = simulate(sun, &steps, &extra);
    let low = sun.day_low.max(sun.floor + FLOOR_MARGIN_SOC).min(baseline.low_soc);
    let limits = Limits { target: baseline.end_soc, low };
    let cap_wh = sun.rated_ah * sun.volts;
    let spare = |extra: &[f64]| {
        let run = simulate(sun, &steps, extra);
        (run.curtailed_wh + (run.end_soc - limits.target) / 100.0 * cap_wh).max(0.0)
    };
    let mut slots = Vec::new();
    let mut spare_before_ev_wh = None;
    for need in needs {
        if need.kind == LoadKind::Ev && need.need_wh > 0.0 && spare_before_ev_wh.is_none() {
            spare_before_ev_wh = Some(spare(&extra));
        }
        if let Some(slot) = place(sun, &steps, &mut extra, &limits, need) {
            slots.push(slot);
        }
    }
    let run = simulate(sun, &steps, &extra);
    let hybrid = simulate_hybrid(sun, &steps, &extra, low);
    let topped_up = slots.iter().any(|slot| slot.topped_up);
    Some(Plan {
        sun_only_soc: baseline.end_soc,
        end_soc: if topped_up { hybrid.end_soc } else { run.end_soc },
        full_at: if topped_up { hybrid.full_at } else { run.full_at },
        spare_wh: spare(&extra),
        spare_before_ev_wh: spare_before_ev_wh.unwrap_or_else(|| spare(&extra)),
        grid_wh: hybrid.grid_wh,
        grid_now: hybrid.grid_now,
        slots,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Running {
    pub watts: f64,
    pub since: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Started(LoadKind, f64),
    Stopped(LoadKind, f64),
    Level(LoadKind, f64, f64),
    Lost(LoadKind),
}

impl Change {
    /// The change in the house load this stands for.
    fn step(&self) -> f64 {
        match *self {
            Change::Started(_, watts) => watts,
            Change::Stopped(_, watts) => -watts,
            Change::Level(_, from, to) => to - from,
            Change::Lost(_) => 0.0,
        }
    }

    fn kind(&self) -> LoadKind {
        match self {
            Change::Started(kind, _) | Change::Stopped(kind, _) | Change::Level(kind, _, _) | Change::Lost(kind) => *kind,
        }
    }
}

/// A step in the house load that no load the app asked for explains, set
/// aside while it may be the hotplate.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub delta: f64,
    pub before_w: f64,
    pub change: Option<Change>,
}

/// Works out which load switched on or off from steps in the house load.
#[derive(Debug, Default, Clone)]
pub struct Detector {
    last: Option<(NaiveDateTime, f64)>,
    running: BTreeMap<LoadKind, Running>,
    /// A load that only stops on its own rarely (the ESP32 geyser between
    /// presses): a drop goes to another running load when it could be one.
    sticky: Option<LoadKind>,
    keep: Option<LoadKind>,
    /// A rise no load explained (a kettle, an iron): the drop that matches it
    /// is that appliance going off, not one of the loads.
    unplaced: Option<(NaiveDateTime, f64)>,
}

fn tolerance(step: f64) -> f64 {
    (step.abs() * 0.2).max(150.0)
}

impl Detector {
    pub fn running(&self, kind: LoadKind) -> Option<&Running> {
        self.running.get(&kind)
    }

    fn running_w(&self) -> f64 {
        self.running.values().map(|r| r.watts).sum()
    }

    pub fn observe(&mut self, now: NaiveDateTime, load_w: f64, options: &[(LoadKind, Vec<f64>)], expected: &[LoadKind]) -> Vec<Change> {
        self.observe_holding(now, load_w, options, expected, |_| false).0
    }

    /// Like `observe`, but a step the app didn't ask for is handed back
    /// instead of applied whenever `hold` says so.
    pub fn observe_holding(
        &mut self,
        now: NaiveDateTime,
        load_w: f64,
        options: &[(LoadKind, Vec<f64>)],
        expected: &[LoadKind],
        hold: impl Fn(f64) -> bool,
    ) -> (Vec<Change>, Option<Held>) {
        self.running.retain(|kind, _| options.iter().any(|(option, _)| option == kind));
        let previous = self.last.replace((now, load_w));
        let mut changes = Vec::new();
        let mut held = None;
        if let Some((at, before)) = previous {
            let delta = load_w - before;
            if now - at <= Duration::minutes(MAX_GAP_MINUTES) && delta.abs() >= MIN_STEP_W {
                let change = self.best_match(delta, options, expected);
                let asked = change.as_ref().is_some_and(|change| expected.contains(&change.kind()));
                let unplaced = self
                    .unplaced
                    .filter(|(since, rise)| delta < 0.0 && now - *since <= Duration::minutes(UNPLACED_MINUTES) && (delta + rise).abs() <= tolerance(*rise))
                    .filter(|(_, rise)| change.as_ref().is_none_or(|change| (delta + rise).abs() <= (delta - change.step()).abs()));
                if unplaced.is_some() {
                    self.unplaced = None;
                } else if !asked && hold(delta) {
                    held = Some(Held { delta, before_w: before, change });
                } else if let Some(change) = change {
                    self.apply(&change, now);
                    changes.push(change);
                } else if delta > 0.0 {
                    self.unplaced = Some((now, delta));
                }
            }
        }
        let kept = self.keep;
        while self.running.iter().filter(|(kind, _)| Some(**kind) != kept).map(|(_, r)| r.watts).sum::<f64>() > load_w + LOST_MARGIN_W {
            let Some(kind) = self.running.iter().filter(|(kind, _)| Some(**kind) != kept).max_by_key(|(_, r)| r.since).map(|(kind, _)| *kind) else {
                break;
            };
            let from = self.running[&kind].watts;
            let room = load_w - (self.running_w() - from);
            let lower = options
                .iter()
                .filter(|(option, _)| *option == kind)
                .flat_map(|(_, levels)| levels.iter().copied())
                .filter(|level| *level < from - 1.0 && *level <= room)
                .max_by(f64::total_cmp);
            let change = match lower {
                Some(to) => Change::Level(kind, from, to),
                None => Change::Lost(kind),
            };
            self.apply(&change, now);
            changes.push(change);
        }
        (changes, held)
    }

    fn best_match(&self, delta: f64, options: &[(LoadKind, Vec<f64>)], expected: &[LoadKind]) -> Option<Change> {
        let mut candidates: Vec<(Change, f64)> = Vec::new();
        for (kind, levels) in options {
            match self.running.get(kind) {
                Some(running) => {
                    candidates.push((Change::Stopped(*kind, running.watts), -running.watts));
                    for level in levels.iter().filter(|level| (*level - running.watts).abs() > 1.0) {
                        candidates.push((Change::Level(*kind, running.watts, *level), level - running.watts));
                    }
                }
                None => candidates.extend(levels.iter().map(|level| (Change::Started(*kind, *level), *level))),
            }
        }
        let best = candidates
            .into_iter()
            .filter(|(_, step)| step.signum() == delta.signum() && (delta - step).abs() <= tolerance(*step))
            .map(|(change, step)| {
                let bonus = if expected.contains(&change.kind()) { EXPECTED_BONUS_W } else { 0.0 };
                ((delta - step).abs() - bonus, change)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, change)| change);
        match best {
            Some(Change::Stopped(kind, _)) if Some(kind) == self.sticky => self
                .running
                .iter()
                .filter(|(other, running)| **other != kind && (delta + running.watts).abs() <= running.watts * STICKY_SHARE)
                .min_by(|a, b| (delta + a.1.watts).abs().total_cmp(&(delta + b.1.watts).abs()))
                .map(|(other, running)| Change::Stopped(*other, running.watts))
                .or(best),
            _ => best,
        }
    }

    fn apply(&mut self, change: &Change, now: NaiveDateTime) {
        match *change {
            Change::Started(kind, watts) => {
                self.running.insert(kind, Running { watts, since: now });
            }
            Change::Stopped(kind, _) | Change::Lost(kind) => {
                self.running.remove(&kind);
            }
            Change::Level(kind, _, to) => {
                if let Some(running) = self.running.get_mut(&kind) {
                    running.watts = to;
                }
            }
        }
    }
}

#[derive(Debug, Default)]
struct RowMemory {
    phase: LoadPhase,
    ready_at: Option<NaiveDateTime>,
    last_reminded_at: Option<NaiveDateTime>,
    stop_since: Option<NaiveDateTime>,
    last_stop_at: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct EvSoc {
    soc: f64,
    at: NaiveDateTime,
    basis: SocBasis,
}

#[derive(Debug, Default)]
struct EvMemory {
    soc: Option<EvSoc>,
    last_reading_at: Option<NaiveDateTime>,
    last_passive_soc: Option<f64>,
    last_read_request: Option<NaiveDateTime>,
    last_live_request: Option<NaiveDateTime>,
    decision: Option<EvDecision>,
    last_live: Option<(f64, NaiveDateTime)>,
    charge_check: Option<String>,
    check: EvCheck,
    finishing_on: Option<NaiveDate>,
}

/// Today's automatic live read: how many tries, and when the last one was.
#[derive(Debug, Default)]
struct EvCheck {
    day: Option<NaiveDate>,
    attempts: u32,
    last_at: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, PartialEq)]
enum EvToday {
    Needed(String),
    NotNeeded(String),
}

/// Two live reads of the scooter's own %, the only sure sign of charging.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ChargeSeen {
    from: f64,
    /// When the earlier live read was; None when it's the app's last figure,
    /// which can only show a rise, not its absence.
    from_at: Option<NaiveDateTime>,
    to: f64,
    at: NaiveDateTime,
}

#[derive(Debug, Clone)]
struct HotplateAsk {
    at: NaiveDateTime,
    base_w: f64,
    step_w: f64,
    change: Option<Change>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct HotplateRun {
    since: NaiveDateTime,
    /// The house load just before cooking started.
    base_w: f64,
    /// When the app started to believe it, and whether the family said so.
    believed_at: NaiveDateTime,
    confirmed: bool,
}

impl HotplateRun {
    /// A cooking day is only recorded once the family says yes or the belief
    /// has held through a few checks, never on one guess.
    fn counts(&self, now: NaiveDateTime) -> bool {
        self.confirmed || now - self.believed_at >= Duration::minutes(HOTPLATE_CONFIRM_MINUTES)
    }
}

#[derive(Debug, Default)]
struct HotplateMemory {
    pick: Option<(f64, f64)>,
    asking: Option<HotplateAsk>,
    running: Option<HotplateRun>,
    quiet_since: Option<NaiveDateTime>,
    declined_at: Option<NaiveDateTime>,
    weak_notified: bool,
}

#[derive(Debug, Default)]
struct GeyserControl {
    pending: Option<(GeyserIntent, NaiveDateTime, u8)>,
    last_sent_at: Option<NaiveDateTime>,
    failed_on: Option<NaiveDate>,
    check: Option<GeyserCheck>,
    /// Elements left selected when the thermostat cut the geyser out; the
    /// app switches them off so it doesn't heat again on its own.
    idle_elements: Option<(bool, bool)>,
    watch: Option<GeyserWatch>,
    /// When a run the family switched on with an end is due off; kept until its elements are off.
    run_end: Option<NaiveDateTime>,
    run_minutes: i64,
    run_day: bool,
    run_presses: u8,
    reading_at: Option<NaiveDateTime>,
    last_load_w: Option<f64>,
    prev_load_w: Option<f64>,
    /// Load beyond the usual house, the motor, the scooter and the geyser
    /// itself. The hotplate's own estimate isn't trusted here: it takes up
    /// whatever is left, so a geyser on it hasn't seen would hide inside it.
    unknown_w: f64,
    /// The live battery has been draining with the geyser on since then.
    drain_since: Option<NaiveDateTime>,
    drain_w: f64,
    import_since: Option<NaiveDateTime>,
    /// What the geyser may draw now without overloading the inverter.
    room_w: f64,
    /// The geyser must come down now for the inverter's sake: no waiting.
    urgent: bool,
    stepped_down_at: Option<NaiveDateTime>,
    readings_seen: u32,
    first_reading_at: Option<NaiveDateTime>,
    /// The family said the load the app couldn't place isn't the hotplate.
    not_hotplate: Option<(NaiveDateTime, f64)>,
    /// After pressing an idle geyser's elements off: the load then and the
    /// level it ran at. A drop of that size next means it was still heating.
    idle_check: Option<(f64, f64)>,
    asked_unknown_at: Option<NaiveDateTime>,
    /// The evening reheat: when the app switched the hot geyser back on, and
    /// when it ended (the thermostat cut out again, or nothing drew).
    reheat_since: Option<NaiveDateTime>,
    reheated_at: Option<NaiveDateTime>,
    /// The load and the buttons when the app last pressed to switch it on.
    on_sent: Option<(f64, Vec<Button>)>,
    /// When the app last pressed off elements left on for the night, or told
    /// the family it couldn't.
    night_off_at: Option<NaiveDate>,
    night_warned_at: Option<NaiveDate>,
    /// The last press switched off elements that weren't drawing, so the load
    /// can only show it went wrong (a rise), never that it worked.
    idle_off: bool,
    /// The panels' readings over the last half hour, for "sun up".
    sun_window: Vec<(NaiveDateTime, f64)>,
    /// How often the cloudy-morning question went out today, and when last.
    cloudy_asks: u32,
    cloudy_asked_at: Option<NaiveDateTime>,
    /// The family answered "On now" to the cloudy-morning question.
    on_now: bool,
    /// The morning a night heat is for, and the morning it finished.
    night_for: Option<NaiveDate>,
    night_done: Option<NaiveDate>,
    /// On presses today the load didn't show, though the water couldn't be hot.
    no_draw: u32,
    /// When the live battery showed the elements are off for the night: no
    /// step in the load is taken for the geyser again until morning.
    off_known_at: Option<NaiveDateTime>,
    /// A press from the card's buttons: its light isn't flipped when it goes
    /// out, but set from what the load or the battery shows next.
    card_press: bool,
    /// The family's own press: set when asked, kept once it went out.
    manual: Option<ManualPress>,
    manual_sent: Option<ManualPress>,
    /// Whether the geyser was drawing when the pending press went out.
    drawing_before_press: bool,
    /// Today's rainy-day bursts, and which one the app's own run belongs to.
    bursts: [BurstSlot; 3],
    burst_run: Option<usize>,
    burst_day: bool,
    /// The verdict this step comes from a burst or a hand-switched element: its off isn't an inverter step-down.
    owned_verdict: bool,
    /// The last press went out but its reply never came and the ESP32 couldn't say whether it took effect.
    unsure_press: Option<(GeyserCommand, NaiveDateTime)>,
    /// The family asked for this press on the panel, so a miss is retried as soon as the load has had its say.
    quick: bool,
    judge: Option<PressJudge>,
    press_from: Option<f64>,
    sent_running: Option<f64>,
    in_day: bool,
    unknown: bool,
    unknown_alerted: bool,
    blind_press: bool,
    topups: topups::TopUps,
    evening_stop: bool,
    quiet_press: bool,
    /// When the ESP32's safety timer switched elements off, and which are on since.
    auto_off: Option<(NaiveDateTime, (bool, bool))>,
    asked_unsure_on: Option<NaiveDate>,
    stranger: Option<(NaiveDateTime, f64, f64)>,
    stranger_w: Option<f64>,
    either: Option<(f64, f64)>,
    left_w: f64,
    name_guard: Option<(f64, f64)>,
    evening_asked_on: Option<NaiveDate>,
    awaiting_load: bool,
    doubted_load: Option<f64>,
    load_outdated: bool,
    sent_buttons: Vec<Button>,
    verify_restore: Option<bool>,
    redo_off: Option<(bool, bool)>,
    redo_pending: bool,
    redone: bool,
    unproven: bool,
    blocked_alerted: bool,
    night_run_seen: Option<NaiveDateTime>,
    remote_seen: Option<NaiveDateTime>,
    remote_off: Option<NaiveDateTime>,
    seen_change_at: Option<NaiveDateTime>,
    unsupported_since: Option<NaiveDateTime>,
    hidden_w: f64,
    smart_load_on: bool,
    grid_off: bool,
    spare_window: Vec<(NaiveDateTime, f64)>,
}

#[derive(Debug, Clone)]
struct PressJudge {
    sent_at: NaiveDateTime,
    before_w: f64,
    believed_w: Option<f64>,
    pressed: (bool, bool),
    intent: GeyserIntent,
    blind: bool,
    calm: bool,
    readings: Vec<f64>,
    late: bool,
    moved: bool,
}

#[derive(Debug, Clone, Copy)]
struct PressCandidate {
    prior: (bool, bool),
    after: (bool, bool),
    expected: f64,
    matches: usize,
    first_match: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
struct ManualPress {
    pressed: Vec<Button>,
    added: Vec<Button>,
    toggle: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct BurstSlot {
    heated_s: f64,
    closed: bool,
}

/// An element the family switched on by hand. By day it heats until the
/// thermostat cuts out; at night for one half hour, then the app switches it off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Hold {
    button: Button,
    since: NaiveDateTime,
    heated_s: f64,
    #[serde(default)]
    day: bool,
    #[serde(default)]
    own: bool,
}

impl Hold {
    fn done(&self) -> bool {
        self.heated_s >= (HOLD_HEAT_MINUTES * 60) as f64
    }
}

/// The first minutes of a geyser run, watched before the plan may change it.
#[derive(Debug, Clone)]
struct GeyserWatch {
    since: NaiveDateTime,
    watts: f64,
    started_at: NaiveDateTime,
    until: NaiveDateTime,
    ended_at: Option<NaiveDateTime>,
    summary: Option<String>,
    announced: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
    Full,
    OffOnly,
    VerifyOnly,
}

impl GeyserControl {
    /// Enough has been read since the start for the app to press on its own:
    /// the value has changed, or it has held for longer than a reading can lag.
    fn settled(&self, readings: u32, now: NaiveDateTime) -> bool {
        self.readings_seen >= readings || self.first_reading_at.is_some_and(|at| now - at >= Duration::minutes(READING_LAG_MINUTES))
    }

    fn checked(&mut self, now: NaiveDateTime, state: CheckState, note: String) {
        if let Some(check) = self.check.as_mut() {
            check.state = state;
            check.checked_at = Some(now);
            check.note = note;
        }
    }
}

fn intent_text(intent: GeyserIntent) -> String {
    match intent {
        GeyserIntent::On(watts) => format!("On at {watts:.0} W"),
        GeyserIntent::Off => "Off".into(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeyserAsks {
    pub day: NaiveDate,
    pub count: u32,
    pub last_at: NaiveDateTime,
}

#[derive(Debug, Default)]
pub struct LoadsMemory {
    day: Option<NaiveDate>,
    detector: Detector,
    rows: BTreeMap<LoadKind, RowMemory>,
    last_at: Option<NaiveDateTime>,
    geyser_delivered_wh: f64,
    geyser_heated_at: Option<NaiveDateTime>,
    /// The last time the thermostat cut the geyser out, kept across days:
    /// the tank cools from there, which says how much heat it needs.
    last_hot_at: Option<NaiveDateTime>,
    geyser_weak_notified: bool,
    geyser: GeyserControl,
    ev: EvMemory,
    hotplate: HotplateMemory,
    ai: ai::AiMemory,
    /// When the motor was first seen on in its current run.
    water_seen_since: Option<NaiveDateTime>,
    water_ask: Option<NaiveDateTime>,
    grid_now: Option<String>,
    elements: ElementsBelief,
    others: Vec<OtherRun>,
    gap: Option<(NaiveDateTime, NaiveDateTime)>,
    holds: Vec<Hold>,
    held: Option<belief::OffHold>,
    claim: Option<(NaiveDateTime, u8)>,
    told_off: Option<(NaiveDateTime, f64)>,
    by: Option<(By, NaiveDateTime)>,
    seen: Option<GeyserNow>,
    boost: boost::BoostState,
    sun_carried: bool,
}

/// Which of the geyser's two elements the app believes are switched on. They
/// stay selected when the thermostat cuts out, so this outlives the day.
#[derive(Debug, Default, Clone)]
struct ElementsBelief {
    selected: Option<(bool, bool)>,
    at: Option<NaiveDateTime>,
    why: String,
    unsure: bool,
    hot: bool,
}

impl ElementsBelief {
    fn set(&mut self, selected: (bool, bool), now: NaiveDateTime, why: String) {
        *self = ElementsBelief { selected: Some(selected), at: Some(now), why, ..ElementsBelief::default() };
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ElementState {
    Heating,
    /// Switched on but the thermostat has cut out: the panel light blinks.
    KeepWarm,
    Off,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GeyserElements {
    pub low: ElementState,
    pub high: ElementState,
    pub unsure: bool,
    pub why: String,
    pub at: Option<NaiveDateTime>,
}

/// What the app believes about the loads, kept across a restart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedLoads {
    pub at: NaiveDateTime,
    last: Option<(NaiveDateTime, f64)>,
    running: BTreeMap<LoadKind, Running>,
    geyser_delivered_wh: f64,
    geyser_heated_at: Option<NaiveDateTime>,
    #[serde(default)]
    elements: Option<(bool, bool)>,
    #[serde(default)]
    last_hot_at: Option<NaiveDateTime>,
}

impl SavedLoads {
    /// Whether anything worth saving changed since `other`.
    pub fn differs(&self, other: &SavedLoads) -> bool {
        self.running != other.running
            || self.geyser_heated_at != other.geyser_heated_at
            || self.elements != other.elements
            || self.last_hot_at != other.last_hot_at
            || (self.geyser_delivered_wh - other.geyser_delivered_wh).abs() >= 50.0
            || self.at - other.at >= Duration::minutes(5)
    }
}

impl LoadsMemory {
    pub fn geyser_asks(&self) -> Option<GeyserAsks> {
        Some(GeyserAsks { day: self.day?, count: self.geyser.cloudy_asks, last_at: self.geyser.cloudy_asked_at? })
    }

    pub fn saved(&self, now: NaiveDateTime) -> SavedLoads {
        SavedLoads {
            at: now,
            last: self.detector.last,
            running: self.detector.running.clone(),
            geyser_delivered_wh: self.geyser_delivered_wh,
            geyser_heated_at: self.geyser_heated_at,
            elements: self.elements.selected,
            last_hot_at: self.last_hot_at,
        }
    }

    /// Picks up what was on before a restart, if it was saved recently today.
    pub fn restore(&mut self, saved: SavedLoads, now: NaiveDateTime) -> bool {
        self.last_hot_at = self.last_hot_at.or(saved.last_hot_at);
        if saved.at.date() != now.date() || now - saved.at > Duration::minutes(SAVED_LOADS_FRESH_MINUTES) || now < saved.at {
            return false;
        }
        self.day = Some(now.date());
        self.last_at = Some(saved.at);
        self.detector.last = saved.last;
        self.detector.running = saved.running;
        self.geyser_delivered_wh = saved.geyser_delivered_wh;
        self.geyser_heated_at = saved.geyser_heated_at;
        if let Some(selected) = saved.elements {
            self.elements.set(selected, saved.at, "remembered from before the app restarted".into());
        }
        true
    }

    /// The heat the tank needed today, from how long it has cooled since the
    /// thermostat last cut it out; a full heat when that isn't known.
    fn tank_need_wh(&self, now: NaiveDateTime, config: &AutomationConfig) -> f64 {
        let full = config.geyser_daily_kwh * 1000.0;
        let Some(hot_at) = self.last_hot_at.filter(|at| *at <= now) else { return full };
        let start = now.date().and_hms_opt(0, 0, 0).unwrap_or(now).max(hot_at);
        let hours = (start - hot_at).num_minutes() as f64 / 60.0;
        let temp = (GEYSER_SET_C - GEYSER_COOL_C_PER_HOUR * hours).max(GEYSER_COLDEST_C);
        let need = config.geyser_tank_litres * WH_PER_LITRE_C * (GEYSER_SET_C - temp);
        if hot_at.date() == now.date() { need } else { need.max(full * 0.5) }
    }

    /// Whether enough heat has gone in today for the water to be hot, so a
    /// geyser that stops or doesn't draw can be its thermostat.
    fn hot_plausible(&self, now: NaiveDateTime, config: &AutomationConfig) -> bool {
        self.geyser_delivered_wh >= self.tank_need_wh(now, config) * GEYSER_HOT_SHARE
    }

    fn not_hot_yet(&self, now: NaiveDateTime, config: &AutomationConfig) -> String {
        format!(
            "only {:.1} kWh has gone in today and the tank needs about {:.1} kWh, so the water can't be hot yet",
            self.geyser_delivered_wh / 1000.0,
            self.tank_need_wh(now, config) / 1000.0
        )
    }

    /// A solar-only load on now, or one the family has just been told to switch on.
    pub fn sun_only_load(&self) -> Option<&'static str> {
        let ev_on = self.detector.running(LoadKind::Ev).is_some();
        let ev_ready = self.rows.get(&LoadKind::Ev).is_some_and(|row| row.phase == LoadPhase::Ready);
        (ev_on || ev_ready).then_some("the scooter").or_else(|| self.sun_carried.then_some("the geyser"))
    }

    pub fn boost_running(&self) -> bool {
        self.boost.running.is_some() || self.boost.wants_at.is_some()
    }

    #[cfg(test)]
    pub fn set_hand_run_for_test(&mut self, now: NaiveDateTime, running: bool) {
        self.geyser.run_end = running.then(|| now + Duration::minutes(HOLD_HEAT_MINUTES));
        self.geyser.run_minutes = HOLD_HEAT_MINUTES;
        self.geyser.night_run_seen = Some(now);
    }

    /// A run the family started in the app that the app still has to end.
    pub fn family_run(&self) -> bool {
        self.geyser.run_end.is_some() || self.holds.iter().any(|hold| hold.own)
    }

    pub fn geyser_run_on_battery(&self, now: NaiveDateTime) -> bool {
        self.geyser.run_end.is_some() && self.geyser.run_minutes <= HOLD_HEAT_MINUTES || self.geyser.night_run_seen.is_some_and(|at| now >= at && now - at <= Duration::minutes(NIGHT_RUN_TRAIL_MINUTES))
    }

    /// The loads on now that need the grid, as "the geyser and the scooter".
    pub fn grid_now(&self) -> Option<&str> {
        self.grid_now.as_deref()
    }

    #[cfg(test)]
    pub fn set_sun_load_for_test(&mut self, load: Option<&str>) {
        self.sun_carried = load.is_some();
    }

    #[cfg(test)]
    pub fn set_grid_now(&mut self, loads: Option<&str>) {
        self.grid_now = loads.map(str::to_string);
    }

    pub fn unsure_press(&self) -> Option<(GeyserCommand, NaiveDateTime)> {
        self.geyser.unsure_press.clone()
    }

    pub fn clear_unsure_press(&mut self) {
        self.geyser.unsure_press = None;
    }

    /// A press the family asked for was dropped before anything went out.
    pub fn evening_wants_solar(&self, now: NaiveDateTime) -> bool {
        [self.geyser.topups.evening.wants_at, self.boost.wants_at]
            .into_iter()
            .flatten()
            .any(|at| at <= now && now - at <= Duration::minutes(topups::WANTS_FRESH_MINUTES))
    }

    #[cfg(test)]
    pub fn want_evening_solar(&mut self, now: NaiveDateTime) {
        self.geyser.topups.evening.wants_at = Some(now);
    }

    pub fn evening_active(&self, now: NaiveDateTime) -> bool {
        let (from, until) = topups::evening_window(now.date());
        let evening = &self.geyser.topups.evening;
        evening.since.is_some() && !evening.done && now >= from && now < until
    }

    pub fn lease_belief(&self, now: NaiveDateTime, config: &AutomationConfig) -> lease::Belief {
        let confirmed_at = self.geyser.check.as_ref().filter(|check| check.state == CheckState::Confirmed).and_then(|check| check.checked_at);
        let off_confirmed_later = self
            .geyser
            .check
            .as_ref()
            .filter(|check| check.state == CheckState::Confirmed && check.action == "Off")
            .and_then(|check| check.checked_at)
            .zip(self.elements.at)
            .is_some_and(|(checked, changed)| checked > changed);
        lease::Belief {
            selected: self.elements.selected.filter(|_| !off_confirmed_later).map_or(Mask::NONE, |(low, high)| Mask::of(low, high)),
            sure: !off_confirmed_later && !self.geyser.unknown && !self.elements.unsure,
            pending: self.geyser.pending.is_some(),
            confirmed: confirmed_at.zip(self.elements.at).is_some_and(|(confirmed, changed)| changed <= confirmed),
            run_until: self.geyser.run_end.or(self.boost.until().filter(|until| *until > now)),
            drawing: self
                .detector
                .running(LoadKind::Geyser)
                .and_then(|running| geyser_elements(running.watts, config))
                .is_some_and(|on| Some(on) == self.elements.selected),
        }
    }

    fn auto_off_fired(&mut self, fired: &lease::Fired, now: NaiveDateTime, infos: &mut Vec<Notice>) {
        let which = names(&fired.mask.buttons());
        self.geyser.run_end = None;
        self.boost.stop();
        self.claim = None;
        self.by = Some((By::Timer, now));
        match fired.outcome {
            lease::Outcome::Pressed => {
                let was_unsure = self.elements.unsure;
                let wrong = match self.elements.selected {
                    Some((low, high)) => (fired.mask.has_low() && !low) || (fired.mask.has_high() && !high),
                    None => true,
                };
                let (low, high) = self.elements.selected.unwrap_or_default();
                let after = (low && !fired.mask.has_low(), high && !fired.mask.has_high());
                self.elements.set(after, now, format!("the ESP32's safety timer pressed {which}"));
                self.elements.unsure = was_unsure || wrong;
                self.geyser.auto_off = Some((now, after));
                self.holds.retain(|hold| !fired.mask.buttons().contains(&hold.button));
                infos.push(Notice::info(
                    GEYSER_TITLE,
                    format!(
                        "The ESP32's safety timer switched the geyser's {which} off at {} because the app stopped renewing it. The app takes that as off and checks the load.",
                        clock_time(fired.at)
                    ),
                ));
            }
            lease::Outcome::Interrupted => {
                self.elements.unsure = true;
                self.elements.at = Some(now);
                self.elements.why = format!("the ESP32 restarted while its safety timer was pressing {which}");
                infos.push(Notice::info(
                    GEYSER_TITLE,
                    format!("The ESP32 restarted while its safety timer was switching the geyser's {which} off, so the app can't tell whether it went through and checks the geyser again."),
                ));
            }
        }
    }

    fn auto_off_settling(&self, now: NaiveDateTime) -> Option<(bool, bool)> {
        self.geyser.auto_off.filter(|(at, _)| now - *at <= Duration::minutes(AUTO_OFF_SETTLE_MINUTES)).map(|(_, after)| after)
    }

    pub fn take_quiet_press(&mut self) -> bool {
        std::mem::take(&mut self.geyser.quiet_press)
    }

    pub fn geyser_cancelled(&mut self) {
        self.geyser.redo_pending = false;
        self.geyser.manual = None;
        self.geyser.card_press = false;
        self.drop_idle_night_run();
    }

    fn drop_idle_night_run(&mut self) {
        if self.detector.running(LoadKind::Geyser).is_none() && self.selected_on().is_none() {
            self.geyser.run_end = None;
        }
    }

    pub fn geyser_sent(&mut self, command: &GeyserCommand, now: NaiveDateTime, sent: Sent) {
        self.geyser.last_sent_at = Some(now);
        self.geyser.redone = std::mem::take(&mut self.geyser.redo_pending);
        self.geyser.redo_off = None;
        self.geyser.unproven = sent == Sent::Unsure;
        self.geyser.idle_elements = None;
        self.geyser.stranger = None;
        self.geyser.either = None;
        self.geyser.awaiting_load = false;
        self.geyser.doubted_load = None;
        self.geyser.load_outdated = false;
        self.geyser.sent_buttons = command.buttons.clone();
        self.geyser.unsure_press = (sent == Sent::Unsure).then(|| (command.clone(), now));
        let presses: Vec<&str> = command.buttons.iter().map(|button| button.label()).collect();
        if sent == Sent::Unsure {
            self.elements.unsure = true;
            self.elements.at = Some(now);
            self.elements.why = format!("the ESP32 didn't confirm pressing {} at {}", presses.join(" and "), clock_time(now));
        }
        let ok = sent != Sent::Failed;
        let blind = std::mem::take(&mut self.geyser.blind_press) && ok;
        let press_from = self.geyser.press_from.take();
        self.geyser.sent_running = self.detector.running(LoadKind::Geyser).map(|running| running.watts);
        let pressed_now = (command.buttons.contains(&Button::W800), command.buttons.contains(&Button::W1200));
        let baseline = self
            .geyser
            .last_load_w
            .filter(|_| self.geyser.reading_at.is_some_and(|at| at <= now + Duration::seconds(5) && now - at <= Duration::minutes(5)));
        self.geyser.judge = match baseline {
            Some(before_w) if ok && (self.geyser.in_day || blind) && (pressed_now.0 || pressed_now.1) => Some(PressJudge {
                sent_at: now,
                before_w,
                believed_w: match press_from {
                    Some(from) => Some(from).filter(|watts| *watts > 0.0),
                    None => self.detector.running(LoadKind::Geyser).map(|running| running.watts),
                },
                pressed: pressed_now,
                intent: command.intent,
                blind,
                calm: self.geyser.prev_load_w.is_none_or(|before| (before_w - before).abs() < MIN_STEP_W),
                readings: Vec::new(),
                late: false,
                moved: false,
            }),
            _ => None,
        };
        let manual = self.geyser.manual.take();
        let was_manual = manual.is_some();
        if ok {
            self.by = Some((if was_manual { By::Family } else { By::App }, now));
        }
        let still_hot = self.elements.hot && self.geyser.sent_running.is_none();
        self.geyser.drawing_before_press = press_from.map_or_else(|| self.detector.running(LoadKind::Geyser).is_some(), |watts| watts > 0.0);
        if let Some(manual) = manual.as_ref().filter(|_| ok) {
            for button in &manual.added {
                self.holds.retain(|hold| hold.button != *button);
                self.holds.push(Hold { button: *button, since: now, heated_s: 0.0, day: self.geyser.in_day, own: true });
            }
        }
        self.geyser.manual_sent = manual.filter(|_| ok);
        let card_press = std::mem::take(&mut self.geyser.card_press);
        if blind {
            self.elements.unsure = true;
            self.elements.at = Some(now);
            self.elements.why = format!("pressed {} while it wasn't known what was on; checking whether it went on or off", presses.join(" and "));
        } else if card_press && ok {
            self.elements.unsure = true;
            self.elements.at = Some(now);
            self.elements.why = format!("checking whether pressing {} worked", presses.join(" and "));
        } else if sent == Sent::Pressed {
            let pressed = (command.buttons.contains(&Button::W800), command.buttons.contains(&Button::W1200));
            let after = match (self.elements.selected, command.intent) {
                (Some((low, high)), _) => (low ^ pressed.0, high ^ pressed.1),
                (None, GeyserIntent::On(_)) => pressed,
                (None, GeyserIntent::Off) => (false, false),
            };
            self.elements.set(after, now, format!("the app pressed {}", presses.join(" and ")));
            self.elements.hot = still_hot && (after.0 || after.1);
        }
        if ok && (blind || matches!(command.intent, GeyserIntent::On(_))) {
            self.geyser.off_known_at = None;
            self.geyser.night_off_at = None;
            self.geyser.night_warned_at = None;
        }
        if ok && blind {
            self.geyser.pending = None;
            self.geyser.on_sent = None;
        } else if ok {
            let attempts = match self.geyser.pending {
                Some((intent, _, attempts)) if intent == command.intent => attempts + 1,
                _ => 1,
            };
            self.geyser.pending = Some((command.intent, now, attempts));
            self.geyser.on_sent = match command.intent {
                GeyserIntent::On(_) => self.geyser.last_load_w.map(|load| (load, command.buttons.clone())),
                GeyserIntent::Off => None,
            };
        } else {
            if !was_manual {
                self.geyser.failed_on = Some(now.date());
            }
            self.geyser.pending = None;
            self.drop_idle_night_run();
        }
        self.geyser.check = Some(GeyserCheck {
            action: if blind { format!("Pressed {}", presses.join(" and ")) } else { intent_text(command.intent) },
            sent_at: now,
            state: if ok { CheckState::Checking } else { CheckState::NotConfirmed },
            checked_at: (!ok).then_some(now),
            note: match sent {
                Sent::Pressed if blind => format!("Pressed {}; checking whether it went on or off.", presses.join(" and ")),
                Sent::Pressed => format!("Pressed {}; checking the load.", presses.join(", then ")),
                Sent::Unsure => format!("Sent {} but the ESP32 didn't confirm; checking the load to see if it went through.", presses.join(", then ")),
                Sent::Failed => "The ESP32 didn't answer, so nothing was pressed.".into(),
            },
        });
    }

    /// Whether the last press check ended in the geyser not doing what was asked.
    pub fn geyser_check_failed(&self) -> bool {
        self.geyser.check.as_ref().is_some_and(|check| check.state == CheckState::NotConfirmed)
    }

    /// By day the sun hides a press: panels ramp or throttle and a cloud can
    /// fake a change. The battery's draw is only an early hint in the note; the
    /// house load decides, so nothing is confirmed, concluded or pressed again.
    pub fn geyser_battery_hint(&mut self, command: &GeyserCommand, check: BatteryCheck, config: &AutomationConfig) {
        let pressed_w: f64 = command
            .buttons
            .iter()
            .map(|button| match button {
                Button::W800 => config.geyser_low_watts,
                Button::W1200 => config.geyser_high_watts,
                _ => 0.0,
            })
            .sum();
        let delta = check.after_w - check.before_w;
        tracing::info!("loads: day battery hint after pressing {}: {:.0} W → {:.0} W", names(&command.buttons), check.before_w, check.after_w);
        let seen = if delta >= pressed_w * BATTERY_CHECK_SHARE {
            format!("Battery draw rose {delta:.0} W")
        } else if delta <= -pressed_w * BATTERY_CHECK_SHARE {
            format!("Battery draw fell {:.0} W", -delta)
        } else {
            "Battery draw didn't change".to_string()
        };
        if let Some(check) = self.geyser.check.as_mut().filter(|check| check.state == CheckState::Checking) {
            check.note = format!("{seen}; waiting for the house load to confirm.");
        }
    }

    pub fn geyser_battery_waits(&mut self, command: &GeyserCommand, check: BatteryCheck, config: &AutomationConfig) {
        self.geyser.awaiting_load = true;
        self.geyser_battery_hint(command, check, config);
    }

    /// A night press read on the live battery: the house runs on it, so its
    /// draw moves at once by what the press switched. The belief follows what
    /// the battery showed, and nothing is pressed again from here.
    pub fn geyser_battery_checked(&mut self, command: &GeyserCommand, check: BatteryCheck, now: NaiveDateTime, config: &AutomationConfig) -> Option<String> {
        let pressed_w: f64 = command
            .buttons
            .iter()
            .map(|button| match button {
                Button::W800 => config.geyser_low_watts,
                Button::W1200 => config.geyser_high_watts,
                _ => 0.0,
            })
            .sum();
        let delta = check.after_w - check.before_w;
        let share = pressed_w * BATTERY_CHECK_SHARE;
        let which = names(&command.buttons);
        let pressed = (command.buttons.contains(&Button::W800), command.buttons.contains(&Button::W1200));
        let was_drawing = self.detector.running(LoadKind::Geyser).is_some();
        tracing::info!("loads: battery check after pressing {which}: {:.0} W → {:.0} W", check.before_w, check.after_w);
        if pressed_w <= 0.0 {
            self.geyser.pending = None;
            return None;
        }
        let blind = self.geyser.judge.as_ref().is_some_and(|judge| judge.blind && Some(judge.sent_at) == self.geyser.last_sent_at);
        let lost_power = delta < 0.0 && (check.after_w.abs() < BATTERY_IDLE_W || -delta > pressed_w + tolerance(pressed_w));
        let asked_off = self.geyser.manual_sent.is_some() && (command.intent == GeyserIntent::Off || blind && delta < 0.0);
        if lost_power || asked_off {
            self.geyser_battery_waits(command, check, config);
            return None;
        }
        self.geyser.pending = None;
        let (low, high) = self.elements.selected.unwrap_or_default();
        let switched_off = (low && !pressed.0, high && !pressed.1);
        let switched_on = (low || pressed.0, high || pressed.1);
        if blind {
            self.geyser.judge = None;
            if delta.abs() < share {
                self.elements.doubt(now, format!("pressed {which} and the battery's draw didn't change"));
                self.geyser.checked(now, CheckState::NotConfirmed, "The battery's draw didn't change after the press.".into());
                return Some(format!("Pressed {which}, but the battery's draw didn't change, so the app still can't tell what the geyser is doing."));
            }
        }
        let rose = delta >= share;
        let fell = delta <= -share;
        if let GeyserIntent::On(target) = command.intent {
            let step_down = self.detector.running(LoadKind::Geyser).map(|running| running.watts - target).filter(|fall| *fall > 1.0);
            if step_down.is_some_and(|fall| delta <= -fall * BATTERY_CHECK_SHARE) {
                if let Some(elements) = geyser_elements(target, config) {
                    self.elements.set(elements, now, format!("the battery's draw fell by {:.0} W after pressing", -delta));
                }
                self.geyser.checked(now, CheckState::Confirmed, format!("The battery's draw fell by {:.0} W right after the press.", -delta));
                return Some(format!("Confirmed on the battery: its draw fell by {:.0} W, so the geyser is down to {target:.0} W.", -delta));
            }
            if rose {
                if let Some(elements) = geyser_elements(target, config) {
                    self.elements.set(elements, now, format!("the battery's draw rose by {delta:.0} W after pressing"));
                }
                self.geyser.checked(now, CheckState::Confirmed, format!("The battery's draw rose by {delta:.0} W right after the press."));
                return Some(format!("Confirmed on the battery: its draw rose by {delta:.0} W, so the geyser is heating at {target:.0} W."));
            }
        }
        if fell {
            self.detector.running.remove(&LoadKind::Geyser);
            self.elements.set(switched_off, now, format!("the battery's draw fell by {:.0} W after pressing", -delta));
            if switched_off == (false, false) && blind {
                self.geyser.run_end = None;
            }
            if switched_off == (false, false) {
                self.geyser.off_known_at = Some(now);
                if blind {
                    self.hold_off(now);
                }
            }
            let wanted = command.intent == GeyserIntent::Off || blind;
            let state = if wanted { CheckState::Confirmed } else { CheckState::NotConfirmed };
            self.geyser.checked(now, state, format!("The battery's draw fell by {:.0} W right after the press.", -delta));
            return Some(if wanted {
                format!("Confirmed on the battery: its draw fell by {:.0} W, so the geyser's elements are off.", -delta)
            } else {
                format!("The battery's draw fell by {:.0} W: the press switched an element off. The app takes it as off and hasn't pressed again.", -delta)
            });
        }
        if rose {
            let watts = element_watts(switched_on, config);
            let since = self.detector.running(LoadKind::Geyser).map_or(now, |running| running.since);
            self.detector.running.insert(LoadKind::Geyser, Running { watts, since });
            self.elements.set(switched_on, now, format!("the battery's draw rose by {delta:.0} W after pressing"));
            if !blind && command.intent == GeyserIntent::Off && self.may_redo_off() {
                self.geyser.redo_off = Some(switched_on);
                self.geyser.checked(now, CheckState::NotConfirmed, format!("The battery's draw rose by {delta:.0} W right after the press."));
                return Some(format!("The battery's draw rose by {delta:.0} W after pressing {which}: that switched an element on, so the app presses off once more."));
            }
            if !blind && command.intent == GeyserIntent::Off && self.geyser.redone {
                self.elements.doubt(now, format!("switching it off switched it on twice, last with {which}"));
            }
            let state = if blind { CheckState::Confirmed } else { CheckState::NotConfirmed };
            self.geyser.checked(now, state, format!("The battery's draw rose by {delta:.0} W right after the press."));
            return Some(format!(
                "The battery's draw rose by {delta:.0} W after pressing {which}: that switched an element on. The app takes it as on and hasn't pressed again: press Off to switch it off."
            ));
        }
        if let GeyserIntent::On(target) = command.intent {
            if was_drawing {
                self.elements.doubt(now, format!("pressed {which} and the battery's draw didn't change"));
                self.geyser.checked(now, CheckState::NotConfirmed, "The battery's draw didn't change: the geyser didn't get the signal.".into());
                return Some(format!("Pressed {which}, but the battery's draw didn't change: the geyser didn't get the signal. Check its panel."));
            }
            if self.timed_run() {
                self.select_hot(target, now, config);
                self.geyser.checked(now, CheckState::NotConfirmed, "Nothing drew after the press: taken as switched on with the water hot.".into());
                return Some(format!(
                    "Pressed {which}, but the geyser didn't draw: taken as switched on with the water hot. The app switches it off when the run ends."
                ));
            }
            if !self.hot_plausible(now, config) {
                let why = self.not_hot_yet(now, config);
                self.elements.doubt(now, format!("pressed {which} and the battery's draw didn't change"));
                self.geyser.checked(now, CheckState::NotConfirmed, "The battery's draw didn't change after the press.".into());
                return Some(format!("Pressed {which} and the battery's draw didn't change, though {why}. The app hasn't pressed again: check the ESP32 is in line of sight."));
            }
            let morning = if now.hour() >= 12 { now.date() + Duration::days(1) } else { now.date() };
            if self.geyser.topups.evening.since.is_some() && !self.geyser.topups.evening.done {
                self.geyser.topups.evening.done = true;
                self.geyser.night_done = Some(morning);
                self.last_hot_at = Some(now);
                self.elements.unsure = false;
                self.elements.mark_hot(geyser_elements(target, config), now);
                self.geyser.checked(now, CheckState::Confirmed, "Nothing drew after the press: its thermostat says the water is already hot.".into());
                return Some(format!("Evening top-up done: pressed {which}, but the geyser didn't draw, so the water is already hot."));
            }
            if self.geyser.night_for == Some(morning) {
                self.geyser.night_done = Some(morning);
            }
            self.geyser_heated_at.get_or_insert(now);
            self.last_hot_at = self.geyser_heated_at;
            self.elements.mark_hot(geyser_elements(target, config), now);
            self.geyser.checked(now, CheckState::NotConfirmed, "Nothing drew after the press, and enough heat has gone in today: its thermostat says the water is hot.".into());
            return Some(format!("Pressed {which}, but the geyser didn't draw. Enough heat has gone in today, so its thermostat says the water is hot."));
        }
        if was_drawing {
            self.detector.running.remove(&LoadKind::Geyser);
            self.elements.doubt(now, format!("pressed {which} and the battery's draw didn't change"));
            self.geyser.checked(now, CheckState::NotConfirmed, "The battery's draw didn't change after the press.".into());
            return Some(format!(
                "Pressed {which}, but the battery's draw didn't change: the geyser didn't get the signal, or the load the app took for it is something else. Check the panel."
            ));
        }
        if self.geyser.idle_off {
            self.geyser.checked(now, CheckState::Confirmed, "Nothing was drawing and nothing changed: its elements are off.".into());
            return None;
        }
        self.elements.doubt(now, format!("pressed {which} while nothing was drawing, so the battery couldn't show whether it worked"));
        self.geyser.checked(now, CheckState::NotConfirmed, "Nothing was drawing, so the battery's draw can't show whether the press worked.".into());
        Some(format!("Pressed {which}, but the geyser wasn't drawing, so the battery can't show whether it worked."))
    }

    fn timed_run(&self) -> bool {
        !self.geyser.unproven && (self.geyser.run_end.is_some() || self.boost.running.is_some())
    }

    fn select_hot(&mut self, target: f64, now: NaiveDateTime, config: &AutomationConfig) {
        if let Some(selected) = geyser_elements(target, config) {
            self.elements.set(selected, now, format!("pressed on at {} and nothing drew: taken as hot", clock_time(now)));
            self.elements.hot = true;
        }
    }

    fn may_redo_off(&self) -> bool {
        !self.geyser.redone && self.geyser.manual_sent.as_ref().is_none_or(|manual| !manual.toggle)
    }

    fn hotplate_pick_evidence(&mut self, picked: f64, load: f64, now: NaiveDateTime) -> Option<Notice> {
        let others: f64 = self.detector.running.iter().filter(|(kind, _)| **kind != LoadKind::Geyser).map(|(_, running)| running.watts).sum::<f64>()
            + self.others.iter().map(|other| other.watts).sum::<f64>();
        let room = load - picked - others;
        let geyser_w = self.detector.running(LoadKind::Geyser).map(|running| running.watts);
        let believed_on = geyser_w.is_some() || self.elements.selected.is_some_and(|(low, high)| low || high);
        if room + tolerance(picked) < 0.0 {
            if !believed_on {
                return None;
            }
            self.elements.unsure = true;
            self.elements.at = Some(now);
            self.elements.why = format!("you said the hotplate draws {picked:.0} W but the whole house is {load:.0} W, so the load doesn't add up");
            return Some(Notice::info(
                GEYSER_TITLE,
                format!("Kept your hotplate level of {picked:.0} W. The house is only {load:.0} W, so the app isn't sure what the geyser is doing and won't act on it until the load shows it."),
            ));
        }
        let drawn = geyser_w.filter(|watts| room < watts - tolerance(*watts))?;
        if self.geyser.check.as_ref().is_some_and(|check| check.state == CheckState::Checking && check.action == "Off") {
            self.detector.running.remove(&LoadKind::Geyser);
            self.geyser.pending = None;
            self.geyser.judge = None;
            self.geyser.unknown = false;
            self.geyser.unknown_alerted = false;
            self.holds.clear();
            let why = format!("the hotplate at {picked:.0} W accounts for the {load:.0} W load, which leaves no room for the geyser's {drawn:.0} W");
            self.elements.set((false, false), now, why.clone());
            self.geyser.checked(now, CheckState::Confirmed, format!("Off is confirmed: {why}."));
            return Some(Notice::info(GEYSER_TITLE, format!("Confirmed: the geyser's elements are off, since {why}.")));
        }
        self.elements.unsure = true;
        self.elements.at = Some(now);
        self.elements.why = format!("the hotplate at {picked:.0} W accounts for the {load:.0} W load, so the geyser may not be drawing");
        Some(Notice::info(
            GEYSER_TITLE,
            format!("With the hotplate at {picked:.0} W the {load:.0} W load leaves no room for the geyser: the app isn't sure it is on."),
        ))
    }

    fn new_day(&mut self, today: NaiveDate) {
        if self.day == Some(today) {
            return;
        }
        self.day = Some(today);
        self.rows.clear();
        self.geyser_delivered_wh = 0.0;
        self.geyser_heated_at = None;
        self.geyser_weak_notified = false;
        let (run_end, readings_seen) = (self.geyser.run_end, self.geyser.readings_seen);
        let (run_minutes, run_day, run_presses) = (self.geyser.run_minutes, self.geyser.run_day, self.geyser.run_presses);
        let (night_off_at, night_warned_at, off_known_at) = (self.geyser.night_off_at, self.geyser.night_warned_at, self.geyser.off_known_at);
        let (night_for, night_done, last_sent_at, pending) = (self.geyser.night_for, self.geyser.night_done, self.geyser.last_sent_at, self.geyser.pending);
        let kept = std::mem::take(&mut self.geyser);
        self.geyser = GeyserControl {
            asked_unsure_on: kept.asked_unsure_on,
            stranger: kept.stranger,
            stranger_w: kept.stranger_w,
            either: kept.either,
            evening_asked_on: kept.evening_asked_on,
            awaiting_load: kept.awaiting_load,
            doubted_load: kept.doubted_load,
            sent_buttons: kept.sent_buttons,
            name_guard: kept.name_guard,
            verify_restore: kept.verify_restore,
            redo_off: kept.redo_off,
            redo_pending: kept.redo_pending,
            redone: kept.redone,
            unproven: kept.unproven,
            idle_elements: kept.idle_elements,
            blocked_alerted: kept.blocked_alerted,
            night_run_seen: kept.night_run_seen,
            remote_seen: kept.remote_seen,
            remote_off: kept.remote_off,
            seen_change_at: kept.seen_change_at,
            run_end,
            run_minutes,
            run_day,
            run_presses,
            readings_seen,
            first_reading_at: kept.first_reading_at,
            night_off_at,
            night_warned_at,
            off_known_at,
            night_for,
            night_done,
            last_sent_at,
            pending,
            ..GeyserControl::default()
        };
        self.hotplate = HotplateMemory::default();
        self.ai = ai::AiMemory::default();
        self.ev.check = EvCheck::default();
        self.water_seen_since = None;
        self.water_ask = None;
    }

    fn expected(&self, now: NaiveDateTime) -> Vec<LoadKind> {
        let mut kinds: Vec<LoadKind> = self
            .rows
            .iter()
            .filter(|(_, row)| row.phase == LoadPhase::Ready || row.ready_at.is_some_and(|at| now - at <= Duration::minutes(EXPECT_MINUTES)))
            .map(|(kind, _)| *kind)
            .collect();
        if self.geyser.pending.is_some() {
            kinds.push(LoadKind::Geyser);
        }
        kinds
    }

    fn update_ev_soc(&mut self, reading: Option<&EvReading>, charging: bool, now: NaiveDateTime, config: &AutomationConfig) -> Option<ChargeSeen> {
        if let Some(reading) = reading.filter(|r| self.ev.last_reading_at.is_none_or(|at| r.at > at)) {
            self.ev.last_reading_at = Some(reading.at);
            let news = reading.live || self.ev.soc.is_none() || self.ev.last_passive_soc != Some(reading.soc);
            let mut seen = None;
            if reading.live {
                let earlier_live = self.ev.last_live.filter(|(_, at)| reading.at - *at <= Duration::hours(EV_COMPARE_HOURS));
                seen = match earlier_live {
                    Some((from, from_at)) => Some(ChargeSeen { from, from_at: Some(from_at), to: reading.soc, at: reading.at }),
                    None => self
                        .ev
                        .soc
                        .as_ref()
                        .filter(|known| reading.soc - known.soc >= EV_RISE_PCT)
                        .map(|known| ChargeSeen { from: known.soc, from_at: None, to: reading.soc, at: reading.at }),
                };
                if seen.is_none() {
                    self.ev.charge_check = Some(format!("Read live: {:.0}% at {}.", reading.soc, clock_time(reading.at)));
                }
                self.ev.last_live = Some((reading.soc, reading.at));
            } else {
                self.ev.last_passive_soc = Some(reading.soc);
            }
            if news && (reading.live || !charging || self.ev.soc.is_none()) {
                let basis = if reading.live { SocBasis::Live } else { SocBasis::Read };
                self.ev.soc = Some(EvSoc { soc: reading.soc, at: now, basis });
                return seen;
            }
        }
        if let Some(soc) = self.ev.soc.as_mut().filter(|_| charging) {
            let hours = (now - soc.at).num_seconds().max(0) as f64 / 3600.0;
            soc.soc = (soc.soc + ev_rate_pct_per_hour(config) * hours).min(100.0);
            soc.basis = if soc.soc >= 100.0 { SocBasis::Full } else { SocBasis::Estimated };
            soc.at = now;
            if soc.soc >= 100.0 {
                self.detector.running.remove(&LoadKind::Ev);
            }
        }
        None
    }
}

fn load_options(config: &AutomationConfig) -> Vec<(LoadKind, Vec<f64>)> {
    let mut options = Vec::new();
    if config.water_reminder_enabled {
        options.push((LoadKind::Water, vec![config.water_motor_watts]));
    }
    if config.geyser_enabled {
        options.push((LoadKind::Geyser, geyser_levels(config)));
    }
    if config.ev_enabled {
        options.push((LoadKind::Ev, vec![config.ev_charger_watts]));
    }
    options
}

/// The family's rule: at or below the threshold it charges today; above it,
/// only when tomorrow's sun can't charge it and today's can.
fn ev_today(soc: f64, config: &AutomationConfig, tomorrow: Option<&EvDayRow>, today_sunny: bool, geyser_kwh: f64, finishing: bool) -> EvToday {
    let limit = config.ev_no_charge_above_pct;
    if finishing {
        return EvToday::Needed(format!("{soc:.0}%, finishing today's charge to 100%"));
    }
    if soc <= limit {
        return EvToday::Needed(format!("{soc:.0}%, at or below {limit:.0}%"));
    }
    if soc >= EV_NEARLY_FULL_PCT {
        return EvToday::NotNeeded(format!("{soc:.0}%, already full enough"));
    }
    let tomorrow_need_kwh = ev_need_wh((soc - config.ev_daily_use_pct).max(0.0), config) / 1000.0;
    let tomorrow_short = tomorrow.and_then(|day| day.expected_spare_kwh).is_some_and(|spare| spare - geyser_kwh < tomorrow_need_kwh);
    match (tomorrow_short, today_sunny) {
        (true, true) => EvToday::Needed(format!("{soc:.0}%, but tomorrow looks too cloudy to charge it and today is sunny")),
        (true, false) => EvToday::NotNeeded(format!("{soc:.0}%; tomorrow looks cloudy but today's sun can't charge it either")),
        _ => EvToday::NotNeeded(format!("{soc:.0}%, and tomorrow looks fine")),
    }
}

fn slot_wh(slots: &[Slot], kind: LoadKind) -> f64 {
    slots.iter().filter(|slot| slot.kind == kind).map(|slot| slot.watts * (slot.end - slot.start).num_seconds() as f64 / 3600.0).sum()
}

/// Today's 15-minute steps as hours for the spare-sun chart. A load on now
/// counts in the first hour, and in later ones while its run lasts.
fn sun_hours(steps: &[Step], running: &[(LoadKind, f64)], slots: &[Slot]) -> Vec<SunHour> {
    let mut groups: Vec<(NaiveDateTime, f64, f64, f64)> = Vec::new();
    for step in steps {
        match groups.last_mut() {
            Some(group) if group.0.date() == step.start.date() && group.0.hour() == step.start.hour() => {
                group.1 += step.hours;
                group.2 += step.pv_w * step.hours;
                group.3 += step.house_w * step.hours;
            }
            _ => groups.push((step.start, step.hours, step.pv_w * step.hours, step.house_w * step.hours)),
        }
    }
    groups
        .iter()
        .enumerate()
        .filter(|(_, (_, hours, _, _))| *hours > 0.0)
        .map(|(index, (at, hours, pv, house))| SunHour {
            at: *at,
            sun_w: (pv / hours).round(),
            house_w: (house / hours).round(),
            loads_w: running
                .iter()
                .filter(|(kind, _)| index == 0 || slots.iter().any(|slot| slot.kind == *kind && slot.end > *at))
                .map(|(_, watts)| watts.round())
                .sum(),
        })
        .collect()
}

fn fallback_ev_charge(soc: f64, config: &AutomationConfig, today_spare_wh: Option<f64>, tomorrow_spare_kwh: Option<f64>, geyser_kwh: f64) -> EvCharge {
    let need_kwh = ev_need_wh(soc, config) / 1000.0 + geyser_kwh;
    let low = soc < config.ev_daily_use_pct * 2.0;
    let tomorrow_short = tomorrow_spare_kwh.is_some_and(|spare| spare < need_kwh) && today_spare_wh.is_some_and(|spare| spare > 0.0);
    if low || tomorrow_short { EvCharge::Yes } else { EvCharge::IfSpare }
}

fn level_text(watts: f64, config: &AutomationConfig) -> String {
    let both = config.geyser_low_watts + config.geyser_high_watts;
    if (watts - both).abs() < 1.0 {
        format!("{watts:.0} W (both elements)")
    } else {
        format!("{watts:.0} W")
    }
}

struct Verdict {
    phase: LoadPhase,
    note: String,
    watts: Option<f64>,
    slot: Option<Slot>,
}

fn row_from(verdict: &Verdict, running: Option<&Running>, memory: Option<&RowMemory>) -> LoadRow {
    LoadRow {
        phase: verdict.phase,
        note: Some(verdict.note.clone()),
        watts: verdict.watts,
        from: verdict.slot.as_ref().map(|slot| slot.start),
        until: verdict.slot.as_ref().map(|slot| slot.end),
        running_w: running.map(|r| r.watts),
        running_since: running.map(|r| r.since),
        last_reminded_at: memory.and_then(|m| m.last_reminded_at),
    }
}

/// How many watts the geyser may draw without the inverter overloading:
/// everything else on now stays. While the hotplate may be on the geyser
/// gets its lowest level only, off above HOTPLATE_GEYSER_OFF_W and back on
/// below HOTPLATE_GEYSER_ON_W.
fn geyser_room(
    input: &LoadsInput,
    geyser: &Option<Running>,
    water: &Option<Running>,
    ev: &Option<Running>,
    hotplate_maybe_on: bool,
    config: &AutomationConfig,
) -> f64 {
    if hotplate_maybe_on {
        let low = config.geyser_low_watts;
        let Some(load) = input.load_w else { return 0.0 };
        let others = load - geyser.as_ref().map_or(0.0, |r| r.watts);
        let limit = if geyser.is_some() { HOTPLATE_GEYSER_OFF_W } else { HOTPLATE_GEYSER_ON_W };
        return if others + low <= limit { low } else { 0.0 };
    }
    let budget = config.inverter_max_w * INVERTER_BUDGET;
    let others = match input.load_w {
        Some(load) => load - geyser.as_ref().map_or(0.0, |r| r.watts),
        None => [water, ev].iter().filter_map(|r| r.as_ref().map(|r| r.watts)).sum::<f64>() + (input.typical_load)(input.now.hour()).unwrap_or(0.0),
    };
    (budget - others).max(0.0)
}

/// The geyser comes down at once, without waiting on the AI, when it would
/// leave the inverter too little room.
fn keep_inverter_safe(running: &Running, room: f64, hotplate: bool, config: &AutomationConfig) -> Verdict {
    let level = geyser_levels(config).into_iter().find(|level| *level <= room && *level < running.watts - 1.0);
    let note = match (hotplate, level) {
        (true, Some(level)) => format!(
            "A big load is on (the motor or the hotplate): geyser down to {} so the inverter isn't overloaded. Keep the hotplate at {HOTPLATE_KEEP_BELOW_W:.0} W or below.",
            level_text(level, config)
        ),
        (true, None) => format!(
            "The house is near {HOTPLATE_GEYSER_OFF_W:.0} W with a big load on: geyser off. It comes back on at {} when there's room.",
            level_text(config.geyser_low_watts, config)
        ),
        (false, Some(level)) => format!("The house is near the inverter's limit: geyser down to {}.", level_text(level, config)),
        (false, None) => "The house is near the inverter's limit: geyser off.".to_string(),
    };
    Verdict { phase: LoadPhase::Stop, note, watts: level, slot: None }
}

/// The battery is draining with the geyser on: the geyser gives way first,
/// down to the level the sun can still carry, or off.
fn turn_down_for_drain(running: &Running, drain: f64, config: &AutomationConfig) -> Verdict {
    let fits = running.watts - drain;
    match geyser_levels(config).into_iter().find(|level| *level <= fits && *level < running.watts - 1.0) {
        Some(level) => Verdict {
            phase: LoadPhase::Stop,
            note: format!("The battery is draining {drain:.0} W: geyser down to {} so the sun carries it.", level_text(level, config)),
            watts: Some(level),
            slot: None,
        },
        None => Verdict {
            phase: LoadPhase::Stop,
            note: format!("The battery is draining {drain:.0} W and even the lowest level wouldn't fit: geyser off."),
            watts: None,
            slot: None,
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartWhy {
    SunUp,
    OnNow,
    Running,
}

struct DayStart<'a> {
    running: Option<&'a Running>,
    why: StartWhy,
    sun_w: Option<f64>,
    spare: f64,
    soc: f64,
    day_low: f64,
    no_battery: bool,
    grid_on: bool,
    grid_carries: bool,
    drain: Option<f64>,
    refills: bool,
    up: Option<f64>,
    down: Option<f64>,
    back_after: Option<NaiveDateTime>,
}

/// The family's fixed rule by day while the water isn't hot: once the sun is
/// up the geyser goes on at its lowest level whatever the source; it steps up
/// only while the sun left today still refills the battery, and a drain never
/// takes the lowest level off. What the battery can't refill is the grid's, in
/// Solar mode.
fn day_start_rule(rule: &DayStart, config: &AutomationConfig) -> Verdict {
    let levels = geyser_levels(config);
    let low = config.geyser_low_watts.min(config.geyser_high_watts);
    let verdict = |phase: LoadPhase, note: String, watts: Option<f64>| Verdict { phase, note, watts, slot: None };
    let Some(running) = rule.running else {
        if let Some(after) = rule.back_after {
            return verdict(
                LoadPhase::Waiting,
                format!("Switched off for the inverter's sake; it tries again at {}.", clock_time(after)),
                None,
            );
        }
        if !rule.grid_on && rule.spare < low {
            return verdict(
                LoadPhase::Waiting,
                "The grid is off (load-shedding): the geyser waits until the sun alone can carry it, so the battery stays for the house.".into(),
                None,
            );
        }
        let reason = match rule.why {
            StartWhy::OnNow => "You said On now".to_string(),
            _ => format!("The sun is up (about {:.0} W)", rule.sun_w.unwrap_or_default()),
        };
        let source = match (rule.grid_on, rule.no_battery) {
            (true, true) => " The grid covers what the sun doesn't.",
            (true, false) => " The battery lends only what the sun can refill; the grid covers the rest.",
            _ => "",
        };
        return verdict(LoadPhase::Ready, format!("{reason}: the geyser goes on at {}.{source}", level_text(low, config)), Some(low));
    };
    if !rule.grid_on && rule.drain.is_some() {
        let drain = rule.drain.unwrap_or_default();
        let down = turn_down_for_drain(running, drain, config);
        return Verdict { note: format!("Load-shedding. {}", down.note), ..down };
    }
    if rule.soc < rule.day_low && !rule.grid_carries {
        return verdict(LoadPhase::Stop, format!("The battery is down to {:.0}%: geyser off until it recovers.", rule.soc), None);
    }
    if let Some(drain) = rule.drain.filter(|_| !rule.refills) {
        if running.watts > low + 1.0 {
            let level = levels.iter().copied().find(|level| *level <= running.watts - drain && *level < running.watts - 1.0).unwrap_or(low);
            return verdict(
                LoadPhase::Stop,
                format!("The battery is draining {drain:.0} W: geyser down to {}. {} stays on; the grid covers the rest.", level_text(level, config), level_text(low, config)),
                Some(level),
            );
        }
        return verdict(
            LoadPhase::Running,
            format!("Heating at {}. The battery can't refill what it lends, so Solar mode: the grid covers the rest.", level_text(running.watts, config)),
            None,
        );
    }
    if let Some(down) = rule.down {
        return verdict(
            LoadPhase::Stop,
            format!("The sun hasn't carried {} for a while: geyser down to {}.", level_text(running.watts, config), level_text(down, config)),
            Some(down),
        );
    }
    if let Some(up) = rule.up {
        return verdict(
            LoadPhase::Running,
            format!("The sun left today refills the battery: geyser up to {}.", level_text(up, config)),
            Some(up),
        );
    }
    verdict(LoadPhase::Running, format!("Heating at {} until the thermostat cuts out.", level_text(running.watts, config)), None)
}

/// Why a geyser with no battery behind it waits on a cloudy morning, and what the family was asked.
fn cloudy_note(sun_w: Option<f64>, asked_at: Option<NaiveDateTime>, config: &AutomationConfig) -> String {
    let low = config.geyser_low_watts.min(config.geyser_high_watts);
    if asked_at.is_none() && sun_w.is_none() {
        return "Reading the sun before deciding.".into();
    }
    match asked_at {
        Some(at) => format!("Cloudy: asked you at {}. It heats once the sun has {low:.0} W to spare, or when you say On now.", at.format("%-I:%M")),
        None => format!(
            "Cloudy so far (sun about {:.0} W, needs {low:.0} W spare). It asks you at {}:{:02} if you need the geyser; it heats on spare sun, or when you say On now.",
            sun_w.unwrap_or_default(),
            CLOUDY_FIRST_ASK.0,
            CLOUDY_FIRST_ASK.1
        ),
    }
}

fn burst_start(today: NaiveDate, index: usize) -> NaiveDateTime {
    at_hour(today, RAINY_BURST_HOURS[index])
}

fn burst_hours_text() -> String {
    let hours: Vec<String> = RAINY_BURST_HOURS.iter().map(|hour| (if hour % 12 == 0 { 12 } else { hour % 12 }).to_string()).collect();
    match hours.split_last() {
        Some((last, [])) => format!("{last} PM"),
        Some((last, first)) => format!("{} and {last} PM", first.join(", ")),
        None => String::new(),
    }
}

fn open_burst(slots: &[BurstSlot; 3], now: NaiveDateTime, end: NaiveDateTime) -> Option<usize> {
    (0..slots.len()).find(|&index| {
        let start = burst_start(now.date(), index);
        let slot = &slots[index];
        !slot.closed && now >= start && now < end && (slot.heated_s > 0.0 || now < start + Duration::minutes(BURST_WINDOW_MINUTES))
    })
}

fn next_burst(slots: &[BurstSlot; 3], now: NaiveDateTime) -> Option<NaiveDateTime> {
    (0..slots.len())
        .filter(|&index| !slots[index].closed)
        .map(|index| burst_start(now.date(), index))
        .filter(|start| *start > now)
        .min()
}

fn replace_bursts(slots: &mut [BurstSlot; 3], now: NaiveDateTime) {
    for (index, slot) in slots.iter_mut().enumerate() {
        let start = burst_start(now.date(), index);
        if !slot.closed && now >= start - Duration::minutes(HOLD_REPLACES_BURST_MINUTES) && now < start + Duration::minutes(BURST_WINDOW_MINUTES) {
            slot.closed = true;
        }
    }
}

#[cfg(test)]
fn heated_minutes(slot: &BurstSlot) -> i64 {
    (slot.heated_s / 60.0).floor() as i64
}

struct Rainy<'a> {
    slots: &'a [BurstSlot; 3],
    run: Option<usize>,
    now: NaiveDateTime,
    grid_on: bool,
    sun_w: Option<f64>,
    end: NaiveDateTime,
}

/// A day without sun: the 800 W element heats on the grid from set times, with
/// no question to the family, each run until the thermostat cuts out. A run
/// still going at the next start time is the same run. Returns what the
/// geyser should do now and the run a switch-on would start.
fn rainy_verdict(rule: &Rainy, config: &AutomationConfig) -> (Verdict, Option<usize>) {
    let low = config.geyser_low_watts.min(config.geyser_high_watts);
    let verdict = |phase: LoadPhase, note: String, watts: Option<f64>| Verdict { phase, note, watts, slot: None };
    let plan = format!("heating on the grid from {} until the thermostat cuts out", burst_hours_text());
    let stops = clock_time(rule.end);
    if let Some(index) = rule.run {
        let slot = &rule.slots[index];
        let off = if slot.closed {
            verdict(LoadPhase::Stop, format!("It's {stops}: the house moves to the battery, so the geyser goes off."), None)
        } else if !rule.grid_on {
            verdict(
                LoadPhase::Stop,
                format!("The grid is off (load-shedding): heating paused. It carries on when the grid is back, until the thermostat cuts out or {stops}."),
                None,
            )
        } else {
            verdict(LoadPhase::Running, "Rainy day: heating on the grid until the thermostat cuts out.".into(), None)
        };
        return (off, None);
    }
    if let Some(index) = open_burst(rule.slots, rule.now, rule.end) {
        let slot = &rule.slots[index];
        let resumed = slot.heated_s > 0.0;
        if !rule.grid_on {
            let note = if resumed {
                format!("The grid is off (load-shedding): the heating waits and carries on when the grid is back, until the thermostat cuts out or {stops}.")
            } else {
                let until = burst_start(rule.now.date(), index) + Duration::minutes(BURST_WINDOW_MINUTES);
                format!("The grid is off (load-shedding): the heating waits and starts when the grid is back, until {}.", clock_time(until))
            };
            return (verdict(LoadPhase::Waiting, note, None), None);
        }
        let note = if resumed {
            "Rainy day: heating on the grid again until the thermostat cuts out.".to_string()
        } else {
            "Rainy day: heating on the grid now, until the thermostat cuts out.".to_string()
        };
        return (verdict(LoadPhase::Ready, note, Some(low)), Some(index));
    }
    match next_burst(rule.slots, rule.now) {
        Some(next) => {
            let lead = if (rule.now.hour(), rule.now.minute()) < CLOUDY_FIRST_ASK {
                format!("Cloudy so far (sun about {:.0} W, needs {low:.0} W). If it stays cloudy: ", rule.sun_w.unwrap_or_default())
            } else {
                "Rainy day: ".to_string()
            };
            (verdict(LoadPhase::Waiting, format!("{lead}{plan}. Next: {}.", clock_time(next)), None), None)
        }
        None => (verdict(LoadPhase::Waiting, "Rainy day: today's heating is over.".into(), None), None),
    }
}

/// An element the family switched on by hand heats on: by day until the
/// thermostat cuts out (a sunny day's run ends at sunset, a rainy day's at the
/// backstop hour), at night for one half hour. A grid cut with the battery
/// below the day floor takes it off sooner.
fn hold_verdict(holds: &[Hold], running: Option<&Running>, soc: Option<f64>, grid_on: bool, now: NaiveDateTime, ends: Option<(NaiveDateTime, &str)>, config: &AutomationConfig) -> Option<Verdict> {
    let running = running?;
    let on = geyser_elements(running.watts, config)?;
    let is_on = |button: Button| match button {
        Button::W800 => on.0,
        Button::W1200 => on.1,
        _ => false,
    };
    let held: Vec<&Hold> = holds.iter().filter(|hold| is_on(hold.button)).collect();
    if held.is_empty() {
        return None;
    }
    let cut = !grid_on && soc.is_some_and(|soc| soc < config.day_low_soc);
    let over = ends.filter(|(end, _)| now >= *end);
    let off: Vec<Button> = held
        .iter()
        .filter(|hold| if hold.day { cut || over.is_some() } else { hold.done() || cut })
        .map(|hold| hold.button)
        .collect();
    let verdict = |phase: LoadPhase, note: String, watts: Option<f64>| Some(Verdict { phase, note, watts, slot: None });
    if off.is_empty() {
        if held.iter().all(|hold| hold.day) {
            return verdict(LoadPhase::Running, "On by hand until the water is hot.".into(), None);
        }
        let left = held.iter().map(|hold| (HOLD_HEAT_MINUTES * 60) as f64 - hold.heated_s).fold(f64::MAX, f64::min).max(0.0);
        return verdict(LoadPhase::Running, format!("You switched it on · off at {}.", clock_time(now + Duration::seconds(left as i64))), None);
    }
    let remaining = (on.0 && !off.contains(&Button::W800), on.1 && !off.contains(&Button::W1200));
    let level: f64 = [(remaining.0, config.geyser_low_watts), (remaining.1, config.geyser_high_watts)].iter().filter(|(on, _)| *on).map(|(_, watts)| watts).sum();
    let note = if cut {
        format!("The grid is off and the battery is down to {:.0}%: switching what you switched on off to save the battery.", soc.unwrap_or_default())
    } else if let Some((_, why)) = over {
        format!("{why}: switching what you switched on off.")
    } else {
        format!("{HOLD_HEAT_MINUTES} min of heating done: switching what you switched on off.")
    };
    verdict(LoadPhase::Stop, note, (level > 0.0).then_some(level))
}

struct NightRule<'a> {
    running: Option<&'a Running>,
    needed: bool,
    now: NaiveDateTime,
    start: NaiveDateTime,
    ready: NaiveDateTime,
    cap: NaiveDateTime,
    grid_on: bool,
    solar_mode: bool,
}

/// At night the geyser heats only when the day didn't get the water hot: on
/// the grid at the low level, timed to finish near morning, and never from
/// the battery.
fn night_rule(rule: &NightRule, config: &AutomationConfig) -> Option<Verdict> {
    if !rule.needed || rule.now >= rule.cap {
        return None;
    }
    let low = config.geyser_low_watts.min(config.geyser_high_watts);
    let level = level_text(low, config);
    let (start, ready) = (clock_time(rule.start), clock_time(rule.ready));
    let verdict = |phase: LoadPhase, note: String, watts: Option<f64>| Some(Verdict { phase, note, watts, slot: None });
    if rule.now < rule.start {
        return match rule.running {
            Some(_) => verdict(LoadPhase::Stop, format!("Off until {start}: it heats on the grid from then so the water is hot by {ready}."), None),
            None => verdict(LoadPhase::Waiting, format!("Not hot today: it heats on the grid at {level} from {start} so the water is hot by {ready}."), None),
        };
    }
    match rule.running {
        Some(_) if !rule.grid_on => verdict(
            LoadPhase::Stop,
            "The grid is off (load-shedding): geyser off so the battery stays for the house. It goes back on when the grid returns.".into(),
            None,
        ),
        None if !rule.grid_on => verdict(
            LoadPhase::Waiting,
            "Heating is due, but the grid is off (load-shedding): it starts when the grid returns, so the battery isn't used.".into(),
            None,
        ),
        Some(_) if !rule.solar_mode => {
            verdict(LoadPhase::Stop, "The inverter is running the house from the battery: geyser off until it's back on Solar mode.".into(), None)
        }
        None if !rule.solar_mode => verdict(
            LoadPhase::Waiting,
            "Heating is due, but the inverter is running the house from the battery: it starts once Solar mode is back, so the battery isn't used.".into(),
            None,
        ),
        Some(running) if running.watts > low + 1.0 => verdict(LoadPhase::Stop, format!("At night the geyser heats at {level} only."), Some(low)),
        Some(_) => verdict(
            LoadPhase::Running,
            format!("Heating on the grid at {level} so the water is hot by {ready}; it stops when the thermostat cuts out."),
            None,
        ),
        None => verdict(LoadPhase::Ready, format!("The water didn't get hot today: heating on the grid at {level} now so it's hot by {ready}."), Some(low)),
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum GridShare {
    Unknown,
    Sun,
    Grid { pv: f64, load: f64, share: f64 },
}

fn grid_share(pv_w: Option<f64>, load_w: Option<f64>, battery_w: Option<f64>, no_battery: bool) -> GridShare {
    let (Some(pv), Some(load)) = (pv_w, load_w) else {
        return GridShare::Unknown;
    };
    let discharge = match battery_w {
        Some(watts) => (-watts).max(0.0),
        None if no_battery => 0.0,
        None => return GridShare::Unknown,
    };
    let share = load - pv - discharge;
    if share > GRID_SHARE_MARGIN_W { GridShare::Grid { pv, load, share } } else { GridShare::Sun }
}

fn join_loads(names: Vec<String>) -> String {
    let mut unique: Vec<String> = Vec::new();
    for name in names {
        if !unique.contains(&name) {
            unique.push(name);
        }
    }
    match unique.as_slice() {
        [] => "the loads on now".to_string(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn grid_note(pv: f64, load: f64, share: f64) -> String {
    let how = if share > load / 2.0 { "Mostly" } else { "Partly" };
    format!(
        "{how} on the grid: the panels give {pv:.0} W and the house uses {load:.0} W, so about {:.0} W comes from the grid.",
        (share / 10.0).round() * 10.0
    )
}

/// With the battery full and not draining, the sun is carrying everything
/// that is on, so nothing running is told to come off or go down, and a
/// load that is due doesn't need the grid. When the grid feeds part of the
/// house the load stays as it is, with a note saying so.
fn sun_carries(verdict: Verdict, running_w: Option<f64>, carried: bool, grid: GridShare) -> Verdict {
    if !carried {
        return verdict;
    }
    match (verdict.phase, running_w) {
        (LoadPhase::Stop, Some(watts)) => Verdict {
            phase: LoadPhase::Running,
            note: match grid {
                GridShare::Sun => "The battery is full and not draining: the sun is carrying it.".into(),
                GridShare::Grid { pv, load, share } => grid_note(pv, load, share),
                GridShare::Unknown => "The battery is full and not draining: leaving it on.".into(),
            },
            watts: Some(watts),
            slot: verdict.slot,
        },
        (LoadPhase::Ready, None) if grid == GridShare::Sun && verdict.slot.as_ref().is_some_and(|slot| slot.topped_up) => Verdict {
            note: "The battery is full, so the sun has more to give than the panels show: switch it on now.".into(),
            ..verdict
        },
        _ => verdict,
    }
}

/// A load already on while the battery still charges: the sun carries both,
/// so it isn't switched off as long as the battery still fills today.
/// Without a battery reading there's nothing to judge on, so a load already
/// on is left alone rather than switched off on a guess.
fn sun_covers(verdict: Verdict, running_w: Option<f64>, full_at: Option<NaiveDateTime>, no_reading: bool) -> Verdict {
    match (verdict.phase, running_w, full_at) {
        (LoadPhase::Stop, Some(watts), Some(full_at)) if verdict.watts.is_none() => Verdict {
            phase: LoadPhase::Running,
            note: format!("The battery is still charging and fills by about {}.", clock_time(full_at)),
            watts: Some(watts),
            slot: verdict.slot,
        },
        (LoadPhase::Stop, Some(watts), None) if no_reading && verdict.watts.is_none() => Verdict {
            phase: LoadPhase::Running,
            note: "No battery reading just now: leaving it on until the next one.".into(),
            watts: Some(watts),
            slot: verdict.slot,
        },
        _ => verdict,
    }
}

struct SunNow {
    /// Sun now beyond the usual house and the other loads that are running.
    spare: f64,
    full: bool,
    draining: bool,
    /// The house load is what the app knows about: no big load it can't place,
    /// such as a geyser switched on by hand that it hasn't seen yet.
    explained: bool,
    /// Long enough since the last press, and since the last step down, to try a level up.
    step_up_ok: bool,
}

/// The ESP32 geyser takes sun that nothing running is using: with the battery
/// full it comes on at the biggest level the spare sun covers instead of
/// waiting for loads the family hasn't switched on, and it stays on while the
/// sun carries it and the battery isn't draining.
fn sun_for_geyser(verdict: Verdict, sun: &SunNow, running: Option<&Running>, config: &AutomationConfig) -> Verdict {
    let reach = sun.spare + GEYSER_LEND_W;
    match running {
        None if sun.full && sun.explained && matches!(verdict.phase, LoadPhase::Waiting | LoadPhase::Skipped | LoadPhase::Ready) => {
            match geyser_levels(config).into_iter().find(|level| *level <= reach) {
                Some(level) if verdict.phase != LoadPhase::Ready || verdict.watts.is_none_or(|watts| level > watts + 1.0) => Verdict {
                    phase: LoadPhase::Ready,
                    note: format!(
                        "The battery is full and the sun gives about {:.0} W spare: geyser on at {}, a level down if the battery starts draining.",
                        sun.spare,
                        level_text(level, config)
                    ),
                    watts: Some(level),
                    slot: None,
                },
                _ => verdict,
            }
        }
        Some(running) if verdict.phase == LoadPhase::Running && sun.full && !sun.draining && sun.step_up_ok => {
            let up = geyser_levels(config).into_iter().filter(|level| *level > running.watts + 1.0 && *level <= reach).reduce(f64::min);
            match up {
                Some(level) => Verdict {
                    phase: LoadPhase::Running,
                    note: format!("The battery is full and not draining, and the spare sun covers it: geyser up to {}.", level_text(level, config)),
                    watts: Some(level),
                    slot: None,
                },
                None => verdict,
            }
        }
        Some(running) if verdict.phase == LoadPhase::Stop && !sun.draining && running.watts <= sun.spare + GEYSER_SUN_DRAIN_W => Verdict {
            phase: LoadPhase::Running,
            note: format!("The spare sun covers it at {} and the battery isn't draining.", level_text(running.watts, config)),
            watts: Some(running.watts),
            slot: None,
        },
        _ => verdict,
    }
}

/// The hot geyser's one evening top-up: on at the biggest level the spare sun
/// alone covers, only with the battery full and nothing big on.
fn reheat_verdict(sun: &SunNow, heated_at: NaiveDateTime, busy: bool, config: &AutomationConfig) -> Verdict {
    let level = geyser_levels(config).into_iter().find(|level| *level <= sun.spare);
    match level {
        Some(level) if sun.full && sun.explained && !sun.draining && !busy => Verdict {
            phase: LoadPhase::Ready,
            note: format!(
                "Hot since {}, cooling since: topping it up at {} on about {:.0} W of spare sun so the water lasts till morning.",
                clock_time(heated_at),
                level_text(level, config),
                sun.spare
            ),
            watts: Some(level),
            slot: None,
        },
        _ => Verdict {
            phase: LoadPhase::Waiting,
            note: format!(
                "Hot since {}. Tops it up once more when the battery is full, nothing big is on and the spare sun covers {}.",
                clock_time(heated_at),
                level_text(config.geyser_low_watts.min(config.geyser_high_watts), config)
            ),
            watts: None,
            slot: None,
        },
    }
}

/// What a planned or running load should do now: run (Ready), keep going,
/// wait for its slot, or come off (Stop) because the sun can't carry it.
fn judge(slot: Option<&Slot>, running: Option<&Running>, now: NaiveDateTime) -> (LoadPhase, Option<f64>) {
    let current = slot.filter(|slot| slot.start <= now + Duration::minutes(1) && now < slot.end);
    match (current, running) {
        (Some(slot), Some(running)) if slot.watts < running.watts - 1.0 => (LoadPhase::Stop, Some(slot.watts)),
        (Some(_), Some(running)) => (LoadPhase::Running, Some(running.watts)),
        (Some(slot), None) => (LoadPhase::Ready, Some(slot.watts)),
        (None, Some(_)) => (LoadPhase::Stop, None),
        (None, None) if slot.is_some() => (LoadPhase::Waiting, slot.map(|s| s.watts)),
        (None, None) => (LoadPhase::Skipped, None),
    }
}

struct Notices<'a> {
    now: NaiveDateTime,
    repeat: Duration,
    rows: &'a mut BTreeMap<LoadKind, RowMemory>,
    out: Vec<Notice>,
}

impl Notices<'_> {
    /// Ready repeats every `repeat`; Stop only once it has held a while, so a
    /// passing cloud doesn't send "switch off", then "switch on" again.
    fn track(&mut self, kind: LoadKind, title: &'static str, phase: LoadPhase, message: &str, quiet: bool, repeat: Duration) {
        let now = self.now;
        let repeat = if repeat > Duration::zero() { repeat } else { self.repeat };
        let row = self.rows.entry(kind).or_default();
        let entered = row.phase != phase;
        row.phase = phase;
        match phase {
            LoadPhase::Ready => {
                row.stop_since = None;
                if entered {
                    row.ready_at = Some(now);
                }
                let after_stop = row.last_stop_at.is_none_or(|at| now - at >= Duration::minutes(READY_AFTER_STOP_MINUTES));
                let due = row.last_reminded_at.is_none_or(|at| entered || now - at >= repeat);
                if due && after_stop {
                    row.last_reminded_at = Some(now);
                    if !quiet {
                        self.out.push(Notice::action(title, message.to_string()));
                    }
                }
            }
            LoadPhase::Stop => {
                let since = *row.stop_since.get_or_insert(now);
                let held = now - since >= Duration::minutes(STOP_NOTIFY_AFTER_MINUTES);
                let due = row.last_stop_at.is_none_or(|at| now - at >= repeat);
                if held && due {
                    row.last_stop_at = Some(now);
                    row.last_reminded_at = Some(now);
                    if !quiet {
                        self.out.push(Notice::action(title, message.to_string()));
                    }
                }
            }
            _ => row.stop_since = None,
        }
    }
}

fn geyser_need_wh(memory: &LoadsMemory, config: &AutomationConfig, running: bool) -> f64 {
    let low = config.geyser_low_watts.min(config.geyser_high_watts);
    if memory.geyser_heated_at.is_some() {
        return if running { low * GEYSER_TOP_UP_MINUTES as f64 / 60.0 } else { 0.0 };
    }
    (config.geyser_daily_kwh * 1000.0 - memory.geyser_delivered_wh).max(low * MIN_RUN_MINUTES as f64 / 60.0)
}

fn next_days(input: &LoadsInput, house_kwh: f64, battery_kwh: f64, cooking_anchor: Option<NaiveDate>) -> Vec<EvDayRow> {
    let Some(forecast) = input.forecast else {
        return Vec::new();
    };
    let config = input.config;
    let today = input.now.date();
    let water_kwh = if config.water_reminder_enabled { config.water_motor_watts * config.water_run_minutes as f64 / 60_000.0 } else { 0.0 };
    let every = i64::from(config.hotplate_every_days);
    let cooking = |date: NaiveDate| cooking_anchor.is_some_and(|anchor| date > anchor && (date - anchor).num_days() % every == 0);
    forecast
        .daily
        .iter()
        .filter(|day| day.date > today && day.date <= today + Duration::days(3))
        .map(|day| {
            let pv = day
                .radiation_kwh_m2
                .filter(|_| config.pv_array_watts > 0.0)
                .map(|kwh_m2| kwh_m2 * config.pv_array_watts / 1000.0 * input.pv_ratio);
            let cooking_day = cooking(day.date);
            let hotplate_kwh = if cooking_day { config.hotplate_watts * config.hotplate_hours / 1000.0 } else { 0.0 };
            EvDayRow {
                date: day.date.format("%a %d %b").to_string(),
                relative: if day.date == today + Duration::days(1) { "tomorrow".into() } else { day.date.format("%A").to_string() },
                radiation_kwh_m2: day.radiation_kwh_m2.map(|v| (v * 10.0).round() / 10.0),
                sunshine_h: day.sunshine_h.map(|v| (v * 10.0).round() / 10.0),
                cloud_pct: forecast_cloud(forecast, day.date),
                rain_prob_pct: day.rain_prob_pct,
                expected_pv_kwh: pv.map(|v| (v * 10.0).round() / 10.0),
                cooking_day,
                expected_spare_kwh: pv.map(|v| ((v - house_kwh - battery_kwh - water_kwh - hotplate_kwh).max(0.0) * 10.0).round() / 10.0),
            }
        })
        .collect()
}

fn forecast_cloud(forecast: &Forecast, date: NaiveDate) -> Option<f64> {
    let clouds: Vec<f64> = forecast
        .hourly
        .iter()
        .filter(|h| h.at.date() == date && (9..=16).contains(&h.at.hour()))
        .filter_map(|h| h.cloud_pct)
        .collect();
    (!clouds.is_empty()).then(|| (clouds.iter().sum::<f64>() / clouds.len() as f64).round())
}

pub fn step(memory: &mut LoadsMemory, input: &LoadsInput) -> LoadsStep {
    let config = input.config;
    let now = input.now;
    let today = now.date();
    memory.new_day(today);
    if memory.geyser_heated_at.is_some() && memory.last_hot_at != memory.geyser_heated_at && !memory.hot_plausible(now, config) {
        tracing::info!("loads: dropping a 'hot' mark with only {:.1} kWh behind it", memory.geyser_delivered_wh / 1000.0);
        memory.geyser_heated_at = None;
    }
    let mut result = LoadsStep::default();
    memory.geyser.in_day = input.daytime && now < input.sunset;
    memory.geyser.smart_load_on = input.smart_load_on;
    memory.geyser.grid_off = input.grid_on == Some(false);
    if input.resume || memory.held_until(now).is_none() {
        memory.resume_hold();
    }
    let stale_reading = memory.detector.last.is_some_and(|(at, _)| now - at > Duration::minutes(MAX_GAP_MINUTES));

    let elapsed_h = memory.last_at.map_or(0.0, |at| (now - at).num_seconds().clamp(0, MAX_GAP_MINUTES * 60) as f64 / 3600.0);
    memory.last_at = Some(now);
    if let Some(running) = memory.detector.running(LoadKind::Geyser) {
        memory.geyser_delivered_wh += running.watts * elapsed_h;
        let seconds = elapsed_h * 3600.0;
        let mut finished = false;
        for hold in &mut memory.holds {
            let before = hold.done();
            hold.heated_s += seconds;
            finished |= !before && hold.done() && !hold.day;
        }
        if finished {
            replace_bursts(&mut memory.geyser.bursts, now);
        }
        if let Some(slot) = memory.geyser.burst_run.and_then(|index| memory.geyser.bursts.get_mut(index)) {
            slot.heated_s += seconds;
        }
    }
    let holds_wanted = config.geyser_enabled && config.geyser_planned_on(today);
    let drawing_w = memory.detector.running(LoadKind::Geyser).map(|running| running.watts);
    memory.holds.retain(|hold| {
        let age = now - hold.since;
        holds_wanted
            && match drawing_w {
                Some(watts) => {
                    age < Duration::minutes(HOLD_CHECK_MINUTES)
                        || geyser_elements(watts, config).is_none_or(|on| if hold.button == Button::W800 { on.0 } else { on.1 })
                }
                None => hold.heated_s <= 0.0 && age < Duration::minutes(HOLD_START_MINUTES),
            }
    });
    let ev_was = memory.ev.soc.clone();
    let expected = memory.expected(now);
    let esp32 = config.geyser_auto_control && !config.geyser_esp32_host.is_empty();
    let pressed_lately = |at: Option<NaiveDateTime>| at.is_some_and(|at| now - at <= Duration::minutes(GEYSER_FREE_MINUTES));
    let off_known = memory.geyser.off_known_at.is_some_and(|at| {
        (!input.daytime || now >= input.sunset) && now - at < Duration::hours(OFF_KNOWN_HOURS) && input.geyser_heard_at.is_none_or(|heard| heard <= at)
    });
    let selected_w = memory
        .selected_on()
        .filter(|_| memory.detector.running(LoadKind::Geyser).is_none() && !memory.geyser_unsure())
        .map(|selected| element_watts(selected, config));
    let belief_settled = esp32
        && memory.geyser.in_day
        && !memory.geyser.unknown
        && !memory.elements.unsure
        && memory.detector.running(LoadKind::Geyser).is_some()
        && memory.geyser.pending.is_none()
        && memory.geyser.check.as_ref().is_none_or(|check| check.state != CheckState::Checking);
    let press_window = |at: Option<NaiveDateTime>| !belief_settled && pressed_lately(at);
    let family_remote_lately = pressed_lately(if belief_settled {
        input.geyser_heard_at.filter(|heard| memory.geyser.last_sent_at.is_none_or(|sent| (*heard - sent).num_seconds().abs() > OWN_ECHO_SECONDS))
    } else {
        input.geyser_heard_at
    });
    let pressed_or_heard = !off_known
        && (!esp32
        || memory.geyser.pending.is_some()
        || press_window(memory.geyser.last_sent_at)
        || family_remote_lately
        || input.edits.iter().any(|edit| edit.load == LoadKind::Geyser && edit.state == EditState::On)
        || memory.pinned_on(LoadKind::Geyser, now, input.load_w));
    let reheat_w = selected_w.filter(|_| !off_known && !pressed_or_heard);
    let geyser_free = pressed_or_heard || reheat_w.is_some();
    let options: Vec<(LoadKind, Vec<f64>)> = load_options(config)
        .into_iter()
        .filter_map(|(kind, levels)| match kind {
            LoadKind::Geyser if !geyser_free && memory.detector.running(kind).is_some() => Some((kind, Vec::new())),
            LoadKind::Geyser if !geyser_free => None,
            LoadKind::Geyser if !pressed_or_heard => Some((kind, reheat_w.into_iter().collect())),
            _ => Some((kind, levels)),
        })
        .collect();
    let mut infos: Vec<Notice> = Vec::new();
    if let Some(fired) = &input.auto_off {
        memory.auto_off_fired(fired, now, &mut infos);
    }
    if let Some(heard) = input.geyser_heard_at {
        if let Some(button) = memory.heard_remote(heard, input.geyser_heard_button, now).filter(|_| holds_wanted) {
            memory.holds.retain(|hold| hold.button != button);
            memory.holds.push(Hold { button, since: heard, heated_s: 0.0, day: memory.geyser.in_day, own: false });
        }
    }

    match input.answer {
        Some(LoadsAnswer::HotplateDone) => end_hotplate(memory),
        Some(LoadsAnswer::GeyserOnNow) => {
            memory.release_hold();
            memory.geyser.on_now = true;
        }
        Some(answer) if memory.hotplate.asking.is_some() => {
            let asked_w = memory.hotplate.asking.as_ref().map(|ask| ask.step_w);
            answer_hotplate(memory, answer == LoadsAnswer::Yes, now, (input.typical_load)(now.hour()).unwrap_or(0.0));
            if answer == LoadsAnswer::No {
                memory.geyser.not_hotplate = asked_w.map(|watts| (now, watts));
            }
        }
        Some(answer) => memory.answer_ai(answer == LoadsAnswer::Yes, now),
        None => {}
    }
    let mut corrected = false;
    for edit in input.edits {
        if let (LoadKind::Hotplate, EditState::On, Some(load)) = (edit.load, edit.state, input.load_w) {
            let picked = edit.watts.filter(|watts| *watts > 0.0).unwrap_or(config.hotplate_watts);
            infos.extend(memory.hotplate_pick_evidence(picked, load, now));
        }
        let before = (edit.load == LoadKind::Geyser).then(|| memory.before_correction(now));
        memory.apply_edit(edit, now, input.load_w, config);
        if let Some(before) = before {
            corrected = true;
            memory.correct_geyser(edit, before, now, input.load_w, input.daytime && now < input.sunset, config);
        }
    }
    let cooked_today = input.hotplate_on == Some(today);
    let hotplate_skipped = input.hotplate_skip_on == Some(today);
    let in_hotplate_window =
        input.daytime && now >= at_hour(today, config.hotplate_start_hour) && now < at_hour(today, config.hotplate_end_hour);
    let holding = memory.hotplate.running.is_some() || memory.hotplate.asking.is_some();
    let may_ask = config.hotplate_enabled
        && !input.ai_available
        && in_hotplate_window
        && !hotplate_skipped
        && !cooked_today
        && memory.hotplate.declined_at.is_none_or(|at| now - at >= Duration::minutes(HOTPLATE_ASK_GAP_MINUTES));
    let fresh_reading = input.load_w.is_some() && input.load_w != memory.geyser.last_load_w;
    if let Some((then, watts)) = memory.geyser.idle_check.filter(|_| fresh_reading) {
        memory.geyser.idle_check = None;
        let load = input.load_w.unwrap_or(then);
        if then - load >= watts * IDLE_CHECK_SHARE {
            tracing::info!("loads: the geyser was still heating when taken as hot ({then:.0} → {load:.0} W) — not hot after all");
            if memory.last_hot_at == memory.geyser_heated_at {
                memory.last_hot_at = None;
            }
            memory.geyser_heated_at = None;
            memory.detector.last = Some((now, load));
            infos.push(Notice::info(
                GEYSER_TITLE,
                format!(
                    "The load fell by {:.0} W when the app switched the geyser's elements off, so it was still heating, not hot. Another load had stopped. The app will switch it back on.",
                    then - load
                ),
            ));
        }
    }
    memory.detector.sticky = (!geyser_free).then_some(LoadKind::Geyser);
    memory.detector.keep = memory.claim.map(|_| LoadKind::Geyser);
    let running_before_w = memory.detector.running_w();
    let unplaced_before = memory.detector.unplaced;
    let other_watts: Vec<f64> = memory.others.iter().map(|other| other.watts).collect();
    let known_step = |delta: f64| {
        if delta > 0.0 {
            input.appliances.iter().any(|known| (known.watts - delta).abs() <= tolerance(known.watts))
        } else {
            other_watts.iter().any(|watts| (delta + watts).abs() <= tolerance(*watts))
        }
    };
    let geyser_was = memory.detector.running(LoadKind::Geyser).cloned();
    let load_before = memory.detector.last.map(|(_, load)| load);
    let press_owns = input.load_w.filter(|_| fresh_reading).is_some_and(|load| press_explains(memory, load, config));
    let detector_before = press_owns.then(|| memory.detector.clone());
    let (mut changes, mut held) = match input.load_w {
        Some(load) => memory
            .detector
            .observe_holding(now, load, &options, &expected, |delta| !known_step(delta) && (holding || (may_ask && delta > 0.0))),
        None => (Vec::new(), None),
    };
    if let (Some(mut before), Some(load)) = (detector_before, input.load_w) {
        if held.is_some() || changes.iter().any(|change| change.kind() != LoadKind::Geyser) {
            before.last = Some((now, load));
            memory.detector = before;
            changes.clear();
            held = None;
        }
    }
    if let Some(held) = held.filter(|_| !holding) {
        tracing::info!("loads: unasked step of {:.0} W at {} — asking about the hotplate", held.delta, clock_time(now));
        memory.hotplate.asking = Some(HotplateAsk {
            at: now,
            base_w: (held.before_w - running_before_w).max(0.0),
            step_w: held.delta,
            change: held.change,
        });
        result.asks.push(Ask {
            title: HOTPLATE_TITLE,
            body: format!("A {:.1} kW load came on at {} — is it the hotplate?", held.delta / 1000.0, clock_time(now)),
            about: AskAbout::Loads,
        });
    }
    let fresh_load = input.load_w.filter(|_| fresh_reading);
    memory.split_rise(input, fresh_load, &mut changes, &mut infos);
    memory.settle_either(input, load_before, fresh_load, &mut changes, &mut infos);
    let guarded = config.geyser_enabled && (memory.geyser_unsure() || memory.selected_on().is_some() || memory.elements.hot);
    memory.geyser.name_guard = guarded.then_some((config.geyser_low_watts, config.geyser_high_watts));
    let outlasted = track_others(memory, unplaced_before, input.appliances, now, &mut result.learned);
    memory.check_reading_age(input);
    let asked_off = |memory: &LoadsMemory, kind: LoadKind| memory.rows.get(&kind).is_some_and(|row| row.phase == LoadPhase::Stop);
    let (geyser_asked_off, ev_asked_off) = (asked_off(memory, LoadKind::Geyser), asked_off(memory, LoadKind::Ev));
    for change in &changes {
        tracing::info!("loads: {change:?} at {}", clock_time(now));
        if let (Change::Stopped(LoadKind::Geyser, _) | Change::Lost(LoadKind::Geyser), Some(after)) = (change, memory.auto_off_settling(now)) {
            if memory.elements.selected != Some(after) {
                let unsure = memory.elements.unsure;
                memory.elements.set(after, now, "the ESP32's safety timer switched it off".into());
                memory.elements.unsure = unsure;
            }
            continue;
        }
        let evening_run = {
            let evening = &memory.geyser.topups.evening;
            input.topups.evening && evening.since.is_some() && !evening.done && !evening.yielded && now < topups::at(today, topups::EVENING_UNTIL)
        };
        if change.kind() == LoadKind::Geyser {
            memory.geyser.seen_change_at = Some(now);
            if matches!(change, Change::Started(..)) {
                memory.geyser.remote_off = None;
            }
        }
        match change {
            Change::Stopped(LoadKind::Geyser, _) | Change::Lost(LoadKind::Geyser)
                if !geyser_asked_off && memory.geyser.pending.is_none() && !memory.checking(now) =>
            {
                let watts = match change {
                    Change::Stopped(_, watts) => Some(*watts),
                    _ => None,
                };
                if !memory.drop_rejected(geyser_was.as_ref(), input) {
                    infos.extend(memory.geyser_dropped(watts, input, evening_run, stale_reading));
                }
            }
            Change::Stopped(LoadKind::Ev, _) if !ev_asked_off => {
                let estimate = ev_was.as_ref().map(|soc| soc.soc);
                if estimate.is_some_and(|soc| soc >= EV_FULL_GUESS_SOC) {
                    memory.ev.soc = Some(EvSoc { soc: 100.0, at: now, basis: SocBasis::Full });
                    infos.push(Notice::action(EV_TITLE, EV_FULL_MESSAGE.into()));
                }
            }
            Change::Started(LoadKind::Ev, _) => {
                if input.daytime {
                    memory.ev.finishing_on = Some(today);
                }
                if let Some(soc) = memory.ev.soc.as_mut() {
                    soc.at = now;
                }
                result.ev_read = Some(false);
            }
            _ => {}
        }
    }

    memory.geyser.left_w = memory.powered_left(input);
    give_up_on_outdated_off(memory, now, &mut infos);
    judge_press(memory, now, input.load_w.filter(|_| fresh_reading), config, &mut infos);
    infos.extend(memory.check_claim(input, input.load_w.filter(|_| fresh_reading)));

    let charging = memory.detector.running(LoadKind::Ev).is_some();
    if let Some(seen) = memory.update_ev_soc(input.ev_reading.as_ref(), charging, now, config) {
        memory.ev_charge_seen(seen, now, input.load_w, config);
    }

    let water_running = memory.detector.running(LoadKind::Water).cloned();
    let geyser_running = memory.detector.running(LoadKind::Geyser).cloned();
    let ev_running = memory.detector.running(LoadKind::Ev).cloned();
    let flexible_w: f64 = [&water_running, &geyser_running, &ev_running].iter().filter_map(|r| r.as_ref().map(|r| r.watts)).sum();
    for name in input.namings {
        name_load(memory, name, input, now, flexible_w, &mut result.learned, &mut infos);
    }
    let others_w: f64 = memory.others.iter().map(|other| other.watts).sum();
    let flexible_w = flexible_w + others_w;
    let hotplate_since = memory.hotplate.running.as_ref().map(|r| (r.since, r.base_w)).or(memory.hotplate.asking.as_ref().map(|a| (a.at, a.base_w)));
    if memory.hotplate.running.is_none() || input.load_w.zip(memory.hotplate.pick).is_some_and(|(load, (_, at_load))| (load - at_load).abs() >= MIN_STEP_W) {
        memory.hotplate.pick = None;
    }
    let hotplate_w = match (input.load_w, hotplate_since) {
        (Some(load), Some((_, base))) => Some(memory.hotplate.pick.map_or_else(|| (load - base - flexible_w).max(0.0), |(picked, _)| picked)),
        _ => None,
    };
    track_hotplate_off(memory, hotplate_w, now);
    let hotplate_active = memory.hotplate.running.is_some() || memory.hotplate.asking.is_some();
    let hotplate_w = hotplate_w.filter(|_| hotplate_active);
    let cooking_known_w = hotplate_w.filter(|_| memory.hotplate.running.is_some()).unwrap_or(0.0);
    memory.geyser.hidden_w = input.load_w.map_or(0.0, |load| (load - flexible_w - cooking_known_w - (input.typical_load)(now.hour()).unwrap_or(0.0)).max(0.0));
    let quiet = memory.geyser.pending.is_none() && !memory.checking(now) && !pressed_lately(memory.geyser.last_sent_at) && !pressed_lately(input.geyser_heard_at);
    if esp32 && config.geyser_enabled && config.geyser_planned_on(today) {
        let rise = input
            .load_w
            .zip(memory.geyser.last_load_w)
            .filter(|_| fresh_reading && !stale_reading && quiet && changes.is_empty() && !hotplate_active)
            .map(|(load, before)| (load - before, before))
            .filter(|(rise, _)| *rise >= MIN_STEP_W && (!known_step(*rise) || memory.may_be_geyser(*rise)))
            .filter(|(rise, _)| geyser_levels(config).into_iter().any(|level| (rise - level).abs() <= tolerance(level)));
        if let Some((since, watts, load)) = outlasted.zip(input.load_w).map(|((since, watts), load)| (since, watts, load)) {
            if geyser_elements(watts, config).is_some() && load >= watts - tolerance(watts) {
                memory.geyser.stranger.get_or_insert((since, watts, load - watts));
            }
        }
        memory.watch_stranger(rise, now, input);
    }
    memory.verify_restored(now, input, fresh_reading);

    let soc_ready = input.no_battery || input.soc.is_some();
    let battery_full = input.soc.is_some_and(|soc| soc >= FULL_SOC);
    let nearly_full_idle = input.soc.is_some_and(|soc| soc >= NEARLY_FULL_SOC) && input.charge_a.is_none_or(|amps| amps < NEARLY_FULL_IDLE_A);
    let charge_capped = match (input.charge_a, input.max_charge_a) {
        (Some(charge), Some(max)) => charge >= max * 0.9,
        _ => false,
    };
    let held_back = battery_full || charge_capped || nearly_full_idle;
    let battery_w = input.battery_w.or(input.pv_w.zip(input.load_w).map(|(pv, load)| pv - load));
    let carried = held_back && input.daytime && now < input.sunset && battery_w.is_none_or(|watts| watts >= -GEYSER_SUN_DRAIN_W);
    let grid = grid_share(input.pv_w, input.load_w, input.battery_w, input.no_battery);
    let forecast_pv = |at: NaiveDateTime| {
        if let Some(watts) = solar::curve_at(input.pv_curve, at + Duration::minutes(STEP_MINUTES) / 2) {
            return Some(watts);
        }
        let forecast = input.forecast?;
        (config.pv_array_watts > 0.0)
            .then(|| forecast.radiation_during(at))
            .flatten()
            .map(|radiation| radiation * config.pv_array_watts / 1000.0 * input.pv_ratio)
    };
    let importing = input.pv_w.zip(input.load_w).is_some_and(|(pv, load)| load > pv + PV_HELD_BACK_MARGIN_W);
    if input.no_battery && importing && geyser_running.is_some() {
        memory.geyser.import_since.get_or_insert(now);
    } else {
        memory.geyser.import_since = None;
    }
    let import_sustained = memory.geyser.import_since.is_some_and(|since| now - since >= Duration::minutes(GEYSER_DRAIN_GRACE_MINUTES));
    let cooling_off = memory.geyser.stepped_down_at.is_some_and(|at| now - at < Duration::minutes(GEYSER_UP_AFTER_DOWN_MINUTES));
    let pv_held_back = !cooling_off && if importing { geyser_running.is_some() && !import_sustained } else { true };
    let pv_now_w = match (input.pv_w, forecast_pv(now)) {
        (Some(live), Some(forecast)) if held_back || (input.no_battery && pv_held_back) => Some(live.max(forecast)),
        (Some(live), _) => Some(live),
        (None, forecast) => forecast,
    };
    let house_now_w = input.load_w.map(|load| (load - flexible_w - hotplate_w.unwrap_or(0.0)).max(0.0));
    if input.daytime && now < input.sunset {
        if let Some(watts) = pv_now_w {
            memory.geyser.sun_window.push((now, watts));
        }
    }
    memory.geyser.sun_window.retain(|(at, _)| now - *at <= Duration::minutes(SUN_UP_WINDOW_MINUTES));
    let sun_avg_w = (memory.geyser.sun_window.len() >= SUN_UP_MIN_READINGS)
        .then(|| memory.geyser.sun_window.iter().map(|(_, watts)| watts).sum::<f64>() / memory.geyser.sun_window.len() as f64);
    let geyser_draw_w = geyser_running.as_ref().map_or(0.0, |r| r.watts);
    if let Some((pv, load)) = pv_now_w.zip(input.load_w).filter(|_| input.daytime && now < input.sunset) {
        memory.geyser.spare_window.push((now, pv - (load - geyser_draw_w).max(0.0)));
    }
    memory.geyser.spare_window.retain(|(at, _)| now - *at <= Duration::minutes(SUN_UP_WINDOW_MINUTES));
    let spare_avg_w = (memory.geyser.spare_window.len() >= SUN_UP_MIN_READINGS)
        .then(|| memory.geyser.spare_window.iter().map(|(_, watts)| watts).sum::<f64>() / memory.geyser.spare_window.len() as f64);

    match (&water_running, memory.water_seen_since) {
        (Some(running), None) => memory.water_seen_since = Some(running.since),
        (None, Some(since)) => {
            memory.water_seen_since = None;
            if input.water_pending && now - since >= Duration::minutes(TANK_ASK_AFTER_MINUTES) {
                memory.water_ask = Some(now);
                result.asks.push(Ask {
                    title: crate::automation::water::TITLE,
                    body: format!("The motor stopped at {}. Is the tank full?", clock_time(now)),
                    about: AskAbout::Tank,
                });
            }
        }
        _ => {}
    }
    if !input.water_pending {
        memory.water_ask = None;
    }

    let ev_soc = memory.ev.soc.as_ref().map(|soc| soc.soc);
    if ev_soc.is_some_and(|soc| soc >= FULL_SOC) || memory.ev.finishing_on.is_some_and(|day| day != today) {
        memory.ev.finishing_on = None;
    }
    let ev_finishing = memory.ev.finishing_on == Some(today);
    let decision = memory.ev.decision.as_ref().filter(|d| d.at.date() == today).cloned();
    let geyser_done = input.geyser_done_on == Some(today);
    let geyser_season = config.geyser_planned_on(today);
    let tomorrow_geyser_kwh = if config.geyser_planned_on(today + Duration::days(1)) { config.geyser_daily_kwh } else { 0.0 };
    let geyser_need = if geyser_season && !geyser_done { geyser_need_wh(memory, config, geyser_running.is_some()) } else { 0.0 };
    let ev_skipped = input.ev_skip_on == Some(today) && ev_running.is_none();
    let ai_state = format!(
        "{}{geyser_done}{ev_skipped}{hotplate_skipped}{cooked_today}{}{}{}",
        input.water_pending,
        memory.geyser_heated_at.is_some(),
        input.geyser_skip_on == Some(today),
        ev_soc.map_or(-1.0, |soc| (soc / 5.0).round())
    );
    let ev_need_full = if config.ev_enabled && !ev_skipped { ev_soc.map_or(0.0, |soc| ev_need_wh(soc, config)) } else { 0.0 };
    let water_need = if input.water_pending || water_running.is_some() {
        config.water_motor_watts * config.water_run_minutes as f64 / 60.0
    } else {
        0.0
    };

    let sunset = input.sunset;
    let geyser_until = at_hour(today, config.geyser_end_hour).min(sunset);
    let hotplate_until = at_hour(today, config.hotplate_end_hour).min(sunset);
    let scheduled = input.hotplate_on.is_none_or(|last| (today - last).num_days() >= i64::from(config.hotplate_every_days));
    let cooking_day = config.hotplate_enabled && (hotplate_active || (!hotplate_skipped && (cooked_today || scheduled)));
    let hotplate_need = if let (true, Some((since, _))) = (hotplate_active, hotplate_since) {
        let watts = hotplate_w.unwrap_or(config.hotplate_watts).max(HOTPLATE_MIN_W);
        let elapsed_h = (now - since).num_seconds().max(0) as f64 / 3600.0;
        let hours = (config.hotplate_hours - elapsed_h).max(0.25);
        Some(Need {
            kind: LoadKind::Hotplate,
            levels: hotplate_levels(watts),
            need_wh: watts * hours,
            from: now,
            until: sunset,
            running_w: Some(watts),
            partial: false,
            session_h: Some(hours),
            required: false,
        })
    } else if cooking_day && !cooked_today && now < hotplate_until {
        Some(Need {
            kind: LoadKind::Hotplate,
            levels: hotplate_levels(config.hotplate_watts),
            need_wh: config.hotplate_watts * config.hotplate_hours,
            from: at_hour(today, config.hotplate_start_hour),
            until: hotplate_until,
            running_w: None,
            partial: false,
            session_h: Some(config.hotplate_hours),
            required: false,
        })
    } else {
        None
    };
    let geyser_first = geyser_first_reason(input);
    let geyser_skipped = input.geyser_skip_on == Some(today);
    let held_until = memory.held_until(now);
    let due_today = config.geyser_enabled
        && geyser_season
        && soc_ready
        && input.daytime
        && now < sunset
        && !geyser_done
        && memory.geyser_heated_at.is_none();
    let low_level = config.geyser_low_watts.min(config.geyser_high_watts);
    let sun_up = sun_avg_w.is_some_and(|watts| watts >= low_level);
    let sun_low = sun_avg_w.is_some_and(|watts| watts < low_level);
    let burst_run = memory.geyser.burst_run;
    let backstop = at_hour(today, config.night_start_hour);
    for (index, slot) in memory.geyser.bursts.iter_mut().enumerate() {
        let missed = now >= burst_start(today, index) + Duration::minutes(BURST_WINDOW_MINUTES) && burst_run != Some(index) && slot.heated_s <= 0.0;
        let merged = burst_run.is_some_and(|run| run < index) && now >= burst_start(today, index);
        if missed || merged || (now >= backstop && burst_run != Some(index)) {
            slot.closed = true;
        }
    }
    if let Some(slot) = memory.geyser.burst_run.and_then(|index| memory.geyser.bursts.get_mut(index)).filter(|_| now >= backstop) {
        slot.closed = true;
    }
    if !memory.holds.is_empty() {
        memory.geyser.burst_run = None;
    }
    for (index, slot) in memory.geyser.bursts.iter_mut().enumerate() {
        if !memory.holds.is_empty() && now >= burst_start(today, index) {
            slot.closed = true;
        }
    }
    if memory.geyser.burst_run.is_some() {
        let stopped = geyser_running.is_none() && memory.geyser.pending.is_none();
        if stopped || (sun_up && due_today && !geyser_skipped) {
            memory.geyser.burst_run = None;
        }
    }
    if sun_up && memory.geyser.burst_run.is_none() && memory.geyser.bursts.iter().all(|slot| slot.heated_s <= 0.0) {
        memory.geyser.burst_day = false;
    }
    let reheating_on_a_rainy_day = memory.geyser.burst_day && memory.elements.hot && geyser_running.is_some() && memory.holds.is_empty();
    if memory.geyser.burst_run.is_none() && reheating_on_a_rainy_day && due_today && !geyser_skipped && !input.no_battery && sun_low && held_until.is_none() {
        memory.geyser.burst_run = open_burst(&memory.geyser.bursts, now, backstop);
    }
    let burst_owned_run = memory.geyser.burst_run.is_some() && geyser_running.is_some();
    let rainy_plan = due_today && !geyser_skipped && !input.no_battery && !memory.geyser.on_now && sun_low;
    if rainy_plan {
        memory.geyser.burst_day = true;
    }
    let start_why = if !due_today || burst_owned_run {
        None
    } else if geyser_running.is_some() && !input.no_battery {
        Some(StartWhy::Running)
    } else if geyser_skipped || held_until.is_some() {
        None
    } else if memory.geyser.on_now {
        Some(StartWhy::OnNow)
    } else if input.no_battery {
        None
    } else if sun_up {
        Some(StartWhy::SunUp)
    } else {
        None
    };
    let grid_ok = input.grid_on != Some(false);
    let day_start_required = start_why.is_some() && !geyser_skipped && grid_ok;
    let geyser_level: Option<f64> = day_start_required.then(|| geyser_running.as_ref().map_or(low_level, |r| r.watts));
    let geyser_required: Option<String> = start_why.filter(|_| day_start_required).map(|why| match why {
        StartWhy::SunUp => "The sun is up: the geyser runs now, the battery lends only what the sun can refill and the grid covers the rest.".to_string(),
        StartWhy::OnNow if input.no_battery => "You said On now: the geyser runs now and the grid covers what the sun doesn't.".to_string(),
        StartWhy::OnNow => "You said On now: the geyser runs now, the battery lends only what the sun can refill and the grid covers the rest.".to_string(),
        StartWhy::Running => "The geyser is on: the battery lends only what the sun can refill and the grid covers the rest.".to_string(),
    });
    let cloudy_waiting = due_today
        && input.no_battery
        && !geyser_skipped
        && held_until.is_none()
        && start_why.is_none()
        && !(input.no_battery && (sun_up || geyser_running.is_some()));
    if memory.geyser.cloudy_asks == 0 {
        if let Some(saved) = input.geyser_asks.filter(|saved| saved.day == today) {
            memory.geyser.cloudy_asks = saved.count;
            memory.geyser.cloudy_asked_at = Some(saved.last_at);
        }
    }
    let cloudy_ask_due = cloudy_waiting
        && sun_avg_w.is_some()
        && (now.hour(), now.minute()) >= CLOUDY_FIRST_ASK
        && memory.geyser.cloudy_asks < CLOUDY_MAX_ASKS
        && memory.geyser.cloudy_asked_at.is_none_or(|at| now - at >= Duration::minutes(CLOUDY_ASK_GAP_MINUTES));
    if cloudy_ask_due {
        memory.geyser.cloudy_asks += 1;
        memory.geyser.cloudy_asked_at = Some(now);
        result.asks.push(Ask { title: GEYSER_TITLE, body: CLOUDY_QUESTION.into(), about: AskAbout::Geyser });
    }
    let needs_for = |charge: EvCharge, ev_wh: f64, ev_required: bool, geyser_level: Option<f64>| -> Vec<Need> {
        let ev = |priority: EvCharge| Need {
            kind: LoadKind::Ev,
            levels: vec![config.ev_charger_watts],
            need_wh: if charge == priority { ev_wh } else { 0.0 },
            from: now,
            until: sunset,
            running_w: ev_running.as_ref().map(|r| r.watts),
            partial: true,
            session_h: None,
            required: ev_required && priority == EvCharge::Yes,
        };
        let geyser = Need {
            kind: LoadKind::Geyser,
            levels: geyser_level.map_or_else(|| geyser_levels(config), |level| vec![level]),
            need_wh: geyser_need,
            from: if geyser_level.is_some() { now } else { at_hour(today, config.geyser_start_hour) },
            until: if geyser_level.is_some() { sunset } else { geyser_until },
            running_w: geyser_running.as_ref().map(|r| geyser_level.unwrap_or(r.watts)),
            partial: true,
            session_h: None,
            required: geyser_level.is_some(),
        };
        let mut needs = vec![
            Need {
                kind: LoadKind::Water,
                levels: vec![config.water_motor_watts],
                need_wh: water_need,
                from: at_hour(today, config.water_start_hour),
                until: at_hour(today, config.water_end_hour).min(sunset),
                running_w: water_running.as_ref().map(|r| r.watts),
                partial: water_running.is_some(),
                session_h: None,
                required: false,
            },
            ev(EvCharge::Yes),
        ];
        match hotplate_need.clone() {
            Some(hotplate) if geyser_first.is_some() => needs.extend([geyser, hotplate]),
            Some(hotplate) => needs.extend([hotplate, geyser]),
            None => needs.push(geyser),
        }
        needs.push(ev(EvCharge::IfSpare));
        needs
    };

    let typical = input.typical_load;
    let pv_at = |at: NaiveDateTime| forecast_pv(at);
    let sun = Sun {
        now,
        sunset,
        soc: input.soc.unwrap_or(0.0),
        rated_ah: input.rated_ah,
        volts: input.volts,
        max_charge_a: input.max_charge_a,
        floor: config.min_soc_percent,
        day_low: config.day_low_soc,
        pv_now_w,
        house_now_w,
        pv_at: &pv_at,
        house_at: typical,
        spare_only: input.no_battery,
    };
    let daytime = input.daytime && soc_ready && now < sunset;

    let cooking_anchor = if cooking_day {
        Some(today)
    } else if hotplate_skipped {
        Some(today - Duration::days(i64::from(config.hotplate_every_days) - 1))
    } else {
        input.hotplate_on
    };
    let upcoming = {
        let house_kwh = (7..17).filter_map(typical).sum::<f64>() / 1000.0;
        let battery_kwh = input.tonight_needs_soc.unwrap_or(50.0) / 100.0 * input.rated_ah * input.volts / 1000.0;
        next_days(input, house_kwh, battery_kwh, cooking_anchor.filter(|_| config.hotplate_enabled))
    };
    let ev_first_wh = if daytime && ev_need_full > 0.0 {
        plan(&sun, &needs_for(EvCharge::Yes, ev_need_full, false, geyser_level)).map_or(0.0, |first| slot_wh(&first.slots, LoadKind::Ev))
    } else {
        0.0
    };
    let ev_rule = ev_soc
        .filter(|_| config.ev_enabled)
        .map(|soc| ev_today(soc, config, upcoming.first(), ev_first_wh >= EV_SUNNY_SHARE * ev_need_full, tomorrow_geyser_kwh, ev_finishing));
    let ev_rule_skips = matches!(ev_rule, Some(EvToday::NotNeeded(_))) && ev_running.is_none();
    let ev_need = if ev_rule_skips { 0.0 } else { ev_need_full };
    let probe = daytime.then(|| plan(&sun, &needs_for(EvCharge::IfSpare, ev_need, false, geyser_level))).flatten();
    let ev_charge = if matches!(ev_rule, Some(EvToday::Needed(_))) {
        EvCharge::Yes
    } else {
        decision.as_ref().map(|d| d.charge).unwrap_or_else(|| {
        ev_soc.map_or(EvCharge::IfSpare, |soc| {
            fallback_ev_charge(soc, config, probe.as_ref().map(|p| p.spare_before_ev_wh), upcoming.first().and_then(|d| d.expected_spare_kwh), tomorrow_geyser_kwh)
        })
        })
    };
    let ev_required = matches!(ev_rule, Some(EvToday::Needed(_)));
    let ai_live = input.ai_available && memory.ai.live(now, &ai_state);
    let geyser_fixed: Option<Slot> = geyser_level.filter(|_| daytime).and_then(|_| {
        let geyser = needs_for(EvCharge::IfSpare, 0.0, false, geyser_level).into_iter().find(|need| need.kind == LoadKind::Geyser)?;
        plan(&sun, &[geyser]).and_then(|alone| alone.slots.into_iter().next())
    });
    let planned = if ai_live {
        let mut slots = memory.ai.slots.clone();
        slots.extend(geyser_fixed.clone());
        daytime.then(|| ai::plan_from_slots(&sun, &slots)).flatten()
    } else {
        daytime.then(|| plan(&sun, &needs_for(ev_charge, ev_need, ev_required, geyser_level))).flatten()
    };
    let ai_note = |kind: LoadKind, verdict: Verdict| -> Verdict {
        match memory.ai.note(kind).filter(|_| ai_live && !matches!(verdict.phase, LoadPhase::Off | LoadPhase::Ask | LoadPhase::Stop)) {
            Some(note) => Verdict { note: note.to_string(), ..verdict },
            None => verdict,
        }
    };
    let sun_fills_at = planned
        .as_ref()
        .and_then(|p| p.full_at)
        .filter(|_| daytime && !held_back && input.battery_w.is_some_and(|watts| watts >= 0.0));
    let slot_for = |kind: LoadKind| planned.as_ref().and_then(|p| p.slots.iter().find(|s| s.kind == kind).cloned());

    let remote = config.geyser_enabled && config.geyser_auto_control && input.remote_ready;
    let auto = remote && memory.geyser.failed_on != Some(today);
    cap_day_run(&mut memory.geyser, sunset);
    let run_owned = memory.geyser.run_end.is_some() || !memory.holds.is_empty() || memory.geyser.burst_run.is_some() || memory.geyser.topups.sun.since.is_some();
    let run_ended = memory.geyser.pending.is_none() && memory.geyser.run_end.is_some_and(|until| now >= until);
    let watching = watch_geyser(&mut memory.geyser, geyser_running.as_ref(), input, sunset, run_owned);
    let reheat_from = geyser_until - Duration::hours(GEYSER_REHEAT_HOURS_BEFORE_END);
    let reheat_open = auto
        && geyser_season
        && daytime
        && !geyser_done
        && memory.geyser.reheated_at.is_none()
        && memory.geyser_heated_at.is_some_and(|at| now - at >= Duration::minutes(GEYSER_REHEAT_AFTER_HOT_MINUTES))
        && now >= reheat_from
        && now < geyser_until - Duration::minutes(GEYSER_REHEAT_LAST_MINUTES);
    let reheating = memory.geyser.reheat_since.is_some() && geyser_running.is_some();
    let night_repeat = Duration::hours(12);
    let day_repeat = Duration::zero();
    let night_morning = if now.hour() >= 12 { today + Duration::days(1) } else { today };
    if geyser_done {
        memory.geyser.night_done = Some(night_morning);
    }
    let evening = (!input.daytime || now >= sunset) && now.hour() >= 12;
    if evening && config.geyser_enabled && geyser_season && !geyser_done && !geyser_skipped && !memory.geyser.burst_day && memory.geyser_heated_at.is_none() && memory.geyser.night_for != Some(night_morning) {
        memory.geyser.night_for = Some(night_morning);
    }
    let night_low_w = config.geyser_low_watts.min(config.geyser_high_watts).max(1.0);
    let night_heat_h = (config.geyser_daily_kwh * 1000.0 / night_low_w).clamp(NIGHT_HEAT_MIN_H, NIGHT_HEAT_MAX_H);
    let night_ready = night_morning.and_hms_opt(NIGHT_READY_HOUR, NIGHT_READY_MINUTE, 0).unwrap_or(now);
    let night = NightRule {
        running: geyser_running.as_ref(),
        needed: !input.no_battery
            && held_until.is_none()
            && memory.geyser.night_for == Some(night_morning)
            && memory.geyser.night_done != Some(night_morning)
            && input.geyser_skip_on != Some(night_of(now)),
        now,
        start: night_ready - Duration::seconds((night_heat_h * 3600.0) as i64),
        ready: night_ready,
        cap: at_hour(night_morning, NIGHT_HEAT_CAP_HOUR),
        grid_on: input.grid_on != Some(false),
        solar_mode: input.solar_mode,
    };
    let geyser_verdict = if !config.geyser_enabled {
        Verdict { phase: LoadPhase::Off, note: "Geyser planning is off.".into(), watts: None, slot: None }
    } else if !geyser_season {
        Verdict { phase: LoadPhase::Off, note: OFF_SEASON_NOTE.into(), watts: None, slot: None }
    } else if !soc_ready && input.daytime {
        Verdict { phase: LoadPhase::Waiting, note: "Waiting for the battery level.".into(), watts: None, slot: None }
    } else if let Some(verdict) = (!input.daytime || now >= sunset).then(|| night_rule(&night, config)).flatten() {
        verdict
    } else if !input.daytime || now >= sunset {
        match &geyser_running {
            Some(_) => Verdict { phase: LoadPhase::Stop, note: "Switch the geyser off for the night.".into(), watts: None, slot: None },
            None => Verdict {
                phase: if memory.geyser_heated_at.is_some() || geyser_done { LoadPhase::Done } else { LoadPhase::Waiting },
                note: "Off for the night. Heating is planned in the sun from tomorrow morning.".into(),
                watts: None,
                slot: None,
            },
        }
    } else if geyser_running.is_some() && !geyser_done && memory.geyser_heated_at.is_some() && memory.geyser.reheat_since.is_none() {
        Verdict { phase: LoadPhase::Running, note: "Heating again: the water cooled, so its thermostat switched back on.".into(), watts: None, slot: None }
    } else if (geyser_done || memory.geyser_heated_at.is_some()) && geyser_running.is_none() {
        let note = match (memory.geyser_heated_at, memory.geyser.reheated_at) {
            (Some(at), Some(again)) => format!(
                "Hot: the thermostat cut out at {} after {:.1} kWh and again at {} after the top-up for the night.",
                clock_time(at),
                memory.geyser_delivered_wh / 1000.0,
                clock_time(again)
            ),
            (Some(at), None) => {
                let later = if auto && !geyser_done && now < geyser_until - Duration::minutes(GEYSER_REHEAT_LAST_MINUTES) {
                    format!(" From {} it tops up once more on spare sun so it lasts till morning.", clock_time(reheat_from))
                } else {
                    String::new()
                };
                format!(
                    "Went off at {} after {:.1} kWh, taken as the thermostat: the water is hot. Switched it off yourself? Say what the geyser is doing on the Devices page.{later}",
                    clock_time(at),
                    memory.geyser_delivered_wh / 1000.0
                )
            }
            _ => "Marked done for today.".into(),
        };
        let late = if input.topups.sun && auto && !geyser_skipped {
            topups::sun_hint(&memory.geyser.topups.sun, now, topups::sun_end(sunset)).unwrap_or_default()
        } else {
            String::new()
        };
        Verdict { phase: LoadPhase::Done, note: format!("{note}{late}"), watts: None, slot: None }
    } else {
        let slot = slot_for(LoadKind::Geyser);
        let (phase, watts) = judge(slot.as_ref(), geyser_running.as_ref(), now);
        let note = match (phase, &slot) {
            (LoadPhase::Ready, Some(slot)) if slot.topped_up => format!(
                "Turn the geyser on at {} until about {}. Not enough spare sun today, so the grid tops it up.",
                level_text(slot.watts, config),
                clock_time(slot.end)
            ),
            (LoadPhase::Running, Some(slot)) if slot.topped_up => format!(
                "Heating at {} until about {}; the grid tops up what the sun can't.",
                level_text(slot.watts, config),
                clock_time(slot.end)
            ),
            (LoadPhase::Waiting, Some(slot)) if slot.topped_up => format!(
                "Best time for it: {} to {} at {}; the grid tops up what the sun can't.",
                clock_time(slot.start),
                clock_time(slot.end),
                level_text(slot.watts, config)
            ),
            (LoadPhase::Ready, Some(slot)) => format!(
                "Turn the geyser on at {}. The sun can carry it until about {}.",
                level_text(slot.watts, config),
                clock_time(slot.end)
            ),
            (LoadPhase::Running, Some(slot)) => format!("Heating at {}. Fine until about {}.", level_text(slot.watts, config), clock_time(slot.end)),
            (LoadPhase::Stop, Some(slot)) if watts.is_some() => format!(
                "Turn the geyser down to {} — the sun can't carry {} right now.",
                level_text(slot.watts, config),
                level_text(geyser_running.as_ref().map_or(0.0, |r| r.watts), config)
            ),
            (LoadPhase::Stop, _) if input.no_battery => "Switch the geyser off — the spare sun can't carry it now.".to_string(),
            (LoadPhase::Stop, _) => "Switch the geyser off — the sun can't carry it now without using battery tonight needs.".to_string(),
            (LoadPhase::Waiting, Some(slot)) => format!(
                "Best sun for it: {} to {} at {}.",
                clock_time(slot.start),
                clock_time(slot.end),
                level_text(slot.watts, config)
            ),
            _ if now >= geyser_until => "Today's heating window is over.".to_string(),
            _ if input.no_battery => "Not enough spare sun left today to heat it.".to_string(),
            _ => "Not enough sun left today to heat it without using battery tonight needs.".to_string(),
        };
        Verdict { phase, note, watts, slot }
    };
    let geyser_verdict = ai_note(LoadKind::Geyser, geyser_verdict);
    let unused_sun = steps(&sun).first().map(|step| {
        let others: f64 = [&water_running, &ev_running].iter().filter_map(|r| r.as_ref().map(|r| r.watts)).sum();
        let hotplate = hotplate_w.filter(|_| memory.hotplate.running.is_some()).unwrap_or(0.0);
        let usual = typical(now.hour()).unwrap_or(step.house_w);
        let known = usual + others + others_w + geyser_running.as_ref().map_or(0.0, |r| r.watts);
        (step.pv_w - step.house_w - others - hotplate, input.load_w.map_or(0.0, |load| (load - known).max(0.0)))
    });
    let raw_unknown = unused_sun.map_or(0.0, |(_, unknown)| unknown);
    memory.geyser.not_hotplate = memory
        .geyser
        .not_hotplate
        .filter(|(at, _)| raw_unknown >= HOTPLATE_OFF_W && now - *at < Duration::minutes(GEYSER_NOT_HOTPLATE_MINUTES));
    let cooking_w = hotplate_w.filter(|_| esp32 && memory.hotplate.running.is_some()).unwrap_or(0.0);
    let unknown_w = (raw_unknown - cooking_w - memory.geyser.not_hotplate.map_or(0.0, |(_, watts)| watts)).max(0.0);
    memory.geyser.unknown_w = unknown_w;
    let in_window = now >= at_hour(today, config.geyser_start_hour) && now < geyser_until;
    let sun_now = unused_sun.filter(|_| auto && in_window).map(|(spare, _)| SunNow {
        spare,
        full: held_back,
        explained: unknown_w <= GEYSER_UNKNOWN_LOAD_W,
        draining: input.battery_w.is_some_and(|watts| watts < -GEYSER_SUN_DRAIN_W),
        step_up_ok: memory.geyser.pending.is_none()
            && memory.geyser.last_sent_at.is_none_or(|at| now - at >= Duration::minutes(GEYSER_STEP_UP_MINUTES))
            && memory.geyser.stepped_down_at.is_none_or(|at| now - at >= Duration::minutes(GEYSER_UP_AFTER_DOWN_MINUTES))
            && memory.geyser.settled(READINGS_BEFORE_STEP_UP, now),
    });
    let hot = geyser_done || memory.geyser_heated_at.is_some();
    let sun_wasted = sun_now.as_ref().filter(|sun| {
        sun.full && !sun.explained && geyser_levels(config).into_iter().any(|level| level <= sun.spare + GEYSER_LEND_W)
    });
    if let (Some(sun), Some(load)) = (sun_wasted, input.load_w) {
        let free_to_ask = config.hotplate_enabled
            && (!hot || reheat_open)
            && geyser_running.is_none()
            && water_running.is_none()
            && memory.hotplate.running.is_none()
            && memory.hotplate.asking.is_none()
            && memory.ai.question.is_none()
            && memory.geyser.asked_unknown_at.is_none_or(|at| now - at >= Duration::minutes(GEYSER_ASK_GAP_MINUTES));
        if free_to_ask {
            tracing::info!("loads: {raw_unknown:.0} W the app can't place keeps the geyser off at {} — asking", clock_time(now));
            memory.geyser.asked_unknown_at = Some(now);
            memory.hotplate.asking = Some(HotplateAsk { at: now, base_w: (load - flexible_w - raw_unknown).max(0.0), step_w: raw_unknown, change: None });
            result.asks.push(Ask {
                title: HOTPLATE_TITLE,
                body: format!(
                    "The battery is full and about {:.1} kW of sun is going spare, but about {raw_unknown:.0} W is on that the app can't place. Is the hotplate on? Say No and the geyser takes the sun.",
                    sun.spare / 1000.0
                ),
                about: AskAbout::Loads,
            });
        }
    }
    let hotplate_maybe_on = memory.hotplate.running.is_some() || water_running.is_some() || memory.geyser.unknown_w >= HOTPLATE_SEEN_W;
    let geyser_verdict = match (sun_now, memory.geyser_heated_at) {
        (Some(sun_now), _) if reheating => sun_for_geyser(geyser_verdict, &sun_now, geyser_running.as_ref(), config),
        (Some(sun_now), Some(heated_at)) if reheat_open && geyser_running.is_none() => {
            let stepped_down = memory.geyser.stepped_down_at.is_some_and(|at| now - at < Duration::minutes(GEYSER_UP_AFTER_DOWN_MINUTES));
            reheat_verdict(&sun_now, heated_at, hotplate_maybe_on || stepped_down, config)
        }
        _ => geyser_verdict,
    };
    let after_sunset = !input.daytime || now >= sunset;
    let night_run = memory.geyser.run_end;
    let night_run_due = night_run.is_some_and(|until| now >= until);
    let draining_w = input
        .battery_w
        .map(|watts| -watts)
        .filter(|watts| *watts > GEYSER_DRAIN_ACT_W && geyser_running.is_some() && auto && !after_sunset);
    let drain_started = match draining_w {
        Some(drain) => {
            memory.geyser.drain_w = drain;
            if let Some(watch) = memory.geyser.watch.as_mut() {
                watch.ended_at.get_or_insert(now);
                watch.announced = true;
            }
            memory.geyser.drain_since.replace(memory.geyser.drain_since.unwrap_or(now)).is_none()
        }
        None => {
            memory.geyser.drain_since = None;
            false
        }
    };
    let watching = watching.filter(|_| memory.geyser.drain_since.is_none());
    let geyser_verdict = match (&geyser_running, watching) {
        (Some(running), Some(until)) if geyser_verdict.phase != LoadPhase::Off => Verdict {
            phase: LoadPhase::Running,
            note: format!(
                "Just on at {}: watching the sun and battery until {} before changing anything.",
                level_text(running.watts, config),
                clock_time(until)
            ),
            watts: None,
            slot: geyser_verdict.slot,
        },
        _ => geyser_verdict,
    };
    let spare_now = unused_sun.map_or(0.0, |(spare, _)| spare);
    let step_up_ok = memory.geyser.pending.is_none()
        && memory.geyser.last_sent_at.is_none_or(|at| now - at >= Duration::minutes(GEYSER_STEP_UP_MINUTES))
        && memory.geyser.stepped_down_at.is_none_or(|at| now - at >= Duration::minutes(GEYSER_UP_AFTER_DOWN_MINUTES))
        && memory.geyser.settled(READINGS_BEFORE_STEP_UP, now);
    let planned_grid_wh = planned.as_ref().map(|p| p.grid_wh);
    let level_sure = !memory.geyser_unsure();
    let up = geyser_running
        .as_ref()
        .filter(|_| step_up_ok && day_start_required && !input.no_battery && level_sure)
        .zip(planned_grid_wh)
        .and_then(|(running, grid_wh)| {
            geyser_levels(config)
                .into_iter()
                .filter(|level| *level > running.watts + 1.0 && spare_avg_w.is_some_and(|spare| *level <= spare))
                .find(|level| plan(&sun, &needs_for(ev_charge, ev_need, ev_required, Some(*level))).is_some_and(|stepped| stepped.grid_wh <= grid_wh + 1.0))
        });
    let unsupported = geyser_running.as_ref().zip(spare_avg_w).filter(|(running, spare)| {
        day_start_required
            && !input.no_battery
            && level_sure
            && memory.holds.is_empty()
            && running.watts > low_level + 1.0
            && *spare < running.watts - GEYSER_SUN_DRAIN_W
    });
    memory.geyser.unsupported_since = unsupported.map(|_| memory.geyser.unsupported_since.unwrap_or(now));
    let down = unsupported
        .filter(|_| {
            memory.geyser.unsupported_since.is_some_and(|since| now - since >= Duration::minutes(LEVEL_DOWN_AFTER_MINUTES))
                && memory.geyser.last_sent_at.is_none_or(|at| now - at >= Duration::minutes(GEYSER_STEP_UP_MINUTES))
        })
        .map(|(running, spare)| {
            geyser_levels(config).into_iter().find(|level| *level < running.watts - 1.0 && *level <= spare).unwrap_or(low_level)
        });
    let geyser_verdict = match start_why {
        _ if due_today && geyser_skipped => match &geyser_running {
            Some(_) => Verdict {
                phase: LoadPhase::Running,
                note: "Not today: the app won't heat it again today, day or night. This run is yours to switch off.".into(),
                watts: None,
                slot: None,
            },
            None => Verdict {
                phase: LoadPhase::Skipped,
                note: "Not today: no geyser heating today, day or night. It starts again tomorrow.".into(),
                watts: None,
                slot: None,
            },
        },
        Some(why) if watching.is_none() || geyser_running.is_none() => {
            let drain = memory.geyser.drain_since.filter(|since| now - *since >= Duration::minutes(GEYSER_DRAIN_GRACE_MINUTES)).map(|_| memory.geyser.drain_w);
            let rule = DayStart {
                running: geyser_running.as_ref(),
                why,
                sun_w: sun_avg_w,
                spare: spare_now,
                soc: input.soc.unwrap_or(100.0),
                day_low: config.day_low_soc,
                no_battery: input.no_battery,
                grid_on: grid_ok,
                grid_carries: planned.as_ref().is_some_and(|p| p.grid_now),
                drain,
                refills: planned_grid_wh.is_none_or(|grid_wh| grid_wh <= 1.0),
                up,
                down,
                back_after: memory
                    .geyser
                    .stepped_down_at
                    .map(|at| at + Duration::minutes(GEYSER_UP_AFTER_DOWN_MINUTES))
                    .filter(|after| now < *after),
            };
            day_start_rule(&rule, config)
        }
        None if cloudy_waiting => Verdict {
            phase: if memory.geyser.cloudy_asked_at.is_some() { LoadPhase::Ask } else { LoadPhase::Waiting },
            note: cloudy_note(sun_avg_w, memory.geyser.cloudy_asked_at, config),
            watts: None,
            slot: None,
        },
        None if due_today && sun_avg_w.is_none() && geyser_running.is_none() && !geyser_skipped && held_until.is_none() => {
            Verdict { phase: LoadPhase::Waiting, note: cloudy_note(None, None, config), watts: None, slot: None }
        }
        _ => geyser_verdict,
    };
    let late_burst = memory.geyser.burst_day
        && (!input.daytime || now >= sunset)
        && !sun_up
        && config.geyser_enabled
        && geyser_season
        && !geyser_skipped
        && !geyser_done
        && memory.geyser_heated_at.is_none()
        && !input.no_battery
        && !memory.geyser.on_now
        && memory.geyser.run_end.is_none()
        && open_burst(&memory.geyser.bursts, now, backstop).is_some();
    let burst_goes_on = rainy_plan || late_burst || (burst_owned_run && geyser_season && !geyser_skipped && !geyser_done && memory.geyser_heated_at.is_none() && !input.no_battery);
    let next_burst_at = next_burst(&memory.geyser.bursts, now).filter(|_| rainy_plan);
    let hold_ends = if memory.geyser.burst_day {
        (backstop, "It's the hour the house moves to the battery")
    } else {
        (sunset, "The sun has set")
    };
    let hold_call = hold_verdict(&memory.holds, geyser_running.as_ref(), input.soc, grid_ok, now, Some(hold_ends), config);
    let hold_stops = hold_call.as_ref().is_some_and(|verdict| verdict.phase == LoadPhase::Stop);
    let burst_call = if hold_call.is_some() || held_until.is_some() && !burst_owned_run {
        None
    } else if burst_owned_run && !burst_goes_on {
        let note = "Rainy-day heating is cancelled for today: switching the geyser off.".to_string();
        Some((Verdict { phase: LoadPhase::Stop, note, watts: None, slot: None }, None))
    } else if burst_goes_on && (burst_owned_run || geyser_running.is_none()) {
        let rule = Rainy { slots: &memory.geyser.bursts, run: memory.geyser.burst_run.filter(|_| burst_owned_run), now, grid_on: grid_ok, sun_w: sun_avg_w, end: backstop };
        Some(rainy_verdict(&rule, config))
    } else {
        None
    };
    let burst_start_index = burst_call.as_ref().and_then(|(_, index)| *index);
    let owned = hold_call.is_some() || burst_call.is_some();
    let geyser_verdict = match (hold_call, burst_call) {
        (Some(verdict), _) | (None, Some((verdict, _))) => verdict,
        _ => geyser_verdict,
    };
    let stepped_down_lately = memory.geyser.stepped_down_at.is_some_and(|at| now - at < Duration::minutes(GEYSER_UP_AFTER_DOWN_MINUTES));
    let sun_topup_call = if owned {
        None
    } else {
        let sun_facts = topups::SunFacts {
            spare: spare_now,
            full: held_back,
            explained: unknown_w <= GEYSER_UNKNOWN_LOAD_W,
            draining: input.battery_w.is_some_and(|watts| watts < -GEYSER_SUN_DRAIN_W),
            busy: hotplate_maybe_on || stepped_down_lately,
        };
        let call = topups::SunCall {
            now,
            end: topups::sun_end(sunset),
            running: geyser_running.as_ref(),
            pending: memory.geyser.pending.is_some(),
            enabled: input.topups.sun && auto && geyser_season && daytime && held_until.is_none(),
            skipped: geyser_skipped,
            hot,
            reheat_open,
            sun: sun_facts,
            config,
        };
        topups::sun_topup(&mut memory.geyser.topups.sun, &call)
    };
    let esp32_ready = config.enabled && config.geyser_enabled && config.geyser_auto_control && !config.geyser_esp32_host.is_empty() && !config.dry_run;
    let evening_enabled = input.topups.evening
        && input.automatic
        && esp32_ready
        && geyser_season
        && memory.geyser.failed_on != Some(today)
        && !input.no_battery
        && !geyser_skipped
        && held_until.is_none()
        && memory.boost.running.is_none()
        && memory.geyser.run_end.is_none()
        && !owned;
    let evening_was_done = memory.geyser.topups.evening.done;
    let evening_call = {
        let call = topups::EveningCall {
            now,
            enabled: evening_enabled,
            running: geyser_running.as_ref(),
            grid_on: input.grid_on,
            solar_mode: input.solar_mode,
            battery_w: input.battery_w,
            mode_hold: input.topups.mode_hold,
            mode_settling: input.topups.mode_settling,
            level_sure: !memory.geyser.unknown && !memory.elements.unsure && memory.elements.selected.is_none_or(|(low, high)| !low && !high),
            remote_ready: input.remote_ready,
            config,
        };
        topups::evening_run(&mut memory.geyser.topups.evening, &call)
    };
    if memory.geyser.topups.evening.done && !evening_was_done && !memory.geyser_unsure() && !memory.geyser.load_outdated && !belief::element_room(memory.geyser.left_w, config) {
        memory.geyser.night_done = Some(night_of(now) + Duration::days(1));
        memory.last_hot_at = Some(now);
        memory.elements.mark_hot(geyser_elements(low_level, config), now);
        infos.push(Notice::info(
            GEYSER_TITLE,
            format!("Evening top-up done at {}: the geyser stayed off after power came back, so its thermostat says the water is hot.", clock_time(now)),
        ));
    }
    if memory.geyser.topups.evening.since.is_some() {
        let (_, window_end) = topups::evening_window(today);
        if memory.geyser.topups.evening.done && !evening_was_done {
            memory.boost.evening_finished = Some(now);
        } else if !memory.geyser.topups.evening.done && now >= window_end {
            memory.boost.evening_finished = Some(window_end);
        }
    }
    memory.geyser.evening_stop = evening_call.as_ref().is_some_and(|call| call.stop_now);
    let sun_ready = sun_topup_call.as_ref().is_some_and(|verdict| verdict.phase == LoadPhase::Ready);
    let evening_ready = evening_call.as_ref().is_some_and(|call| call.verdict.phase == LoadPhase::Ready);
    let (geyser_verdict, topup_owned) = match (evening_call, sun_topup_call) {
        (Some(call), _) => {
            let active = matches!(call.verdict.phase, LoadPhase::Ready | LoadPhase::Running | LoadPhase::Stop);
            (call.verdict, active)
        }
        (None, Some(verdict)) => (verdict, true),
        (None, None) => (geyser_verdict, false),
    };
    let owned = owned || topup_owned;
    let geyser_unsure = memory.geyser_unsure();
    let boost_free = memory.selected_on().is_none()
        && memory.geyser.pending.is_none()
        && memory.holds.is_empty()
        && memory.geyser.hidden_w < low_level - tolerance(low_level);
    let boost_verdict = {
        let call = boost::BoostCall {
            input,
            running: geyser_running.as_ref(),
            free: boost_free,
            allowed: auto && input.automatic && geyser_season && !geyser_unsure && !config.dry_run,
            held: held_until.is_some(),
            hot: memory.hot_lately(now),
        };
        boost::boost_call(&mut memory.boost, &call)
    };
    let boost_verdict = boost_verdict.filter(|_| memory.holds.is_empty() && memory.geyser.run_end.is_none());
    let boost_stops = boost_verdict.as_ref().is_some_and(|verdict| verdict.phase == LoadPhase::Stop);
    if boost_stops && geyser_running.is_none() && memory.geyser.pending.is_none() {
        if let Some(selected) = memory.selected_on().filter(|_| !geyser_unsure) {
            memory.geyser.idle_elements = Some(selected);
        }
        memory.boost.stop();
    }
    let boost_ready = boost_verdict.as_ref().is_some_and(|verdict| verdict.phase == LoadPhase::Ready);
    let (geyser_verdict, owned) = match boost_verdict {
        Some(verdict) => (verdict, true),
        None => (geyser_verdict, owned),
    };
    let unknown_level = memory.geyser.unknown && memory.geyser.in_day;
    let assumed_running = if unknown_level {
        geyser_levels(config)
            .into_iter()
            .find(|level| input.load_w.is_none_or(|load| *level <= load + JUDGE_MOVED_W))
            .map(|watts| Running { watts, since: now })
    } else {
        geyser_running.clone()
    };
    let geyser_room = geyser_room(input, &assumed_running, &water_running, &ev_running, hotplate_maybe_on, config);
    memory.geyser.room_w = geyser_room;
    memory.geyser.urgent = auto && !unknown_level && geyser_running.as_ref().is_some_and(|running| running.watts > geyser_room + 1.0);
    if unknown_level {
        let over = input.load_w.is_some_and(|load| load > config.inverter_max_w * INVERTER_BUDGET);
        if over && !memory.geyser.unknown_alerted {
            memory.geyser.unknown_alerted = true;
            infos.push(Notice::alert(GEYSER_TITLE, UNKNOWN_OVERLOAD_NOTE.into()));
        } else if !over {
            memory.geyser.unknown_alerted = false;
        }
    }
    let geyser_verdict = match &geyser_running {
        Some(running) if memory.geyser.urgent => keep_inverter_safe(running, geyser_room, hotplate_maybe_on, config),
        Some(running) if geyser_verdict.phase == LoadPhase::Running && geyser_verdict.watts.is_some_and(|watts| watts > geyser_room + 1.0) => {
            Verdict { watts: Some(running.watts), ..geyser_verdict }
        }
        None if geyser_verdict.phase == LoadPhase::Ready && geyser_verdict.watts.is_some_and(|watts| watts > geyser_room + 1.0) => {
            match geyser_levels(config).into_iter().find(|level| *level <= geyser_room) {
                Some(level) if hotplate_maybe_on => Verdict {
                    note: format!(
                        "A big load is on (the motor or the hotplate): geyser on at {} only. Keep the hotplate at {HOTPLATE_KEEP_BELOW_W:.0} W or below.",
                        level_text(level, config)
                    ),
                    watts: Some(level),
                    ..geyser_verdict
                },
                Some(level) => Verdict { watts: Some(level), ..geyser_verdict },
                _ => Verdict {
                    phase: LoadPhase::Waiting,
                    note: if hotplate_maybe_on {
                        format!(
                            "The house is using a lot with a big load on: the geyser waits until it's below {HOTPLATE_GEYSER_ON_W:.0} W, then comes on at {}.",
                            level_text(config.geyser_low_watts, config)
                        )
                    } else {
                        "The house is already near the inverter's limit: the geyser waits.".into()
                    },
                    watts: None,
                    slot: geyser_verdict.slot,
                },
            }
        }
        _ => geyser_verdict,
    };
    if let Some(message) = watch_decision(&mut memory.geyser, memory.ai.decided_at, &geyser_verdict, false, auto, now, config) {
        infos.push(Notice::info(GEYSER_TITLE, message));
    }
    if geyser_verdict.phase == LoadPhase::Skipped && !geyser_skipped && soc_ready && !memory.geyser_weak_notified && now < geyser_until && input.forecast.is_some() {
        memory.geyser_weak_notified = true;
        infos.push(Notice::info(GEYSER_TITLE, format!("{} Use gas or heat it later from the grid at 800 W if you need it.", geyser_verdict.note)));
    }
    let repeat = if daytime { day_repeat } else { night_repeat };
    let geyser_verdict = if owned { geyser_verdict } else { sun_carries(geyser_verdict, geyser_running.as_ref().map(|r| r.watts), carried, grid) };
    let geyser_verdict = match &geyser_running {
        _ if geyser_season || !config.geyser_enabled || night_run_due => geyser_verdict,
        Some(r) => Verdict { phase: LoadPhase::Running, note: format!("On by hand at about {:.0} W; outside winter the app leaves it to you.", r.watts), watts: Some(r.watts), slot: None },
        None => Verdict { phase: LoadPhase::Off, note: OFF_SEASON_NOTE.into(), watts: None, slot: None },
    };
    let geyser_verdict = match held_until {
        Some(until)
            if geyser_running.is_none()
                && geyser_season
                && !geyser_skipped
                && matches!(geyser_verdict.phase, LoadPhase::Ready | LoadPhase::Waiting | LoadPhase::Ask | LoadPhase::Skipped) =>
        {
            Verdict {
                phase: LoadPhase::Waiting,
                note: format!("Off until {}: you switched it off. The app carries on by itself after that.", clock_time(until)),
                watts: None,
                slot: geyser_verdict.slot,
            }
        }
        _ if geyser_running.is_none() && geyser_verdict.phase == LoadPhase::Ready && memory.selected_on().is_some() => {
            let (phase, note) = if memory.elements.hot {
                (LoadPhase::Done, "Still switched on: the thermostat has cut out, so it heats again by itself if the water cools.")
            } else {
                (LoadPhase::Waiting, "Already switched on, though nothing is drawing: nothing to press.")
            };
            Verdict { phase, note: note.into(), watts: None, slot: None }
        }
        _ => geyser_verdict,
    };
    let run_call = run_verdict(&memory.geyser, geyser_running.as_ref(), input);
    let run_stops = run_call.as_ref().is_some_and(|verdict| verdict.phase == LoadPhase::Stop);
    let overloaded = memory.geyser.urgent && geyser_verdict.phase == LoadPhase::Stop;
    let owned = owned || run_call.is_some();
    let geyser_verdict = match run_call {
        Some(verdict) if !overloaded => verdict,
        _ => geyser_verdict,
    };
    memory.sun_carried = daytime
        && !input.no_battery
        && geyser_season
        && !owned
        && sun_up
        && planned_grid_wh.is_some_and(|grid_wh| grid_wh <= 1.0)
        && match geyser_verdict.phase {
            LoadPhase::Running => geyser_running.is_some(),
            LoadPhase::Ready => start_why == Some(StartWhy::SunUp),
            _ => false,
        };
    let mut notices = Notices {
        now,
        repeat: Duration::minutes(i64::from(config.water_repeat_minutes)),
        rows: &mut memory.rows,
        out: Vec::new(),
    };

    notices.track(LoadKind::Geyser, GEYSER_TITLE, geyser_verdict.phase, &geyser_verdict.note, auto || owned, repeat);

    let ev_verdict = if !config.ev_enabled {
        Verdict { phase: LoadPhase::Off, note: "Scooter planning is off.".into(), watts: None, slot: None }
    } else if ev_soc.is_none() {
        let note = if ev_running.is_some() {
            "Charging, but the scooter's % isn't known yet — tap Read now.".to_string()
        } else {
            format!("The scooter's % isn't known yet — tap Read now when it's near {}.", crate::computer::the())
        };
        Verdict { phase: LoadPhase::Waiting, note: note.into(), watts: None, slot: None }
    } else if !input.daytime || now >= sunset {
        match &ev_running {
            Some(_) => Verdict { phase: LoadPhase::Stop, note: "Unplug the scooter — it charges from solar only, and the sun is down.".into(), watts: None, slot: None },
            None => Verdict { phase: LoadPhase::Waiting, note: "Charging is planned in the sun from tomorrow morning.".into(), watts: None, slot: None },
        }
    } else if input.ev_skip_on == Some(today) && ev_running.is_none() {
        Verdict { phase: LoadPhase::Skipped, note: "Skipped for today.".into(), watts: None, slot: None }
    } else if ev_soc.is_some_and(|soc| soc >= FULL_SOC) && ev_running.is_none() {
        Verdict { phase: LoadPhase::Done, note: "Full.".into(), watts: None, slot: None }
    } else if let (Some(EvToday::NotNeeded(why)), true) = (&ev_rule, ev_rule_skips) {
        Verdict { phase: LoadPhase::Done, note: format!("No charge needed: {why}."), watts: None, slot: None }
    } else {
        let slot = slot_for(LoadKind::Ev);
        let (phase, watts) = judge(slot.as_ref(), ev_running.as_ref(), now);
        let hours = ev_need_wh(ev_soc.unwrap_or(100.0), config) / config.ev_charger_watts;
        let note = match (phase, &slot) {
            (LoadPhase::Ready, Some(slot)) if slot.topped_up => format!(
                "Plug in the scooter ({:.0}%, about {} to full) until about {}. Not enough spare sun today, so the grid tops it up.",
                ev_soc.unwrap_or_default(),
                duration_text(hours),
                clock_time(slot.end)
            ),
            (LoadPhase::Running, Some(slot)) if slot.topped_up => {
                format!("Charging until about {}; the grid tops up what the sun can't.", clock_time(slot.end))
            }
            (LoadPhase::Waiting, Some(slot)) if slot.topped_up => format!(
                "Best time to charge: {} to {}; the grid tops up what the sun can't.",
                clock_time(slot.start),
                clock_time(slot.end)
            ),
            (LoadPhase::Ready, Some(slot)) => format!(
                "Plug in the scooter ({:.0}%, about {} to full). The sun can carry the charger until about {}.",
                ev_soc.unwrap_or_default(),
                duration_text(hours),
                clock_time(slot.end)
            ),
            (LoadPhase::Running, Some(slot)) => format!("Charging on solar until about {}.", clock_time(slot.end)),
            (LoadPhase::Stop, _) => "Unplug the scooter — the sun can't carry the charger right now.".to_string(),
            (LoadPhase::Waiting, Some(slot)) => format!("Best sun for charging: {} to {}.", clock_time(slot.start), clock_time(slot.end)),
            _ => "No spare sun for the scooter today.".to_string(),
        };
        Verdict { phase, note, watts, slot }
    };
    let ev_verdict = if ev_rule_skips { ev_verdict } else { ai_note(LoadKind::Ev, ev_verdict) };
    let ev_repeat = if daytime { Duration::minutes(i64::from(config.ev_remind_minutes)) } else { night_repeat };
    let ev_quiet = matches!(ev_rule, Some(EvToday::NotNeeded(_)));
    let ev_verdict = sun_carries(ev_verdict, ev_running.as_ref().map(|r| r.watts), carried, grid);
    let ev_verdict = sun_covers(ev_verdict, ev_running.as_ref().map(|r| r.watts), sun_fills_at, input.daytime && !soc_ready);
    notices.track(LoadKind::Ev, EV_TITLE, ev_verdict.phase, &ev_verdict.note, ev_quiet, ev_repeat);

    let hotplate_slot = slot_for(LoadKind::Hotplate);
    let hotplate_running = match (&memory.hotplate.running, hotplate_w) {
        (Some(run), Some(watts)) => Some(Running { watts, since: run.since }),
        _ => None,
    };
    let mut hotplate_weak = false;
    let hotplate_verdict = if !config.hotplate_enabled {
        Verdict { phase: LoadPhase::Off, note: "Hotplate planning is off.".into(), watts: None, slot: None }
    } else if let Some(ask) = &memory.hotplate.asking {
        Verdict {
            phase: LoadPhase::Ask,
            note: format!("A {:.1} kW load came on at {} — is it the hotplate?", ask.step_w / 1000.0, clock_time(ask.at)),
            watts: None,
            slot: None,
        }
    } else if let Some(running) = &hotplate_running {
        if daytime {
            let (phase, watts) = judge(hotplate_slot.as_ref(), Some(running), now);
            let note = match (phase, &hotplate_slot) {
                (LoadPhase::Running, Some(slot)) => {
                    format!("Cooking at about {:.0} W. The sun can carry it until about {}.", running.watts, clock_time(slot.end))
                }
                (LoadPhase::Stop, Some(slot)) if watts.is_some() => {
                    format!("Turn the hotplate down to about {:.0} W — the sun can't carry {:.0} W.", slot.watts, running.watts)
                }
                _ => "The sun can't carry the hotplate now — turn it right down or finish on gas.".to_string(),
            };
            Verdict { phase, note, watts, slot: hotplate_slot.clone() }
        } else {
            Verdict { phase: LoadPhase::Running, note: "Cooking after sunset — the night plan covers it.".into(), watts: None, slot: None }
        }
    } else if memory.hotplate.running.is_some() {
        Verdict { phase: LoadPhase::Running, note: "Cooking.".into(), watts: None, slot: None }
    } else if hotplate_skipped {
        Verdict { phase: LoadPhase::Skipped, note: "Not cooking on the hotplate today.".into(), watts: None, slot: None }
    } else if cooked_today {
        Verdict { phase: LoadPhase::Done, note: "Cooked today.".into(), watts: None, slot: None }
    } else if !cooking_day {
        let next = input.hotplate_on.map(|last| last + Duration::days(i64::from(config.hotplate_every_days))).filter(|date| *date > today);
        let note = next.map_or("Not a cooking day.".into(), |date| format!("Not a cooking day — next one {}.", date.format("%A")));
        Verdict { phase: LoadPhase::Skipped, note, watts: None, slot: None }
    } else if now >= hotplate_until {
        Verdict { phase: LoadPhase::Skipped, note: "Today's cooking window is over.".into(), watts: None, slot: None }
    } else if !daytime {
        Verdict { phase: LoadPhase::Waiting, note: "Cooking day — planned in the sun.".into(), watts: None, slot: None }
    } else {
        let (phase, watts) = judge(hotplate_slot.as_ref(), None, now);
        let session = Duration::minutes((config.hotplate_hours * 60.0).round() as i64);
        let note = match (phase, &hotplate_slot) {
            (LoadPhase::Ready, Some(slot)) => {
                format!("Good sun to cook on the hotplate now — up to about {:.0} W until {}.", slot.watts, clock_time(slot.end))
            }
            (LoadPhase::Waiting, Some(slot)) => format!(
                "Best sun for cooking: {} to {}, up to about {:.0} W.",
                clock_time(slot.start),
                clock_time(slot.end),
                slot.watts
            ),
            _ if now + session > hotplate_until => "Not enough of the cooking window left for a full session on the sun.".to_string(),
            _ => {
                hotplate_weak = true;
                "Not enough sun for the hotplate today — cook on gas.".to_string()
            }
        };
        Verdict { phase, note, watts, slot: hotplate_slot.clone() }
    };
    if hotplate_weak && !memory.hotplate.weak_notified && input.forecast.is_some() {
        memory.hotplate.weak_notified = true;
        notices.out.push(Notice::info(HOTPLATE_TITLE, hotplate_verdict.note.clone()));
    }
    let hotplate_verdict = ai_note(LoadKind::Hotplate, hotplate_verdict);
    let quiet = hotplate_verdict.phase != LoadPhase::Stop;
    let hotplate_verdict = sun_carries(hotplate_verdict, hotplate_w, carried, grid);
    notices.track(LoadKind::Hotplate, HOTPLATE_TITLE, hotplate_verdict.phase, &hotplate_verdict.note, quiet, repeat);

    let water_slot = slot_for(LoadKind::Water);
    let water_verdict = if !config.water_reminder_enabled {
        Verdict { phase: LoadPhase::Off, note: "Reminders are off.".into(), watts: None, slot: None }
    } else if !input.water_pending && water_running.is_none() {
        Verdict { phase: LoadPhase::Done, note: "Tank filled today.".into(), watts: None, slot: None }
    } else if !daytime {
        Verdict { phase: LoadPhase::Waiting, note: "Waiting for good solar.".into(), watts: None, slot: None }
    } else {
        let (phase, watts) = judge(water_slot.as_ref(), water_running.as_ref(), now);
        let note = match (phase, &water_slot) {
            (LoadPhase::Ready, Some(slot)) => format!("Good sun: turn on the motor. The sun can carry it until about {}.", clock_time(slot.end)),
            (LoadPhase::Running, Some(slot)) => format!("Motor running. Fine until about {}.", clock_time(slot.end)),
            (LoadPhase::Stop, _) => "Switch the motor off — the sun can't carry it now.".to_string(),
            (LoadPhase::Waiting, Some(slot)) => format!("Best sun for the tank: {} to {}.", clock_time(slot.start), clock_time(slot.end)),
            _ => "Not enough sun for the tank today.".to_string(),
        };
        Verdict { phase, note, watts, slot: water_slot.clone() }
    };
    let water_verdict = sun_carries(ai_note(LoadKind::Water, water_verdict), water_running.as_ref().map(|r| r.watts), carried, grid);
    let water_verdict = sun_covers(water_verdict, water_running.as_ref().map(|r| r.watts), sun_fills_at, input.daytime && !soc_ready);
    if ai_live {
        notices.track(LoadKind::Water, crate::automation::water::TITLE, water_verdict.phase, &water_verdict.note, false, repeat);
    }
    if let Some((question, _)) = memory.ai.question.as_ref().filter(|_| !memory.ai.question_notified) {
        result.asks.push(Ask { title: LOADS_TITLE, body: question.text.clone(), about: AskAbout::Loads });
        memory.ai.question_notified = true;
    }
    let mut out = std::mem::take(&mut notices.out);
    out.extend(infos);
    result.notify = out;

    let still_hot = memory.elements.hot;
    let off_time = if run_ended {
        true
    } else if after_sunset {
        !still_hot || memory.elements.at.is_some_and(|at| now - at >= Duration::minutes(HOT_AT_NIGHT_OFF_MINUTES))
    } else {
        still_hot && now >= sunset - Duration::minutes(OFF_BEFORE_SUNSET_MINUTES)
    };
    let left_on = memory.selected_on().filter(|_| {
        off_time
            && (geyser_season || run_ended)
            && !memory.geyser_unsure()
            && geyser_running.is_none()
            && memory.geyser.pending.is_none()
            && memory.geyser.run_end.is_none()
            && memory.holds.is_empty()
            && memory.boost.running.is_none()
            && !topups::evening_valid(&memory.geyser.topups.evening, now, evening_enabled)
    });
    if let Some(selected) = left_on {
        let tonight = night_of(now);
        let due = |done: Option<NaiveDate>| done != Some(tonight);
        let esp32_set_up = config.geyser_auto_control && !config.dry_run && !config.geyser_esp32_host.is_empty();
        if remote && due(memory.geyser.night_off_at) {
            memory.geyser.night_off_at = Some(tonight);
            memory.geyser.idle_elements = Some(selected);
        } else if !remote && esp32_set_up && due(memory.geyser.night_warned_at) {
            memory.geyser.night_warned_at = Some(tonight);
            let which = names(&elements_off(selected).unwrap_or_default());
            let noun = if selected.0 && selected.1 { "elements are" } else { "element is" };
            result.notify.push(Notice::alert(
                GEYSER_TITLE,
                format!(
                    "The geyser's {which} {noun} still switched on and the ESP32 isn't answering (it loses power while smart load is on), so the app can't switch it off. The geyser heats again once it has power and the water cools: switch it off on the panel, or the app will as soon as the ESP32 is back."
                ),
            ));
        }
    }

    let family_run = memory.family_run();
    if !input.automatic && !family_run || memory.geyser_unsure() {
        memory.geyser.redo_off = None;
    }
    if memory.geyser_unsure() {
        memory.geyser.idle_elements = None;
    }
    let control = if auto {
        Some(Control::Full)
    } else if remote || family_run && input.end_ready {
        Some(Control::OffOnly)
    } else {
        memory.geyser.pending.map(|_| Control::VerifyOnly)
    };
    let gated = !(remote && input.automatic);
    if let Some(until) = memory.geyser.run_end.filter(|until| now >= *until) {
        if memory.geyser.pending.is_none() && geyser_running.is_none() {
            let may_press = matches!(control, Some(Control::Full | Control::OffOnly));
            let pressed_lately = memory.geyser.last_sent_at.is_some_and(|at| now - at < Duration::minutes(GEYSER_COMMAND_GAP_MINUTES));
            let stale = now - until > Duration::minutes(RUN_GIVE_UP_MINUTES) || memory.geyser.run_presses >= RUN_OFF_PRESSES;
            match memory.selected_on() {
                None => end_run(&mut memory.geyser),
                Some(_) if stale || memory.geyser_unsure() => {
                    memory.elements.doubt(now, "the run you started ended, and the app couldn't confirm it went off".into());
                    result.notify.push(Notice::action(
                        GEYSER_TITLE,
                        format!("The geyser run ended at {} and the app couldn't switch it off: switch it off on the panel.", clock_time(until)),
                    ));
                    end_run(&mut memory.geyser);
                }
                Some(selected) if may_press && !pressed_lately => {
                    memory.geyser.idle_elements = Some(selected);
                    memory.geyser.run_presses += 1;
                }
                Some(_) => {}
            }
        }
    }
    if input.load_w != memory.geyser.last_load_w {
        memory.geyser.prev_load_w = memory.geyser.last_load_w;
        memory.geyser.last_load_w = input.load_w;
        memory.geyser.reading_at = Some(now);
        memory.geyser.readings_seen += 1;
    }
    if input.load_w.is_some() {
        memory.geyser.first_reading_at.get_or_insert(now);
    }
    if let Some(request) = input.geyser_request {
        let seen = result.notify.len();
        let limit_dropped = match request {
            GeyserRequest::Switch(GeyserIntent::On(watts)) => until_hot(memory, watts, geyser_running.as_ref(), !after_sunset, now, config, &mut result.notify),
            _ => false,
        };
        result.geyser_command = match request {
            _ if limit_dropped => None,
            GeyserRequest::Switch(intent) => manual_geyser(memory, intent, geyser_running.as_ref(), !after_sunset, now, config, &mut result.notify),
            GeyserRequest::Toggle(button) => toggle_element(memory, button, geyser_running.as_ref(), !after_sunset, now, config, &mut result.notify),
            GeyserRequest::For { watts, minutes } => timed_geyser(memory, watts, minutes, geyser_running.as_ref(), !after_sunset, now, config, &mut result.notify),
        };
        let timed_accepted = matches!(request, GeyserRequest::For { .. }) && memory.geyser.run_end.is_some_and(|until| until > now)
            && result.notify.last().is_some_and(|notice| notice.body.starts_with(TIMER_SET));
        if result.geyser_command.is_some() || timed_accepted || limit_dropped {
            result.accepted = true;
        } else {
            result.refused = result.notify.get(seen..).and_then(refusal_in);
        }
    } else if let Some(control) = control.filter(|_| {
        let awaited = memory.geyser.awaiting_load && memory.geyser.pending.is_some();
        memory.geyser.settled(READINGS_BEFORE_PRESSING, now)
            && !corrected
            && (input.automatic || family_run || awaited)
            && (geyser_season
                || awaited
                || family_run
                || night_run_due
                || memory.geyser.idle_elements.is_some()
                || memory.geyser.redo_off.is_some()
                || (input.press_on_load && memory.geyser.pending.is_some()))
    }) {
        memory.geyser.owned_verdict = owned;
        let family_stop = run_stops || hold_stops && memory.holds.iter().any(|hold| hold.own);
        let waiting = Verdict { phase: LoadPhase::Waiting, note: String::new(), watts: None, slot: None };
        let pressable = if gated && !family_stop { &waiting } else { &geyser_verdict };
        result.geyser_command = geyser_command(memory, pressable, geyser_running.as_ref(), control, now, config, &mut result.notify);
        match result.geyser_command.as_ref().map(|command| command.intent) {
            Some(GeyserIntent::On(_)) if boost_ready && geyser_running.is_none() => boost::started(&mut memory.boost, now),
            Some(GeyserIntent::Off) if boost_stops => memory.boost.stop(),
            _ => {}
        }
        if let (Some(index), Some(command)) = (burst_start_index, result.geyser_command.as_ref()) {
            if matches!(command.intent, GeyserIntent::On(_)) && geyser_running.is_none() {
                memory.geyser.burst_run = Some(index);
            }
        }
        match result.geyser_command.as_ref().map(|command| command.intent) {
            Some(GeyserIntent::On(_)) if reheat_open && geyser_running.is_none() => memory.geyser.reheat_since = Some(now),
            Some(GeyserIntent::Off) => memory.geyser.reheat_since = None,
            _ => {}
        }
        match result.geyser_command.as_ref().map(|command| command.intent) {
            Some(GeyserIntent::On(_)) if geyser_running.is_none() && sun_ready => {
                memory.geyser.topups.sun.since = Some(now);
                memory.geyser.topups.sun.weak_since = None;
            }
            Some(GeyserIntent::On(_)) if geyser_running.is_none() && evening_ready => {
                let evening = &mut memory.geyser.topups.evening;
                evening.since = Some(now);
                evening.back_since = None;
                memory.geyser.night_off_at = None;
                memory.geyser.night_warned_at = None;
            }
            Some(GeyserIntent::Off) => {
                memory.geyser.topups.sun.since = None;
            }
            _ => {}
        }
        if hotplate_maybe_on && geyser_running.is_none() && result.geyser_command.as_ref().is_some_and(|command| matches!(command.intent, GeyserIntent::On(_))) {
            result.notify.push(Notice::action(
                GEYSER_TITLE,
                format!(
                    "Geyser on at {} beside the motor or the hotplate. Keep the hotplate at {HOTPLATE_KEEP_BELOW_W:.0} W or below; above {HOTPLATE_GEYSER_OFF_W:.0} W in the house the geyser goes off.",
                    level_text(config.geyser_low_watts, config)
                ),
            ));
        }
    }

    if memory.geyser.run_end.is_some() && memory.geyser.run_minutes <= HOLD_HEAT_MINUTES {
        memory.geyser.night_run_seen = Some(now);
    }

    let check_at = today.and_time(chrono::NaiveTime::MIN) + Duration::minutes(i64::from(config.ev_check_minute));
    let checked_at = memory.ev.last_live.map(|(_, at)| at).filter(|at| *at >= check_at);
    let checked = input.ev_checked_on == Some(today) || checked_at.is_some();
    if memory.ev.check.day != Some(today) {
        memory.ev.check = EvCheck { day: Some(today), ..EvCheck::default() };
    }
    if config.ev_enabled && !input.ev_reader_busy && input.automatic {
        let since = |at: Option<NaiveDateTime>, minutes: i64| at.is_none_or(|at| now - at >= Duration::minutes(minutes));
        let live_due = charging && config.ev_power_cycle_reads && since(memory.ev.last_live_request, EV_LIVE_READ_MINUTES);
        let check_due = config.ev_daily_check
            && input.daytime
            && now >= check_at
            && !checked
            && memory.ev.check.attempts < EV_CHECK_ATTEMPTS
            && since(memory.ev.check.last_at, EV_CHECK_RETRY_MINUTES);
        if check_due {
            memory.ev.check.attempts += 1;
            memory.ev.check.last_at = Some(now);
        }
        let passive_due = since(memory.ev.last_read_request, if input.daytime { EV_READ_MINUTES } else { EV_NIGHT_READ_MINUTES });
        if live_due || check_due {
            result.ev_read = Some(true);
        } else if result.ev_read.is_some() || passive_due {
            result.ev_read = Some(false);
        }
        match result.ev_read {
            Some(true) => {
                memory.ev.last_live_request = Some(now);
                memory.ev.last_read_request = Some(now);
            }
            Some(false) => memory.ev.last_read_request = Some(now),
            None => {}
        }
    } else {
        result.ev_read = None;
    }

    if drain_started || memory.geyser.watch.as_ref().is_some_and(|watch| watch.ended_at == Some(now) && !watch.announced) {
        memory.ai.next_at = Some(now);
    }
    if input.automatic && input.ai_available && daytime && config.any_load_planned() && memory.ai.due(now, input.load_w, &ai_state) {
        let app_plan = plan(&sun, &needs_for(ev_charge, ev_need, ev_required, geyser_level));
        let required_kinds: Vec<LoadKind> = [(LoadKind::Geyser, geyser_required.is_some()), (LoadKind::Ev, ev_required)]
            .into_iter()
            .filter_map(|(kind, required)| required.then_some(kind))
            .collect();
        let facts = ai::Facts {
            input,
            sun: &sun,
            memory,
            house_usual_w: typical(now.hour()).or(house_now_w).unwrap_or(0.0),
            pv_held_back: held_back,
            water_running: water_running.as_ref(),
            geyser_running: geyser_running.as_ref(),
            ev_running: ev_running.as_ref(),
            hotplate_running: hotplate_running.clone(),
            geyser_done,
            ev_skipped,
            hotplate_skipped,
            cooking_day,
            cooked_today,
            geyser_first: geyser_first.as_deref(),
            next_days: upcoming.clone(),
            ev_rule: ev_rule.as_ref(),
            app_grid_wh: app_plan.as_ref().filter(|_| !required_kinds.is_empty()).map(|p| ai::required_grid_wh(&sun, &p.slots, &required_kinds)),
            geyser_off: !geyser_free && geyser_running.is_none(),
            geyser_fixed: geyser_fixed.clone(),
        };
        result.ai_request = Some((ai::ai_input(&facts), ai::checker(&facts)));
        memory.ai_asked(now, input.load_w, ai_state.clone());
    }
    result.hotplate_cooked = daytime && memory.hotplate.running.as_ref().is_some_and(|run| run.counts(now)) && !cooked_today;
    result.ev_checked = checked_at.is_some() && input.ev_checked_on != Some(today);
    let check_failed = config.ev_enabled
        && config.ev_daily_check
        && !checked
        && !input.ev_reader_busy
        && memory.ev.check.attempts >= EV_CHECK_ATTEMPTS
        && memory.ev.check.last_at.is_some_and(|at| now - at >= Duration::minutes(2));
    let running_now: Vec<(LoadKind, f64)> = [
        (LoadKind::Water, water_running.as_ref().map(|r| r.watts)),
        (LoadKind::Geyser, geyser_running.as_ref().map(|r| r.watts)),
        (LoadKind::Ev, ev_running.as_ref().map(|r| r.watts)),
        (LoadKind::Hotplate, hotplate_w.filter(|_| hotplate_active)),
    ]
    .into_iter()
    .filter_map(|(kind, watts)| watts.map(|watts| (kind, watts)))
    .collect();
    let sun_hours = if daytime {
        sun_hours(&steps(&sun), &running_now, planned.as_ref().map_or(&[][..], |p| p.slots.as_slice()))
    } else {
        Vec::new()
    };

    let active = [&geyser_verdict.phase, &ev_verdict.phase, &hotplate_verdict.phase]
        .iter()
        .any(|phase| matches!(phase, LoadPhase::Ready | LoadPhase::Running | LoadPhase::Stop | LoadPhase::Ask))
        || water_running.is_some()
        || memory.geyser.pending.is_some();
    let tick = if memory.geyser.drain_since.is_some() {
        1
    } else if active {
        ACTIVE_TICK_MINUTES
    } else {
        IDLE_TICK_MINUTES
    };
    let mut next_at = next_burst_at.map_or(now + Duration::minutes(tick), |at| (now + Duration::minutes(tick)).min(at));
    let (evening_from, evening_until) = topups::evening_window(today);
    if input.topups.evening && geyser_season {
        if now >= evening_from && now < evening_until && (evening_enabled || memory.geyser.topups.evening.since.is_some()) {
            next_at = next_at.min(now + Duration::minutes(1));
        } else if now < evening_from {
            next_at = next_at.min(evening_from);
        }
    }
    if input.topups.sun && geyser_season && now < topups::at(today, topups::SUN_FROM) {
        next_at = next_at.min(topups::at(today, topups::SUN_FROM));
    }
    if memory.boost.wants_at.is_some() && memory.boost.running.is_none() {
        next_at = next_at.min(now + Duration::minutes(1));
    } else if let Some(until) = memory.boost.until().filter(|until| *until > now) {
        next_at = next_at.min(until);
    } else if input.boost.enabled && geyser_season {
        let night = night_of(now);
        for at in [boost::first_boost_at(night, input.history), topups::at(night + Duration::days(1), boost::SECOND_AT)] {
            if at > now {
                next_at = next_at.min(at);
            }
        }
    }
    result.next_at = Some(next_at);

    memory.grid_now = planned.as_ref().filter(|p| daytime && p.grid_now).map(|p| {
        let names: Vec<String> = p
            .slots
            .iter()
            .filter(|slot| slot.start <= now + Duration::minutes(1) && slot.end > now)
            .map(|slot| format!("the {}", ai::load_name(slot.kind)))
            .collect();
        join_loads(names)
    });
    if memory.grid_now.is_none() && daytime && !input.no_battery && geyser_running.is_some() && (memory.geyser.burst_run.is_some() || (memory.geyser.burst_day && !memory.holds.is_empty())) {
        memory.grid_now = Some("the geyser".to_string());
    }
    let press_open = memory
        .geyser
        .check
        .as_ref()
        .is_some_and(|check| check.state == CheckState::Checking && memory.geyser.reading_at.is_none_or(|read| read < check.sent_at + Duration::seconds(GEYSER_SETTLE_SECONDS)));
    if let Some((running, selected)) = geyser_running
        .as_ref()
        .and_then(|r| geyser_elements(r.watts, config).map(|selected| (r, selected)))
        .filter(|_| !memory.geyser.unknown && memory.geyser.either.is_none() && !press_open && memory.elements.at != Some(now) && !memory.remote_recent(now))
        .filter(|(running, _)| {
            let control = &memory.geyser;
            let judged = control.judge.as_ref().is_some_and(|judge| !judge.late && Some(judge.sent_at) == control.last_sent_at && judge.believed_w.is_some());
            !judged && borne_out(control, running.watts)
        })
    {
        let press_at = memory.geyser.last_sent_at.max(memory.geyser.remote_seen);
        let after_press = memory.geyser.seen_change_at.zip(press_at).is_some_and(|(change, press)| {
            !esp32 || (change > press && change - press <= Duration::minutes(GEYSER_FREE_MINUTES))
        });
        let load_settles = after_press && memory.geyser.seen_change_at.zip(memory.elements.at).is_some_and(|(change, doubted)| change > doubted)
            || memory.geyser.remote_seen.is_some() && memory.geyser.remote_seen == memory.elements.at;
        let known_press = !esp32
            || memory.elements.selected.is_none()
            || memory.geyser.pending.is_some()
            || pressed_lately(press_at)
            || load_settles;
        let may_write = if memory.elements.unsure { load_settles } else { known_press };
        if may_write && (memory.elements.selected != Some(selected) || memory.elements.unsure) {
            memory.elements.set(selected, now, format!("the load shows it drawing about {:.0} W", running.watts));
        }
    }
    let geyser_unsure = memory.geyser_unsure();
    if !geyser_unsure {
        memory.geyser.asked_unsure_on = None;
        memory.geyser.stranger_w = None;
        memory.geyser.either = None;
        memory.geyser.blocked_alerted = false;
    }
    let needs_answer = config.geyser_enabled && geyser_unsure && !memory.checking(now);
    let app_presses = config.enabled && config.geyser_enabled && config.geyser_auto_control && !config.geyser_esp32_host.is_empty() && !config.dry_run;
    let heating_due = daytime && now >= at_hour(today, config.geyser_start_hour);
    let ask_due = memory.geyser.asked_unsure_on.is_none_or(|asked| asked < today && heating_due);
    let unplaced_w = Some(memory.geyser.left_w).filter(|left| geyser_elements(*left, config).is_some()).or(memory.geyser.stranger_w);
    let told_tonight = evening && memory.geyser.evening_asked_on == Some(today);
    let unsure_since_day = memory.elements.at.is_none_or(|at| at < input.sunset);
    if needs_answer && app_presses && geyser_season && evening && !told_tonight && (unsure_since_day || unplaced_w.is_some()) {
        memory.geyser.evening_asked_on = Some(today);
        memory.geyser.asked_unsure_on = Some(today);
        let seen = unplaced_w.map_or_else(String::new, |watts| format!(" About {watts:.0} W keeps coming on."));
        result.notify.push(Notice::action(GEYSER_TITLE, format!("Is the geyser on?{seen} Say on the Devices page, or switch it off at its panel.")));
    } else if needs_answer && app_presses && geyser_season && ask_due && !told_tonight {
        memory.geyser.asked_unsure_on = Some(today);
        if evening {
            memory.geyser.evening_asked_on = Some(today);
        }
        let body = match memory.geyser.stranger_w {
            Some(watts) => format!(
                "Is the geyser on? About {watts:.0} W has come on that the app can't place, so it presses nothing: say what the geyser is doing on the Devices page."
            ),
            None => belief::UNSURE_ASK.into(),
        };
        result.notify.push(Notice::action(GEYSER_TITLE, body));
    }
    let drawing_now_w = geyser_running.as_ref().map(|r| r.watts);
    let geyser_now = memory.geyser_now(now, drawing_now_w, config);
    let refuse_on = memory.refusal(true, geyser_running.is_some(), now, input.load_w, config);
    let refuse_off = memory.refusal(false, geyser_running.is_some(), now, input.load_w, config);
    let held_off_until = memory.held_until(now);
    let soc = memory.ev.soc.as_ref();
    result.status = LoadsStatus {
        others: memory.others.clone(),
        unknown_w: memory.geyser.unknown_w,
        appliances: merged_appliances(input.appliances, &result.learned),
        geyser: GeyserStatus {
            row: row_from(&geyser_verdict, geyser_running.as_ref(), memory.rows.get(&LoadKind::Geyser)),
            delivered_kwh: (memory.geyser_delivered_wh / 100.0).round() / 10.0,
            need_kwh: config.geyser_daily_kwh,
            heated_at: memory.geyser_heated_at,
            auto,
            check: memory.geyser.check.clone(),
            watch_until: watching,
            elements: geyser_elements_status(&memory.elements, geyser_running.is_some()),
            asking_since: memory.geyser.cloudy_asked_at.filter(|_| cloudy_waiting),
            rainy_plan,
            now: geyser_now,
            held_off_until,
            needs_answer,
            last_refusal: None,
            run_until: memory.geyser.run_end.filter(|until| *until > now),
            refuse_on,
            refuse_off,
        },
        ev: EvStatus {
            row: row_from(&ev_verdict, ev_running.as_ref(), memory.rows.get(&LoadKind::Ev)),
            soc: soc.map(|s| s.soc),
            soc_at: soc.map(|s| s.at),
            soc_basis: soc.map(|s| s.basis),
            hours_to_full: soc.map(|s| ev_need_wh(s.soc, config) / config.ev_charger_watts),
            decision: decision.as_ref().map(|d| d.charge).or(ev_soc.map(|_| ev_charge)),
            decision_reason: decision.as_ref().map(|d| d.reason.clone()),
            decision_model: decision.as_ref().and_then(|d| d.model.clone()),
            reading: input.ev_reader_busy,
            read_error: None,
            charge_check: memory.ev.charge_check.clone(),
            charge_today: ev_rule.as_ref().filter(|_| !after_sunset).map(|rule| matches!(rule, EvToday::Needed(_))),
            charge_rule: ev_rule.as_ref().map(|rule| match rule {
                EvToday::Needed(why) => format!("Charge today: {why}."),
                EvToday::NotNeeded(why) => format!("No charge needed: {why}."),
            }),
            checked_at,
            check_failed,
        },
        hotplate: HotplateStatus {
            row: row_from(&hotplate_verdict, hotplate_running.as_ref(), memory.rows.get(&LoadKind::Hotplate)),
            cooking_day,
            asking_w: memory.hotplate.asking.as_ref().map(|a| a.step_w),
            asking_since: memory.hotplate.asking.as_ref().map(|a| a.at),
        },
        water: row_from(&water_verdict, water_running.as_ref(), memory.rows.get(&LoadKind::Water)),
        geyser_first: geyser_first.filter(|_| cooking_day && geyser_season),
        question: memory.ai.question.as_ref().map(|(question, _)| question.clone()).or_else(|| {
            memory.hotplate.asking.as_ref().map(|ask| LoadsQuestion {
                text: format!("A {:.1} kW load came on at {} — is it the hotplate?", ask.step_w / 1000.0, clock_time(ask.at)),
                at: ask.at,
            })
        }),
        ai: AiStatus {
            mode: if ai_live {
                AiMode::Ai
            } else if input.ai_available && memory.ai.mode == AiMode::Fallback {
                AiMode::Fallback
            } else {
                AiMode::Off
            },
            ..memory.ai.status()
        },
        water_running_since: water_running.map(|r| r.since),
        spare_kwh: planned.as_ref().map(|p| (p.spare_wh / 100.0).round() / 10.0),
        sunset_target_soc: planned.as_ref().map(|p| p.sun_only_soc.round()),
        projected_sunset_soc: planned.as_ref().map(|p| p.end_soc.round()),
        full_by: planned.as_ref().and_then(|p| p.full_at),
        pv_ratio: Some((input.pv_ratio * 100.0).round() / 100.0),
        grid_now: memory.grid_now.is_some(),
        grid_kwh: planned.as_ref().filter(|p| p.grid_wh > 1.0).map(|p| (p.grid_wh / 100.0).round() / 10.0),
        geyser_required: geyser_required.clone(),
        plan: planned.map(|p| p.slots).unwrap_or_default(),
        sun_hours,
        tank_question: memory.water_ask,
    };
    let fresh = memory.geyser.reading_at == Some(now);
    let acted = result.geyser_command.is_some()
        || !result.asks.is_empty()
        || !result.notify.is_empty()
        || input.answer.is_some()
        || !input.edits.is_empty()
        || input.geyser_request.is_some()
        || !changes.is_empty();
    if fresh || acted {
        let row = |row: &LoadRow| serde_json::json!({ "phase": row.phase, "watts": row.watts, "note": row.note });
        result.log = Some(serde_json::json!({
            "at": now,
            "fresh": fresh,
            "load_w": input.load_w,
            "pv_w": input.pv_w,
            "soc": input.soc,
            "battery_w": input.battery_w,
            "usual_w": typical(now.hour()),
            "full": held_back,
            "spare_w": unused_sun.map(|(spare, _)| spare.round()),
            "unknown_w": memory.geyser.unknown_w,
            "not_hotplate_w": memory.geyser.not_hotplate.map(|(_, watts)| watts),
            "room_w": memory.geyser.room_w,
            "hotplate_maybe_on": hotplate_maybe_on,
            "running": memory.detector.running.iter().map(|(kind, r)| (format!("{kind:?}"), r.watts)).collect::<BTreeMap<_, _>>(),
            "hotplate": { "running": memory.hotplate.running.is_some(), "asking_w": memory.hotplate.asking.as_ref().map(|a| a.step_w), "share_w": hotplate_w },
            "geyser_delivered_kwh": (memory.geyser_delivered_wh / 10.0).round() / 100.0,
            "geyser_check": result.status.geyser.check,
            "reheat": { "open": reheat_open, "since": memory.geyser.reheat_since, "done_at": memory.geyser.reheated_at },
            "changes": changes.iter().map(|c| format!("{c:?}")).collect::<Vec<_>>(),
            "rows": {
                "geyser": row(&result.status.geyser.row),
                "water": row(&result.status.water),
                "hotplate": row(&result.status.hotplate.row),
                "ev": row(&result.status.ev.row),
            },
            "command": result.geyser_command.as_ref().map(|c| serde_json::json!({
                "intent": format!("{:?}", c.intent),
                "buttons": c.buttons.iter().map(|b| b.as_str()).collect::<Vec<_>>(),
            })),
            "asks": result.asks.iter().map(|a| &a.body).collect::<Vec<_>>(),
            "notify": result.notify.iter().map(|notice| &notice.body).collect::<Vec<_>>(),
            "answer": input.answer.map(|a| format!("{a:?}")),
            "edits": input.edits.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>(),
            "request": input.geyser_request.map(|r| format!("{r:?}")),
            "ai": format!("{:?}", result.status.ai.mode),
        }));
    }
    result
}

fn hotplate_levels(top: f64) -> Vec<f64> {
    let top = top.clamp(HOTPLATE_MIN_W, HOTPLATE_MAX_W);
    std::iter::once(top)
        .chain(HOTPLATE_SETTINGS.into_iter().filter(|level| *level < top - 1.0 && *level >= HOTPLATE_MIN_W))
        .collect()
}

fn geyser_first_reason(input: &LoadsInput) -> Option<String> {
    let config = input.config;
    let today = input.now.date();
    if config.geyser_first_weekdays.contains(&today.weekday().num_days_from_monday()) {
        return Some(format!("{}: everyone bathes", today.format("%A")));
    }
    let forecast = input.forecast?;
    let low = forecast
        .night_min_temp(today - Duration::days(1))
        .or_else(|| forecast.day(today).and_then(|day| day.temp_min_c))?;
    (low < config.geyser_first_below_c).then(|| format!("last night went down to {low:.0}°C"))
}

fn answer_hotplate(memory: &mut LoadsMemory, cooking: bool, now: NaiveDateTime, house_w: f64) {
    let hotplate = &mut memory.hotplate;
    if cooking {
        let run = match hotplate.asking.take() {
            Some(ask) => HotplateRun { since: ask.at, base_w: ask.base_w, believed_at: ask.at, confirmed: true },
            None => HotplateRun { since: now, base_w: house_w, believed_at: now, confirmed: true },
        };
        hotplate.running = Some(run);
        hotplate.quiet_since = None;
    } else {
        if let Some(change) = hotplate.asking.take().and_then(|ask| ask.change.map(|change| (change, ask.at))) {
            memory.detector.apply(&change.0, change.1);
        }
        hotplate.declined_at = Some(now);
    }
}

fn end_hotplate(memory: &mut LoadsMemory) {
    memory.hotplate.running = None;
    memory.hotplate.asking = None;
    memory.hotplate.quiet_since = None;
    memory.ai.next_at = None;
}

/// A question nobody answered goes away with the load; a session ends once
/// the hotplate's share of the load has stayed near nothing for a while.
fn track_hotplate_off(memory: &mut LoadsMemory, hotplate_w: Option<f64>, now: NaiveDateTime) {
    let off = hotplate_w.is_some_and(|watts| watts < HOTPLATE_OFF_W);
    if off && memory.hotplate.asking.is_some() {
        memory.hotplate.asking = None;
    }
    if memory.hotplate.running.is_none() || !off {
        memory.hotplate.quiet_since = None;
        return;
    }
    let since = *memory.hotplate.quiet_since.get_or_insert(now);
    if now - since >= Duration::minutes(HOTPLATE_OFF_MINUTES) {
        memory.hotplate.running = None;
        memory.hotplate.quiet_since = None;
    }
}

/// Which elements a load reading means: (800 W element, 1200 W element).
fn geyser_elements_status(belief: &ElementsBelief, heating: bool) -> Option<GeyserElements> {
    let (low, high) = belief.selected?;
    let state = |on: bool| match (on, heating) {
        (true, true) => ElementState::Heating,
        (true, false) => ElementState::KeepWarm,
        (false, _) => ElementState::Off,
    };
    Some(GeyserElements { low: state(low), high: state(high), unsure: belief.unsure, why: belief.why.clone(), at: belief.at })
}

fn geyser_elements(watts: f64, config: &AutomationConfig) -> Option<(bool, bool)> {
    let (low, high) = (config.geyser_low_watts, config.geyser_high_watts);
    [((true, false), low), ((false, true), high), ((true, true), low + high)]
        .into_iter()
        .map(|(elements, level)| (elements, (watts - level).abs()))
        .filter(|(_, gap)| *gap <= (0.2 * watts).max(150.0))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(elements, _)| elements)
}

/// The element toggles from what is on now to the target level. The element
/// being added goes first, so the geyser never sits with both off.
fn geyser_toggles(now_on: (bool, bool), target: f64, config: &AutomationConfig) -> Option<Vec<Button>> {
    let want = geyser_elements(target, config)?;
    let mut buttons = Vec::new();
    for (wanted, on, button) in [(want.0, now_on.0, Button::W800), (want.1, now_on.1, Button::W1200)] {
        if wanted && !on {
            buttons.push(button);
        }
    }
    for (wanted, on, button) in [(want.0, now_on.0, Button::W800), (want.1, now_on.1, Button::W1200)] {
        if !wanted && on {
            buttons.push(button);
        }
    }
    (!buttons.is_empty()).then_some(buttons)
}

/// The presses that switch every element that is on now off; the geyser
/// itself stays on, drawing nothing.
fn elements_off(now_on: (bool, bool)) -> Option<Vec<Button>> {
    let buttons: Vec<Button> = [(now_on.0, Button::W800), (now_on.1, Button::W1200)]
        .into_iter()
        .filter_map(|(on, button)| on.then_some(button))
        .collect();
    (!buttons.is_empty()).then_some(buttons)
}

/// The evening a night started on, so a night that runs past midnight is
/// still one night.
fn night_of(now: NaiveDateTime) -> NaiveDate {
    if now.hour() < 12 {
        now.date().pred_opt().unwrap_or(now.date())
    } else {
        now.date()
    }
}

fn names(buttons: &[Button]) -> String {
    buttons.iter().map(|button| button.label()).collect::<Vec<_>>().join(" and ")
}

fn level_matches(running: &Running, watts: f64, config: &AutomationConfig) -> bool {
    geyser_elements(running.watts, config).is_some() && geyser_elements(running.watts, config) == geyser_elements(watts, config)
}

/// A geyser run is watched for its first minutes; at the end the readings are
/// summed up and the AI is asked again with them. Returns when the watch ends
/// while it is still on.
fn watch_geyser(control: &mut GeyserControl, running: Option<&Running>, input: &LoadsInput, sunset: NaiveDateTime, owned: bool) -> Option<NaiveDateTime> {
    let now = input.now;
    let Some(running) = running else {
        control.watch = None;
        let length = Duration::minutes(control.run_minutes);
        if control.pending.is_none() {
            if let Some(until) = control.run_end {
                if control.seen_change_at.is_some_and(|change| change > until - length) {
                    control.run_end = control.run_day.then(|| until.min(now));
                }
            }
        }
        return None;
    };
    let until = running.since + Duration::minutes(GEYSER_WATCH_MINUTES);
    if control.watch.as_ref().is_none_or(|watch| watch.since != running.since) {
        control.watch = (input.daytime && now < sunset && now < until && !owned).then_some(GeyserWatch {
            since: running.since,
            watts: running.watts,
            started_at: running.since,
            until,
            ended_at: None,
            summary: None,
            announced: false,
        });
    }
    let watch = control.watch.as_mut()?;
    if watch.ended_at.is_none() && now >= watch.until {
        watch.ended_at = Some(now);
        watch.summary = watch_summary(input.recent, watch.started_at);
    }
    watch.ended_at.is_none().then_some(watch.until)
}

fn watch_summary(recent: &[Sample], from: NaiveDateTime) -> Option<String> {
    let window: Vec<&Sample> = recent.iter().filter(|sample| sample.at >= from).collect();
    let mean = |values: Vec<f64>| (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64);
    let pv = mean(window.iter().filter_map(|sample| sample.pv_w).collect())?;
    let load = mean(window.iter().filter_map(|sample| sample.load_w).collect())?;
    let battery = mean(window.iter().filter_map(|sample| Some(sample.battery_a? * sample.battery_v?)).collect());
    let mut parts = vec![format!("sun {:.1} kW", pv / 1000.0), format!("house {:.1} kW with the geyser", load / 1000.0)];
    match battery {
        Some(watts) if watts >= 100.0 => parts.push(format!("battery charging {watts:.0} W")),
        Some(watts) if watts <= -100.0 => parts.push(format!("battery draining {:.0} W", -watts)),
        Some(_) => parts.push("battery steady".into()),
        None => {}
    }
    if let (Some(first), Some(last)) = (window.iter().find_map(|sample| sample.soc), window.iter().rev().find_map(|sample| sample.soc)) {
        parts.push(format!("{first:.0}% → {last:.0}%"));
    }
    if window.last().and_then(|sample| sample.mode.as_deref()) == Some("Solar") {
        parts.push("the grid is carrying the house (Solar mode)".into());
    }
    Some(parts.join(", "))
}

/// Once the watch is over and the plan has caught up with it, tells the
/// family what the readings were and what happens now.
fn watch_decision(
    control: &mut GeyserControl,
    decided_at: Option<NaiveDateTime>,
    verdict: &Verdict,
    ai_available: bool,
    auto: bool,
    now: NaiveDateTime,
    config: &AutomationConfig,
) -> Option<String> {
    let watch = control.watch.as_mut().filter(|watch| !watch.announced)?;
    let ended = watch.ended_at?;
    let caught_up = !ai_available || decided_at.is_some_and(|at| at >= ended) || now - ended >= Duration::minutes(GEYSER_DECISION_WAIT_MINUTES);
    if !caught_up {
        return None;
    }
    watch.announced = true;
    let decision = match (verdict.phase, verdict.watts) {
        (LoadPhase::Stop, Some(level)) => format!("turn it down to {}", level_text(level, config)),
        (LoadPhase::Stop, None) => "switch it off".to_string(),
        _ => "keep it on".to_string(),
    };
    let readings = watch.summary.clone().unwrap_or_else(|| "no readings came in".into());
    Some(format!(
        "Watched {GEYSER_WATCH_MINUTES} min at {}: {readings}. {}: {decision}. {}",
        level_text(watch.watts, config),
        if auto { "Decision" } else { "Suggestion" },
        verdict.note
    ))
}

fn start_night_run(control: &mut GeyserControl, now: NaiveDateTime) {
    let limit = now + Duration::minutes(HOLD_HEAT_MINUTES);
    let kept = control.run_end.filter(|until| now < *until);
    if kept.is_none() || control.run_day {
        set_run(control, kept.map_or(limit, |until| until.min(limit)), HOLD_HEAT_MINUTES, false);
    }
    control.night_off_at = None;
    control.night_warned_at = None;
}

fn set_run(control: &mut GeyserControl, until: NaiveDateTime, minutes: i64, day: bool) {
    control.run_end = Some(until);
    control.run_minutes = minutes;
    control.run_day = day;
    control.run_presses = 0;
}

fn end_run(control: &mut GeyserControl) {
    control.run_end = None;
}

/// Where an unsettled press is heading: its intent, when it went out, and the
/// elements that will be on once it lands.
fn heading(memory: &LoadsMemory, config: &AutomationConfig) -> Option<(GeyserIntent, NaiveDateTime, (bool, bool))> {
    let (intent, sent_at, _) = memory.geyser.pending.filter(|_| !(memory.geyser.unknown && memory.geyser.in_day))?;
    let unchanged = match (memory.geyser.sent_running, memory.detector.running(LoadKind::Geyser).map(|running| running.watts)) {
        (None, None) => true,
        (Some(before), Some(now)) => (now - before).abs() <= tolerance(before),
        _ => false,
    };
    let open = unchanged && memory.geyser.check.as_ref().is_some_and(|check| check.sent_at == sent_at && check.state == CheckState::Checking);
    let elements = match intent {
        GeyserIntent::Off => (false, false),
        GeyserIntent::On(target) => geyser_elements(target, config)?,
    };
    open.then_some((intent, sent_at, elements))
}

fn already_switching(sent_at: NaiveDateTime, on: bool, notify: &mut Vec<Notice>) {
    let what = if on { "on" } else { "off" };
    notify.push(Notice::info(
        GEYSER_TITLE,
        format!("Already switching it {what} (pressed at {}). Waiting for the next inverter reading.", clock_time(sent_at)),
    ));
}

/// The family pressing On or Off in the app: worked out from the load the
/// same way, then checked like any other press.
const TIMER_SET: &str = "Timer set:";

fn refusal_in(notices: &[Notice]) -> Option<String> {
    notices.iter().rev().map(|notice| &notice.body).find(|body| !body.starts_with("Already switching")).cloned()
}

fn run_verdict(control: &GeyserControl, running: Option<&Running>, input: &LoadsInput) -> Option<Verdict> {
    let now = input.now;
    let until = control.run_end?;
    let verdict = |phase: LoadPhase, note: String| Some(Verdict { phase, note, watts: None, slot: None });
    if running.is_some() && now >= until {
        return verdict(LoadPhase::Stop, format!("The {} minutes you asked for are up: switching the geyser off.", control.run_minutes));
    }
    if running.is_some() && input.grid_on == Some(false) && input.soc.is_some_and(|soc| soc < input.config.day_low_soc) {
        return verdict(LoadPhase::Stop, format!("The grid is off and the battery is down to {:.0}%: switching the geyser off.", input.soc.unwrap_or_default()));
    }
    (now < until).then(|| Verdict { phase: LoadPhase::Running, note: format!("On by hand until {}.", clock_time(until)), watts: None, slot: None })
}

fn cap_day_run(control: &mut GeyserControl, sunset: NaiveDateTime) {
    let limit = sunset + Duration::minutes(RUN_PAST_SUNSET_MINUTES);
    if let Some(until) = control.run_end.filter(|until| control.run_day && *until > limit) {
        control.run_minutes -= (until - limit).num_minutes();
        control.run_end = Some(limit);
    }
}

/// On for a set number of minutes: the normal press, or none when it is
/// already on at that level, then the run's end.
#[allow(clippy::too_many_arguments)]
fn timed_geyser(
    memory: &mut LoadsMemory,
    watts: f64,
    minutes: u32,
    running: Option<&Running>,
    daytime: bool,
    now: NaiveDateTime,
    config: &AutomationConfig,
    notify: &mut Vec<Notice>,
) -> Option<GeyserCommand> {
    let believed = running.and_then(|running| geyser_elements(running.watts, config)).or_else(|| memory.selected_on());
    let already_on = heading(memory, config).is_none() && !memory.geyser_unsure() && believed.is_some() && believed == geyser_elements(watts, config);
    let command = if already_on { None } else { manual_geyser(memory, GeyserIntent::On(watts), running, daytime, now, config, notify) };
    if command.is_none() && !already_on {
        return None;
    }
    memory.boost.stop();
    memory.release_hold();
    memory.holds.clear();
    let control = &mut memory.geyser;
    if let Some(manual) = control.manual.as_mut().filter(|_| command.is_some()) {
        manual.added.clear();
    }
    if let Some(slot) = control.burst_run.take().and_then(|index| control.bursts.get_mut(index)) {
        slot.closed = true;
    }
    let minutes = i64::from(minutes);
    let minutes = if daytime { minutes } else { minutes.min(HOLD_HEAT_MINUTES) };
    let until = now + Duration::minutes(minutes);
    set_run(control, until, minutes, daytime);
    control.night_off_at = None;
    control.night_warned_at = None;
    notify.push(Notice::info(GEYSER_TITLE, format!("{TIMER_SET} the geyser switches itself off at {}, or when the water is hot.", clock_time(until))));
    command
}

/// "Until hot" for a level that is on with a time limit: by day the limit is
/// dropped and nothing is pressed. At night the limit stays.
fn until_hot(
    memory: &mut LoadsMemory,
    watts: f64,
    running: Option<&Running>,
    daytime: bool,
    now: NaiveDateTime,
    config: &AutomationConfig,
    notify: &mut Vec<Notice>,
) -> bool {
    if !daytime || memory.geyser.run_end.is_none_or(|until| now >= until) {
        return false;
    }
    if memory.refusal(true, running.is_some(), now, memory.geyser.last_load_w, config).is_some() {
        return false;
    }
    let on = match heading(memory, config) {
        Some((_, _, on)) => Some(on),
        None => running.and_then(|running| geyser_elements(running.watts, config)).or_else(|| memory.selected_on()),
    };
    let Some(on) = on.filter(|on| Some(*on) == geyser_elements(watts, config)) else { return false };
    memory.boost.stop();
    memory.release_hold();
    memory.holds = [(on.0, Button::W800), (on.1, Button::W1200)]
        .into_iter()
        .filter(|(wanted, _)| *wanted)
        .map(|(_, button)| Hold { button, since: now, heated_s: 0.0, day: true, own: true })
        .collect();
    end_run(&mut memory.geyser);
    memory.geyser.night_off_at = None;
    memory.geyser.night_warned_at = None;
    notify.push(Notice::info(GEYSER_TITLE, format!("No time limit now: the geyser stays on at {watts:.0} W until the water is hot.")));
    true
}

fn manual_geyser(
    memory: &mut LoadsMemory,
    request: GeyserIntent,
    running: Option<&Running>,
    daytime: bool,
    now: NaiveDateTime,
    config: &AutomationConfig,
    notify: &mut Vec<Notice>,
) -> Option<GeyserCommand> {
    let ahead = heading(memory, config);
    if let Some((intent, sent_at, _)) = ahead {
        let same = match (request, intent) {
            (GeyserIntent::Off, GeyserIntent::Off) => true,
            (GeyserIntent::On(wanted), GeyserIntent::On(sent)) => geyser_elements(wanted, config) == geyser_elements(sent, config),
            _ => false,
        };
        if same {
            already_switching(sent_at, request != GeyserIntent::Off, notify);
            return None;
        }
    }
    if let (Some((GeyserIntent::On(sent), _, _)), Some(running)) = (memory.geyser.pending, running) {
        if level_matches(running, sent, config) {
            memory.elements.unsure = false;
        }
    }
    let on = matches!(request, GeyserIntent::On(_));
    if let Some(refused) = memory.refusal(on, running.is_some(), now, memory.geyser.last_load_w, config) {
        notify.push(Notice::info(GEYSER_TITLE, refused));
        return None;
    }
    memory.boost.stop();
    if on {
        memory.release_hold();
    } else {
        memory.hold_off(now);
    }
    let selected = memory.selected_on();
    let hot = memory.elements.hot;
    let control = &mut memory.geyser;
    let request = match request {
        GeyserIntent::On(target) if target > control.room_w + 1.0 => {
            match geyser_levels(config).into_iter().find(|level| *level <= control.room_w) {
                Some(level) => {
                    notify.push(Notice::info(GEYSER_TITLE, format!("{target:.0} W would overload the inverter with what else is on: {level:.0} W instead.")));
                    GeyserIntent::On(level)
                }
                None => {
                    notify.push(Notice::info(GEYSER_TITLE, "Nothing pressed: with what else is on (the hotplate?), the geyser would overload the inverter.".into()));
                    return None;
                }
            }
        }
        request => request,
    };
    control.pending = None;
    control.failed_on = None;
    control.idle_off = request == GeyserIntent::Off && running.is_none() && ahead.is_none();
    let buttons = match (request, ahead, running) {
        (GeyserIntent::On(target), Some((_, _, on)), _) => geyser_toggles(on, target, config),
        (GeyserIntent::Off, Some((_, _, on)), _) => elements_off(on),
        (GeyserIntent::On(target), None, None) => geyser_toggles(selected.unwrap_or_default(), target, config),
        (GeyserIntent::On(target), None, Some(r)) => geyser_elements(r.watts, config).and_then(|on| geyser_toggles(on, target, config)),
        (GeyserIntent::Off, None, Some(r)) => geyser_elements(r.watts, config).and_then(elements_off),
        (GeyserIntent::Off, None, None) => selected.and_then(elements_off),
    };
    control.press_from = ahead.map(|(_, _, on)| element_watts(on, config));
    let Some(buttons) = buttons else {
        let limit = control.run_end.filter(|until| now < *until).map_or_else(String::new, |until| format!(" until {}", clock_time(until)));
        let message = match (request, running) {
            (GeyserIntent::On(target), Some(r)) if level_matches(r, target, config) => format!("The geyser is already on at {target:.0} W{limit}."),
            (GeyserIntent::On(target), None) if !hot && !limit.is_empty() => format!("The geyser is already on at {target:.0} W{limit}."),
            (_, Some(r)) => format!("The geyser draws {:.0} W, which isn't a level the app knows. Set it on the panel.", r.watts),
            (GeyserIntent::On(_), None) if hot => "The geyser is already switched on: its thermostat has cut out, so the water is hot.".to_string(),
            (GeyserIntent::On(_), None) => "The geyser is already switched on, so nothing was pressed.".to_string(),
            _ => "The geyser is already off: it isn't drawing anything, so nothing was pressed.".to_string(),
        };
        notify.push(Notice::info(GEYSER_TITLE, message));
        return None;
    };
    let night_on = matches!(request, GeyserIntent::On(_)) && !daytime;
    if night_on {
        start_night_run(control, now);
    } else {
        end_run(control);
        if request == GeyserIntent::Off {
            control.topups.sun.since = None;
            control.topups.evening.since = None;
        }
    }
    control.quick = true;
    if request == GeyserIntent::Off || night_on {
        if request == GeyserIntent::Off {
            memory.holds.clear();
        }
        if let Some(slot) = control.burst_run.take().and_then(|index| control.bursts.get_mut(index)).filter(|_| night_on) {
            slot.closed = true;
        }
    }
    let added = match request {
        GeyserIntent::On(_) if night_on => Vec::new(),
        GeyserIntent::On(target) => geyser_elements(target, config)
            .map(|wanted| buttons.iter().copied().filter(|button| if *button == Button::W800 { wanted.0 } else { wanted.1 }).collect())
            .unwrap_or_default(),
        GeyserIntent::Off => Vec::new(),
    };
    control.manual = Some(ManualPress { pressed: buttons.clone(), added, toggle: false });
    let until = control.run_end.map_or_else(String::new, clock_time);
    let after = match request {
        GeyserIntent::On(_) if daytime => format!(" Then it watches the sun and battery for {GEYSER_WATCH_MINUTES} minutes and decides."),
        GeyserIntent::On(watts) if watts > config.geyser_low_watts.min(config.geyser_high_watts) + 1.0 => format!(
            " It switches itself off at {until}, or when the water is hot; switch it off sooner any time. Above 800 W it can trip the oven boost."
        ),
        GeyserIntent::On(_) => format!(" It switches itself off at {until}, or when the water is hot; switch it off sooner any time."),
        GeyserIntent::Off => String::new(),
    };
    let what = match request {
        GeyserIntent::On(watts) => format!("on at {watts:.0} W"),
        GeyserIntent::Off => "off".into(),
    };
    notify.push(Notice::info(GEYSER_TITLE, format!("You asked for the geyser {what}: pressing {}.{after}", names(&buttons))));
    Some(GeyserCommand { intent: request, buttons })
}

/// One element's button, pressed because the family clicked it. What it
/// does is worked out from what is drawing, else from what the app believes
/// is switched on, and then checked on the load like any other press.
fn toggle_element(
    memory: &mut LoadsMemory,
    button: Button,
    running: Option<&Running>,
    daytime: bool,
    now: NaiveDateTime,
    config: &AutomationConfig,
    notify: &mut Vec<Notice>,
) -> Option<GeyserCommand> {
    let flip = match button {
        Button::W800 => (true, false),
        Button::W1200 => (false, true),
        _ => return None,
    };
    let ahead = heading(memory, config);
    let believed_on = match running {
        Some(r) => geyser_elements(r.watts, config).or(memory.elements.selected).unwrap_or((false, false)),
        None if daytime && ahead.is_some() => (false, false),
        None => memory.elements.selected.unwrap_or((false, false)),
    };
    if let Some((_, sent_at, head)) = ahead {
        if (believed_on.0 ^ flip.0, believed_on.1 ^ flip.1) == head {
            already_switching(sent_at, head.0 | head.1, notify);
            return None;
        }
    }
    let now_on = ahead.map_or(believed_on, |(_, _, head)| head);
    let after = (now_on.0 ^ flip.0, now_on.1 ^ flip.1);
    let level: f64 = [(after.0, config.geyser_low_watts), (after.1, config.geyser_high_watts)].iter().filter(|(on, _)| *on).map(|(_, watts)| watts).sum();
    let intent = if level > 0.0 { GeyserIntent::On(level) } else { GeyserIntent::Off };
    let adding = (flip.0 && after.0) || (flip.1 && after.1);
    let low = config.geyser_low_watts.min(config.geyser_high_watts);
    let unplaced = running.is_none() && ahead.is_none() && memory.selected_on().is_none() && memory.geyser.hidden_w > low - tolerance(low);
    let blind = memory.geyser_unsure() || unplaced;
    if adding && memory.geyser.smart_load_on {
        notify.push(Notice::info(GEYSER_TITLE, belief::REFUSE_SMART_LOAD.into()));
        return None;
    }
    memory.boost.stop();
    if !blind && intent == GeyserIntent::Off {
        memory.hold_off(now);
    } else if !blind && adding {
        memory.release_hold();
    }
    let control = &mut memory.geyser;
    if adding && !blind && level > control.room_w + 1.0 {
        notify.push(Notice::info(GEYSER_TITLE, format!("Nothing pressed: {level:.0} W would overload the inverter with what else is on.")));
        return None;
    }
    control.pending = None;
    control.failed_on = None;
    control.press_from = ahead.map(|(_, _, head)| element_watts(head, config));
    control.idle_off = intent == GeyserIntent::Off && running.is_none() && ahead.is_none();
    control.card_press = true;
    control.quick = true;
    let night_on = adding && !daytime;
    if night_on {
        start_night_run(control, now);
        if let Some(slot) = control.burst_run.take().and_then(|index| control.bursts.get_mut(index)) {
            slot.closed = true;
        }
    } else if intent == GeyserIntent::Off {
        end_run(control);
        control.topups.sun.since = None;
        control.topups.evening.since = None;
    } else if adding && !control.run_day {
        end_run(control);
    }
    if !adding && !blind {
        memory.holds.retain(|hold| hold.button != button);
    }
    let held = adding && !blind && !night_on && control.run_end.is_none();
    control.manual = Some(ManualPress { pressed: vec![button], added: if held { vec![button] } else { Vec::new() }, toggle: true });
    if blind {
        control.blind_press = true;
        let limit = control.run_end.filter(|_| night_on).map(|until| format!(" If it went on, it switches itself off at {}.", clock_time(until))).unwrap_or_default();
        notify.push(Notice::info(GEYSER_TITLE, format!("Pressed {}; checking whether it went on or off.{limit}", button.label())));
        return Some(GeyserCommand { intent, buttons: vec![button] });
    }
    let what = if adding { "on" } else { "off" };
    let after = match control.run_end.filter(|_| night_on) {
        Some(until) => format!(" It switches itself off at {}, or when the water is hot; switch it off sooner any time.", clock_time(until)),
        None => String::new(),
    };
    notify.push(Notice::info(GEYSER_TITLE, format!("You pressed {}: switching that element {what}.{after}", button.label())));
    Some(GeyserCommand { intent, buttons: vec![button] })
}

/// With the ESP32 in charge, the plan becomes button presses. The geyser
/// stays powered on and only its 800 W and 1200 W elements are toggled, so
/// nothing drawing means no element is on (or the thermostat has cut out).
/// Presses are worked out from what the inverter sees drawing, never from
/// memory, and checked on a reading taken after them. A switch-on that still
/// draws nothing is not repeated: the water is probably hot, and control goes
/// back to reminders for the day; a geyser seen drawing when it should be off
/// is still switched off.
/// After an On press that left nothing drawing: the load fell by about the
/// pressed elements' power, so they were on already and the press toggled
/// them off. Hands back the fall and the same buttons to press again.
fn switched_off_by_press(control: &GeyserControl, config: &AutomationConfig) -> Option<(f64, Vec<Button>)> {
    let (before, buttons) = control.on_sent.as_ref()?;
    let pressed_w: f64 = buttons
        .iter()
        .map(|button| match button {
            Button::W800 => config.geyser_low_watts,
            Button::W1200 => config.geyser_high_watts,
            _ => 0.0,
        })
        .sum();
    let fell = before - control.last_load_w?;
    (pressed_w > 0.0 && (fell - pressed_w).abs() <= tolerance(pressed_w)).then(|| (fell, buttons.clone()))
}

fn merged_appliances(known: &[Appliance], learned: &[Appliance]) -> Vec<Appliance> {
    let mut merged = known.to_vec();
    for appliance in learned {
        match merged.iter_mut().find(|known| same_name(&known.name, &appliance.name)) {
            Some(known) => *known = appliance.clone(),
            None => merged.push(appliance.clone()),
        }
    }
    merged
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

fn long_run_minutes(usual: Option<f64>) -> i64 {
    usual.map_or(OTHER_MAX_MINUTES, |minutes| (minutes * OTHER_LONG_FACTOR).max(minutes + OTHER_LONG_MARGIN_MINUTES) as i64)
}

/// A jump nothing explained that matches an appliance the family named is
/// that appliance; the drop that matches it is it going off again.
fn track_others(
    memory: &mut LoadsMemory,
    before: Option<(NaiveDateTime, f64)>,
    appliances: &[Appliance],
    now: NaiveDateTime,
    learned: &mut Vec<Appliance>,
) -> Option<(NaiveDateTime, f64)> {
    let usual = |name: &str| appliances.iter().find(|known| same_name(&known.name, name)).and_then(|known| known.minutes);
    let after = memory.detector.unplaced;
    if let Some((_, rise)) = before.filter(|_| after.is_none()) {
        let ended = memory
            .others
            .iter()
            .enumerate()
            .filter(|(_, other)| (other.watts - rise).abs() <= tolerance(rise))
            .min_by(|a, b| (a.1.watts - rise).abs().total_cmp(&(b.1.watts - rise).abs()))
            .map(|(index, _)| index);
        if let Some(index) = ended {
            let other = memory.others.remove(index);
            let minutes = (now - other.since).num_seconds() as f64 / 60.0;
            let usual_run = usual(&other.name).is_none_or(|usual| minutes <= long_run_minutes(Some(usual)) as f64);
            if let Some(known) = appliances.iter().find(|known| same_name(&known.name, &other.name)).filter(|_| usual_run) {
                let minutes = known.minutes.map_or(minutes, |was| (was * 2.0 + minutes) / 3.0);
                learned.push(Appliance { minutes: Some((minutes * 10.0).round() / 10.0), ..known.clone() });
            }
        }
    }
    if let Some((at, rise)) = after.filter(|(_, rise)| after != before && !memory.may_be_geyser(*rise)) {
        let matched = appliances
            .iter()
            .filter(|known| (known.watts - rise).abs() <= tolerance(known.watts))
            .min_by(|a, b| (a.watts - rise).abs().total_cmp(&(b.watts - rise).abs()));
        if let Some(known) = matched.filter(|known| !memory.others.iter().any(|other| same_name(&other.name, &known.name))) {
            tracing::info!("loads: a {rise:.0} W jump at {} matches the {}", clock_time(at), known.name);
            memory.others.push(OtherRun { name: known.name.clone(), watts: rise, since: at });
        }
    }
    let mut outlasted = None;
    memory.others.retain(|other| {
        let usual = usual(&other.name);
        let on = now - other.since < Duration::minutes(long_run_minutes(usual));
        if !on && usual.is_some() {
            outlasted = Some((other.since, other.watts));
        }
        on
    });
    outlasted
}

/// The family named the load that's on: the jump nothing explained, or what
/// the app took for the hotplate. The app learns its size from that.
fn name_load(
    memory: &mut LoadsMemory,
    name: &str,
    input: &LoadsInput,
    now: NaiveDateTime,
    flexible_w: f64,
    learned: &mut Vec<Appliance>,
    infos: &mut Vec<Notice>,
) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    let others_w: f64 = memory.others.iter().map(|other| other.watts).sum();
    let hotplate = memory
        .hotplate
        .running
        .as_ref()
        .zip(input.load_w)
        .map(|(run, load)| (run.since, (load - run.base_w - flexible_w - others_w).max(0.0)))
        .filter(|(_, watts)| *watts >= MIN_STEP_W);
    let unplaced = memory.detector.unplaced.filter(|(at, _)| now - *at <= Duration::minutes(UNPLACED_MINUTES));
    let unknown = (memory.geyser.unknown_w >= MIN_STEP_W).then_some((now, memory.geyser.unknown_w));
    let Some((since, watts)) = unplaced.or(hotplate).or(unknown) else {
        infos.push(Notice::info(OTHER_TITLE, format!("Nothing unexplained is on right now, so the app can't tell how much the {name} draws. Name it while it's on.")));
        return;
    };
    if hotplate.is_some_and(|(_, share)| (share - watts).abs() <= tolerance(watts)) {
        memory.hotplate.running = None;
        memory.hotplate.asking = None;
    }
    let watts = watts.round();
    let appliance = match input.appliances.iter().find(|known| same_name(&known.name, name)) {
        Some(known) => Appliance { watts: ((known.watts + watts) / 2.0).round(), ..known.clone() },
        None => Appliance { name: name.to_string(), watts, minutes: None },
    };
    tracing::info!("loads: the family named the {watts:.0} W load since {} the {}", clock_time(since), appliance.name);
    memory.others.retain(|other| !same_name(&other.name, name) && (other.watts - watts).abs() > tolerance(watts));
    memory.others.push(OtherRun { name: appliance.name.clone(), watts, since });
    memory.detector.unplaced = Some((since, watts));
    memory.ai.answers.push(format!(
        "{} — the {:.1} kW load on since {} is the {}: not one of the loads. List it in others.",
        now.format("%H:%M"),
        watts / 1000.0,
        since.format("%H:%M"),
        appliance.name
    ));
    memory.ai.next_at = Some(now);
    infos.push(Notice::info(
        OTHER_TITLE,
        format!("Got it: the {:.1} kW load since {} is the {}. The app knows it by its size from now on.", watts / 1000.0, clock_time(since), appliance.name),
    ));
    learned.push(appliance);
}

fn element_watts(state: (bool, bool), config: &AutomationConfig) -> f64 {
    (if state.0 { config.geyser_low_watts } else { 0.0 }) + (if state.1 { config.geyser_high_watts } else { 0.0 })
}

fn press_labels(pressed: (bool, bool)) -> String {
    let buttons: Vec<Button> = [(pressed.0, Button::W800), (pressed.1, Button::W1200)].into_iter().filter_map(|(on, button)| on.then_some(button)).collect();
    names(&buttons)
}

fn believed_elements(judge: &PressJudge, config: &AutomationConfig) -> (bool, bool) {
    judge.believed_w.and_then(|watts| geyser_elements(watts, config)).unwrap_or((false, false))
}

fn step_fits(change: f64, expected: f64) -> bool {
    (change - expected).abs() <= tolerance(expected)
        || (change.signum() == expected.signum() && change.abs() >= expected.abs() * ELEMENT_DRAW_SHARE && change.abs() <= expected.abs() * 1.2)
}

fn press_candidates(judge: &PressJudge, config: &AutomationConfig) -> Vec<PressCandidate> {
    let believed = believed_elements(judge, config);
    let options = |pressed: bool, believed: bool| if pressed { vec![false, true] } else { vec![believed] };
    let slack = |watts: f64| (watts * 0.15).max(150.0);
    let mut candidates = Vec::new();
    for low in options(judge.pressed.0, believed.0) {
        for high in options(judge.pressed.1, believed.1) {
            let prior = (low, high);
            let after = (low ^ judge.pressed.0, high ^ judge.pressed.1);
            let (was_w, now_w) = (element_watts(prior, config), element_watts(after, config));
            if judge.before_w + slack(was_w) < was_w || judge.readings.iter().any(|load| load + slack(now_w) < now_w) {
                continue;
            }
            let expected = now_w - was_w;
            let mut candidate = PressCandidate { prior, after, expected, matches: 0, first_match: None };
            for load in &judge.readings {
                let change = load - judge.before_w;
                if step_fits(change, expected) {
                    candidate.matches += 1;
                    candidate.first_match.get_or_insert(change);
                }
            }
            candidates.push(candidate);
        }
    }
    candidates
}

/// The one state the readings settle on. A belief the load could still hold is overturned only when the load was calm before the press and every reading since fits the other state.
fn judge_outcome(judge: &PressJudge, config: &AutomationConfig) -> Option<PressCandidate> {
    if judge.readings.is_empty() {
        return None;
    }
    let candidates = press_candidates(judge, config);
    let best = candidates.iter().filter(|candidate| candidate.matches > 0).max_by_key(|candidate| candidate.matches)?;
    if candidates.iter().any(|other| other.prior != best.prior && other.matches >= best.matches) {
        return None;
    }
    let believed = believed_elements(judge, config);
    let belief_stands = !judge.blind && candidates.iter().any(|candidate| candidate.prior == believed);
    if belief_stands && best.prior != believed && !(judge.calm && best.matches == judge.readings.len() && best.matches >= JUDGE_NEED_MATCHES) {
        return None;
    }
    let need = if judge.readings.len() == 1 { 1 } else { JUDGE_NEED_MATCHES };
    (best.matches >= need).then_some(*best)
}

fn press_explains(memory: &LoadsMemory, load: f64, config: &AutomationConfig) -> bool {
    let Some(judge) = memory.geyser.judge.as_ref().filter(|judge| !judge.late) else { return false };
    let open = memory.geyser.check.as_ref().is_some_and(|check| check.sent_at == judge.sent_at && check.state == CheckState::Checking);
    open && press_candidates(&PressJudge { readings: vec![load], ..judge.clone() }, config).iter().any(|candidate| candidate.matches > 0)
}

fn borne_out(control: &GeyserControl, watts: f64) -> bool {
    let Some(judge) = control.judge.as_ref().filter(|judge| !judge.late && Some(judge.sent_at) == control.last_sent_at) else { return true };
    let change = watts - judge.believed_w.unwrap_or(0.0);
    control.last_load_w.is_none_or(|load| (load - judge.before_w - change).abs() <= tolerance(watts))
}

fn judge_holds(control: &GeyserControl, running: Option<&Running>, sent_at: NaiveDateTime) -> bool {
    control
        .judge
        .as_ref()
        .is_some_and(|judge| !judge.late && judge.sent_at == sent_at && judge.moved && running.map(|r| r.watts) == judge.believed_w)
}

fn abandon_press(memory: &mut LoadsMemory, now: NaiveDateTime, what: &str) {
    let sent_at = memory.geyser.check.as_ref().map(|check| check.sent_at);
    memory.geyser.pending = None;
    if memory.geyser.check.as_ref().is_some_and(|check| check.state == CheckState::Checking) {
        memory.geyser.checked(now, CheckState::NotConfirmed, "The load never showed clearly what the press did.".into());
    }
    if let Some(judge) = memory.geyser.judge.as_mut().filter(|judge| Some(judge.sent_at) == sent_at) {
        judge.late = true;
    }
    memory.geyser.unknown = true;
    memory.elements.unsure = true;
    memory.elements.at = Some(now);
    memory.elements.why = format!("{what} and the load never showed clearly what it did");
}

fn settle_press(memory: &mut LoadsMemory, judge: &PressJudge, best: PressCandidate, now: NaiveDateTime, config: &AutomationConfig, infos: &mut Vec<Notice>) {
    let watts = element_watts(best.after, config);
    if watts <= 0.0 && memory.still_room(now, config, infos) {
        return;
    }
    let change = best.first_match.unwrap_or(best.expected);
    let believed = believed_elements(judge, config);
    if let GeyserIntent::On(target) = judge.intent {
        let was = element_watts(believed, config);
        if !judge.blind && belief::either_rise(watts, target, change, was, config) {
            memory.hold_either(now, target, watts, change, was, config, infos);
            return;
        }
    }
    if watts > 0.0 {
        let since = memory.detector.running(LoadKind::Geyser).map_or(now, |running| running.since);
        memory.detector.running.insert(LoadKind::Geyser, Running { watts, since });
    } else {
        memory.detector.running.remove(&LoadKind::Geyser);
    }
    let pressed = press_labels(judge.pressed);
    memory.elements.set(best.after, now, format!("the load changed by {change:+.0} W after pressing {pressed}"));
    memory.geyser.unknown = false;
    memory.geyser.unknown_alerted = false;
    let wanted = match judge.intent {
        GeyserIntent::On(target) => geyser_elements(target, config),
        GeyserIntent::Off => Some((false, false)),
    };
    let landed = !judge.blind && wanted == Some(best.after);
    let corrected = !judge.blind && best.prior != believed;
    let state = if watts > 0.0 { format!("on at {watts:.0} W") } else { "off".to_string() };
    tracing::info!("loads: the load changed by {change:+.0} W after pressing {pressed}: the geyser is {state}");
    if judge.blind {
        let word = if change > 0.0 { "rose" } else { "fell" };
        memory.geyser.checked(now, CheckState::Confirmed, format!("The load {word} {:.0} W after the press: the geyser is {state}.", change.abs()));
        infos.push(Notice::info(GEYSER_TITLE, format!("The load {word} {:.0} W after pressing {pressed}: the geyser is {state}.", change.abs())));
    } else if landed {
        if memory.geyser.pending.is_some_and(|(_, at, _)| at == judge.sent_at) {
            memory.geyser.pending = None;
        }
        let note = if watts > 0.0 { format!("The load shows it drawing {watts:.0} W.") } else { "Nothing is drawing on the load: its elements are off.".to_string() };
        let note = if corrected { format!("{note} The app had it wrong before the press; the load's change ({change:+.0} W) corrected that.") } else { note };
        memory.geyser.checked(now, CheckState::Confirmed, note);
        let message = match judge.intent {
            GeyserIntent::On(target) => format!("Confirmed: the geyser is on at {target:.0} W (drawing {watts:.0} W)."),
            GeyserIntent::Off => "Confirmed: the geyser's elements are off.".to_string(),
        };
        let message = if corrected { format!("{message} The app had it wrong before the press; it is corrected.") } else { message };
        infos.push(Notice::info(GEYSER_TITLE, message));
    } else if judge.intent == GeyserIntent::Off && change > 0.0 && watts > 0.0 && memory.may_redo_off() {
        if memory.geyser.pending.is_some_and(|(_, at, _)| at == judge.sent_at) {
            memory.geyser.pending = None;
        }
        memory.geyser.redo_off = Some(best.after);
        memory.geyser.checked(now, CheckState::NotConfirmed, format!("The load rose {change:.0} W: the press switched an element on."));
        infos.push(Notice::info(
            GEYSER_TITLE,
            format!("The load rose {change:.0} W after pressing {pressed}: that switched an element on, so the app presses off once more."),
        ));
    } else {
        if memory.geyser.pending.is_some_and(|(_, at, _)| at == judge.sent_at) {
            memory.geyser.pending = None;
        }
        if judge.intent == GeyserIntent::Off && watts > 0.0 && memory.geyser.redone {
            memory.elements.doubt(now, format!("switching it off didn't work twice, last with {pressed}"));
        }
        memory.geyser.checked(now, CheckState::NotConfirmed, format!("The load changed by {change:+.0} W: the geyser is {state}, not what was asked."));
        infos.push(Notice::action(
            GEYSER_TITLE,
            format!("The load changed by {change:+.0} W after pressing {pressed}: the geyser is {state}, not what was asked. The app works from that now and hasn't pressed again."),
        ));
    }
    if watts <= 0.0 {
        memory.holds.clear();
        if judge.blind {
            memory.geyser.run_end = None;
        }
        if judge.blind && memory.geyser.manual_sent.is_some() {
            memory.hold_off(now);
        }
    } else if judge.blind && memory.geyser.manual_sent.is_some() {
        memory.release_hold();
    }
}

fn never_shown(which: &str) -> Notice {
    Notice::info(
        GEYSER_TITLE,
        format!(
            "The load never showed clearly what pressing {which} did (another load was changing too), so the app doesn't know which of the geyser's elements are on. It presses nothing on its own until it knows: say what the geyser is doing on the Devices page."
        ),
    )
}

fn give_up_on_outdated_off(memory: &mut LoadsMemory, now: NaiveDateTime, infos: &mut Vec<Notice>) {
    let Some((GeyserIntent::Off, sent_at, _)) = memory.geyser.pending else { return };
    let judged = memory.geyser.judge.as_ref().is_some_and(|judge| !judge.late && judge.sent_at == sent_at);
    if !memory.geyser.load_outdated || judged || now < sent_at + Duration::minutes(JUDGE_DEADLINE_MINUTES) {
        return;
    }
    let which = names(&memory.geyser.sent_buttons);
    abandon_press(memory, now, &format!("pressed {which} at {}", clock_time(sent_at)));
    infos.push(never_shown(&which));
}

fn judge_press(memory: &mut LoadsMemory, now: NaiveDateTime, fresh: Option<f64>, config: &AutomationConfig, infos: &mut Vec<Notice>) {
    let Some(mut judge) = memory.geyser.judge.take() else {
        let stuck = memory.geyser.in_day
            && memory
                .geyser
                .check
                .as_ref()
                .is_some_and(|check| check.state == CheckState::Checking && now >= check.sent_at + Duration::minutes(JUDGE_DEADLINE_MINUTES));
        if stuck {
            let sent_at = memory.geyser.check.as_ref().map_or(now, |check| check.sent_at);
            abandon_press(memory, now, &format!("a press at {} was never shown on the load", clock_time(sent_at)));
        }
        return;
    };
    let ours = memory.geyser.check.as_ref().filter(|check| check.sent_at == judge.sent_at).map(|check| check.state);
    let open = if judge.late { ours.is_some() } else { ours == Some(CheckState::Checking) };
    if !open {
        return;
    }
    let early = now < judge.sent_at + Duration::seconds(GEYSER_SETTLE_SECONDS);
    let shows_the_step = |judge: &PressJudge, load: f64| {
        let probe = PressJudge { readings: vec![load], ..judge.clone() };
        press_candidates(&probe, config).iter().any(|candidate| candidate.matches > 0)
    };
    let outdated = memory.geyser.load_outdated;
    let outdated_off = outdated && judge.intent == GeyserIntent::Off;
    if let Some(load) = fresh.filter(|load| !outdated_off && (!early || shows_the_step(&judge, *load))) {
        judge.readings.push(load);
        if judge.readings.len() > JUDGE_MAX_READINGS {
            judge.readings.remove(0);
        }
    }
    judge.moved = judge.readings.iter().any(|load| (load - judge.before_w).abs() > JUDGE_MOVED_W);
    let settled = judge_outcome(&judge, config).filter(|best| !outdated_off && !(outdated && element_watts(best.after, config) <= 0.0));
    if let Some(best) = settled {
        settle_press(memory, &judge, best, now, config, infos);
        return;
    }
    if !judge.late && now >= judge.sent_at + Duration::minutes(JUDGE_DEADLINE_MINUTES) {
        memory.geyser.judge = Some(judge.clone());
        abandon_press(memory, now, &format!("pressed {} at {}", press_labels(judge.pressed), clock_time(judge.sent_at)));
        infos.push(never_shown(&press_labels(judge.pressed)));
        return;
    }
    if judge.late && now >= judge.sent_at + Duration::minutes(JUDGE_LATE_MINUTES) {
        return;
    }
    memory.geyser.judge = Some(judge);
}

fn geyser_command(
    memory: &mut LoadsMemory,
    verdict: &Verdict,
    running: Option<&Running>,
    control_by: Control,
    now: NaiveDateTime,
    config: &AutomationConfig,
    notify: &mut Vec<Notice>,
) -> Option<GeyserCommand> {
    let hot_plausible = memory.hot_plausible(now, config);
    let not_hot_yet = memory.not_hot_yet(now, config);
    let held = memory.held_until(now).is_some();
    let timed = memory.timed_run();
    let may_redo = memory.may_redo_off();
    let read_since_press = memory
        .geyser
        .last_sent_at
        .is_none_or(|sent| memory.geyser.reading_at.is_some_and(|read| read >= sent + Duration::seconds(GEYSER_SETTLE_SECONDS)));
    let safety = memory.geyser.urgent || memory.geyser.evening_stop || (memory.geyser.grid_off && verdict.phase == LoadPhase::Stop);
    if safety && memory.elements.unsure && running.is_some() && memory.geyser.pending.is_none() && !memory.geyser.blocked_alerted {
        memory.geyser.blocked_alerted = true;
        notify.push(Notice::alert(GEYSER_TITLE, UNSURE_SAFETY_NOTE.into()));
    }
    let off_unseen = memory.geyser.load_outdated && matches!(memory.geyser.pending, Some((GeyserIntent::Off, _, _)));
    if memory.geyser.evening_stop || (memory.geyser.urgent && read_since_press) {
        if memory.geyser.pending.is_some() && memory.geyser.in_day {
            let sent = memory.geyser.last_sent_at.map_or_else(String::new, |at| format!(" at {}", clock_time(at)));
            abandon_press(memory, now, &format!("the house load came near the inverter's limit with a press{sent} not yet shown"));
            notify.push(Notice::alert(GEYSER_TITLE, UNKNOWN_OVERLOAD_NOTE.into()));
            memory.geyser.unknown_alerted = true;
            return None;
        }
        if off_unseen {
            return None;
        }
        memory.geyser.pending = None;
        memory.geyser.last_sent_at = None;
    }
    if off_unseen {
        return None;
    }
    let control = &mut memory.geyser;
    if let Some((intent, sent_at, _)) = control.pending {
        let fresh = control.reading_at.unwrap_or(now) >= sent_at + Duration::seconds(GEYSER_SETTLE_SECONDS);
        let waited = fresh && (control.quick || now - sent_at >= Duration::minutes(GEYSER_COMMAND_WAIT_MINUTES));
        match (intent, running) {
            (GeyserIntent::Off, None) if fresh && control.idle_off && memory.elements.unsure => {
                control.pending = None;
                control.checked(
                    now,
                    CheckState::NotConfirmed,
                    "Nothing was drawing, so the load can't show whether its elements are off.".into(),
                );
                notify.push(Notice::info(
                    GEYSER_TITLE,
                    "The geyser wasn't drawing, so the load can't show whether the press switched its elements off. Check the panel and say what the geyser is doing on the Devices page.".into(),
                ));
            }
            (GeyserIntent::Off, None) if fresh && belief::element_room(control.left_w, config) => {
                memory.still_room(now, config, notify);
                return None;
            }
            (GeyserIntent::Off, None) if fresh => {
                control.pending = None;
                control.checked(now, CheckState::Confirmed, "Nothing is drawing on the load: its elements are off.".into());
                notify.push(Notice::info(GEYSER_TITLE, "Confirmed: the geyser's elements are off.".into()));
                if !control.idle_off {
                    memory.elements.set((false, false), now, format!("the load stopped after pressing off at {}", clock_time(sent_at)));
                }
            }
            (GeyserIntent::On(target), Some(r)) if level_matches(r, target, config) => {
                control.pending = None;
                control.no_draw = 0;
                control.checked(now, CheckState::Confirmed, format!("The load shows it drawing {:.0} W.", r.watts));
                notify.push(Notice::info(GEYSER_TITLE, format!("Confirmed: the geyser is on at {target:.0} W (drawing {:.0} W).", r.watts)));
            }
            (GeyserIntent::Off, Some(r)) if fresh && !control.drawing_before_press && may_redo && geyser_elements(r.watts, config).is_some() => {
                control.pending = None;
                control.idle_off = false;
                control.redo_off = geyser_elements(r.watts, config);
                control.checked(now, CheckState::NotConfirmed, format!("The load rose to {:.0} W after the press: it switched an element on.", r.watts));
                if let Some(selected) = control.redo_off {
                    memory.elements.set(selected, now, format!("the load rose to {:.0} W after pressing", r.watts));
                }
                notify.push(Notice::info(
                    GEYSER_TITLE,
                    format!("The geyser draws {:.0} W after the press, so it was already off and the press switched an element on: the app presses off once more.", r.watts),
                ));
                return None;
            }
            (GeyserIntent::Off, Some(r)) if fresh && !control.drawing_before_press => {
                control.pending = None;
                control.idle_off = false;
                let again = control.redone;
                let state = if control.manual_sent.is_some() { CheckState::Confirmed } else { CheckState::NotConfirmed };
                control.checked(now, state, format!("The load rose to {:.0} W after the press: it switched an element on.", r.watts));
                notify.push(Notice::action(
                    GEYSER_TITLE,
                    format!(
                        "The geyser wasn't drawing before the press and draws {:.0} W after it, so it was already off and the press switched an element on. The app takes it as on and hasn't pressed again: press Off to switch it off.",
                        r.watts
                    ),
                ));
                if let Some(selected) = geyser_elements(r.watts, config) {
                    memory.elements.set(selected, now, format!("the load rose to {:.0} W after pressing", r.watts));
                }
                if again {
                    memory.elements.doubt(now, "switching it off switched it on twice".into());
                }
                for button in control.manual_sent.take().map(|manual| manual.pressed).unwrap_or_default() {
                    memory.holds.retain(|hold| hold.button != button);
                    if !held {
                        memory.holds.push(Hold { button, since: now, heated_s: 0.0, day: memory.geyser.in_day, own: true });
                    }
                }
                return None;
            }
            _ if !waited => return None,
            _ if judge_holds(control, running, sent_at) => return None,
            (GeyserIntent::On(_), Some(r)) if geyser_elements(r.watts, config).is_none() => {
                control.pending = None;
                control.checked(now, CheckState::Confirmed, format!("On, drawing {:.0} W; that isn't a level the app knows.", r.watts));
            }
            (GeyserIntent::On(_), None) if belief::element_room(control.left_w, config) && switched_off_by_press(control, config).is_none() => {
                let left = control.left_w;
                control.pending = None;
                control.checked(now, CheckState::NotConfirmed, format!("About {left:.0} W is on that the load can't place."));
                memory.elements.doubt(now, format!("the load didn't show what the press did, and about {left:.0} W is still unexplained"));
                return None;
            }
            (GeyserIntent::On(target), None) if control.reheat_since.is_some() || control.topups.sun.since.is_some() => {
                let late = control.reheat_since.is_none();
                control.pending = None;
                control.reheat_since = None;
                if late {
                    control.topups.sun.since = None;
                    control.topups.sun.ended = true;
                } else {
                    control.reheated_at = Some(now);
                }
                memory.elements.mark_hot(geyser_elements(target, config), now);
                control.checked(now, CheckState::NotConfirmed, "No draw: its thermostat isn't calling for heat, so the water is still hot.".into());
                notify.push(Notice::info(
                    GEYSER_TITLE,
                    "The geyser didn't draw after the top-up press: its thermostat says the water is still hot.".into(),
                ));
                return None;
            }
            (GeyserIntent::On(target), None) if control.topups.evening.since.is_some() && !control.topups.evening.done && hot_plausible => {
                control.pending = None;
                control.topups.evening.done = true;
                memory.elements.mark_hot(geyser_elements(target, config), now);
                control.checked(now, CheckState::Confirmed, "No draw: its thermostat isn't calling for heat, so the water is still hot.".into());
                notify.push(Notice::info(
                    GEYSER_TITLE,
                    "Evening top-up done: the geyser didn't draw after the press, so its thermostat says the water is already hot.".into(),
                ));
                return None;
            }
            (GeyserIntent::On(_), None) if switched_off_by_press(control, config).is_some() => {
                let (fell, buttons) = switched_off_by_press(control, config)?;
                control.pending = None;
                control.on_sent = None;
                let (low, high) = memory.elements.selected.unwrap_or_default();
                let after = (low && !buttons.contains(&Button::W800), high && !buttons.contains(&Button::W1200));
                memory.elements.set(after, now, format!("the load fell by {fell:.0} W after pressing {}", names(&buttons)));
                control.checked(now, CheckState::NotConfirmed, format!("The load fell by {fell:.0} W: the press switched an element off."));
                notify.push(Notice::action(
                    GEYSER_TITLE,
                    format!(
                        "The load fell by {fell:.0} W after pressing {}: that element was already heating without the app knowing, so the press switched it off. The app takes it as off and hasn't pressed again.",
                        names(&buttons)
                    ),
                ));
                return None;
            }
            (GeyserIntent::On(target), None) if timed => {
                control.pending = None;
                control.checked(now, CheckState::NotConfirmed, "Nothing drew after the press: taken as switched on with the water hot.".into());
                notify.push(Notice::info(
                    GEYSER_TITLE,
                    "Pressed on, but the geyser didn't draw: taken as switched on with the water hot. The app switches it off when the run ends.".into(),
                ));
                memory.select_hot(target, now, config);
                return None;
            }
            (GeyserIntent::On(_), None) if !hot_plausible => {
                control.pending = None;
                control.no_draw += 1;
                let why = &not_hot_yet;
                memory.elements.doubt(now, "no draw after the press, though the water can't be hot yet".into());
                control.checked(now, CheckState::NotConfirmed, format!("No draw on the load: {why}."));
                let notice = if control.no_draw >= 2 {
                    control.failed_on = Some(now.date());
                    Notice::alert(GEYSER_TITLE, format!("The geyser still isn't drawing after two presses, and {why}. The ESP32's signal may not be reaching it: check the panel. Back to reminders for today."))
                } else {
                    Notice::info(GEYSER_TITLE, format!("Pressed on, but the load doesn't show the geyser drawing, and {why}: the press may have missed. The app doesn't press again until it knows what the geyser is doing."))
                };
                notify.push(notice);
                return None;
            }
            (GeyserIntent::On(target), None) => {
                control.pending = None;
                control.checked(
                    now,
                    CheckState::NotConfirmed,
                    "No draw on the load: enough heat has gone in today, so its thermostat says the water is hot.".into(),
                );
                notify.push(Notice::info(
                    GEYSER_TITLE,
                    format!(
                        "The ESP32 pressed the element buttons but the geyser isn't drawing power. {:.1} kWh has gone in today, enough to heat the tank, so its thermostat says the water is hot.",
                        memory.geyser_delivered_wh / 1000.0
                    ),
                ));
                memory.geyser_heated_at.get_or_insert(now);
                memory.last_hot_at = memory.geyser_heated_at;
                if memory.elements.unsure {
                    memory.elements.why = "no draw after the press: it didn't reach the geyser, or the water is already hot".into();
                } else {
                    memory.elements.mark_hot(geyser_elements(target, config), now);
                }
                return None;
            }
            _ => {}
        }
        let open = control.pending.is_some_and(|(_, at, _)| at == sent_at) && waited;
        if let Some(r) = running.filter(|r| open && !borne_out(control, r.watts)) {
            control.pending = None;
            memory.detector.running.remove(&LoadKind::Geyser);
            match intent {
                GeyserIntent::On(target) if !control.drawing_before_press && hot_plausible && !belief::element_room(control.left_w, config) => {
                    memory.elements.mark_hot(geyser_elements(target, config), now);
                    control.checked(now, CheckState::NotConfirmed, "The geyser didn't draw what was pressed: taken as switched on with the water hot.".into());
                }
                _ => {
                    memory.elements.doubt(now, format!("other loads changed after the press, so the {:.0} W the load showed can't be trusted", r.watts));
                    control.checked(now, CheckState::NotConfirmed, "The load didn't show what the press did.".into());
                }
            }
            return None;
        }
        if control.pending.is_some_and(|(_, at, _)| at == sent_at) && waited {
            control.pending = None;
            control.no_draw += 1;
            let twice = control.no_draw >= 2;
            if twice {
                control.failed_on = Some(now.date());
            }
            let after = if twice { " Back to reminders for today." } else { "" };
            let message = match (intent, running) {
                (GeyserIntent::Off, Some(r)) => format!("The geyser is still drawing {:.0} W: the press didn't get through, so switch its elements off by hand.{after}", r.watts),
                (GeyserIntent::On(target), Some(r)) => format!("The geyser is at {:.0} W, not {target:.0} W: the press didn't get through.{after}", r.watts),
                _ => format!("The geyser didn't do what the ESP32 asked: check the panel.{after}"),
            };
            let seen = match running {
                Some(r) => format!("Still drawing {:.0} W after the press.", r.watts),
                None => "The load didn't show the change.".into(),
            };
            let failed_again = control.redone && intent == GeyserIntent::Off;
            match running.and_then(|r| geyser_elements(r.watts, config).map(|selected| (selected, r.watts))) {
                Some((selected, watts)) => memory.elements.set(selected, now, format!("the load shows it drawing about {watts:.0} W")),
                None => memory.elements.doubt(now, "the load didn't show what the last press did".into()),
            }
            if failed_again {
                memory.elements.doubt(now, "switching it off didn't work twice".into());
            }
            control.checked(now, CheckState::NotConfirmed, seen);
            notify.push(Notice::alert(GEYSER_TITLE, message));
            return None;
        }
        if control.pending.is_some() {
            return None;
        }
    }
    if control_by == Control::VerifyOnly
        || (!control.evening_stop && control.last_sent_at.is_some_and(|at| now - at < Duration::minutes(GEYSER_COMMAND_GAP_MINUTES)))
    {
        return None;
    }
    if control.unknown || memory.elements.unsure {
        return None;
    }
    let full = control_by == Control::Full;
    if let Some(selected) = control.redo_off.take() {
        let buttons = elements_off(selected)?;
        control.redo_pending = true;
        control.idle_off = false;
        control.quick = true;
        notify.push(Notice::info(GEYSER_TITLE, format!("Pressing {} once more to switch the geyser's elements off.", names(&buttons))));
        return Some(GeyserCommand { intent: GeyserIntent::Off, buttons });
    }
    if let Some(selected) = control.idle_elements.take().filter(|_| running.is_none()) {
        let buttons = elements_off(selected)?;
        let level = [(selected.0, config.geyser_low_watts), (selected.1, config.geyser_high_watts)].iter().filter(|(on, _)| *on).map(|(_, w)| w).sum();
        control.idle_check = control.last_load_w.map(|load| (load, level));
        control.idle_off = true;
        control.quiet_press = control.topups.evening.since.is_some();
        notify.push(Notice::info(
            GEYSER_TITLE,
            format!("Pressing {} to switch the geyser's elements off, so it doesn't heat again on its own.", names(&buttons)),
        ));
        return Some(GeyserCommand { intent: GeyserIntent::Off, buttons });
    }
    let already_on = memory.elements.selected.is_some_and(|(low, high)| low || high);
    let command = match (verdict.phase, running) {
        (LoadPhase::Ready, None) if full && !already_on && control.unknown_w <= GEYSER_UNKNOWN_LOAD_W => GeyserCommand {
            intent: GeyserIntent::On(verdict.watts?),
            buttons: geyser_toggles((false, false), verdict.watts?, config)?,
        },
        (LoadPhase::Stop, Some(r)) if !full && verdict.watts.is_none() => {
            GeyserCommand { intent: GeyserIntent::Off, buttons: geyser_elements(r.watts, config).and_then(elements_off)? }
        }
        (LoadPhase::Stop, Some(r)) if full => {
            let on = geyser_elements(r.watts, config)?;
            match verdict.watts {
                Some(level) => GeyserCommand { intent: GeyserIntent::On(level), buttons: geyser_toggles(on, level, config)? },
                None => GeyserCommand { intent: GeyserIntent::Off, buttons: elements_off(on)? },
            }
        }
        (LoadPhase::Running, Some(r)) if full && verdict.watts.is_some_and(|watts| watts > r.watts + 1.0) => {
            let level = verdict.watts?;
            GeyserCommand { intent: GeyserIntent::On(level), buttons: geyser_toggles(geyser_elements(r.watts, config)?, level, config)? }
        }
        _ => return None,
    };
    if let GeyserIntent::On(level) = command.intent {
        let more = running.is_none_or(|r| level > r.watts + 1.0);
        if more && (held || (control.smart_load_on && control.grid_off)) {
            return None;
        }
    }
    let owned = control.owned_verdict;
    if let (GeyserIntent::On(level), Some(r)) = (command.intent, running) {
        if level < r.watts - 1.0 && !owned {
            control.stepped_down_at = Some(now);
        }
    }
    if matches!((command.intent, running), (GeyserIntent::Off, Some(_))) && !owned {
        control.stepped_down_at = Some(now);
    }
    control.idle_off = false;
    control.quick = false;
    let message = match (command.intent, running) {
        (GeyserIntent::On(watts), None) => format!("Switching the geyser on at {watts:.0} W ({}). {}", names(&command.buttons), verdict.note),
        (GeyserIntent::On(watts), Some(r)) if watts > r.watts => format!("Turning the geyser up to {watts:.0} W ({}). {}", names(&command.buttons), verdict.note),
        (GeyserIntent::On(watts), Some(_)) => format!("Turning the geyser down to {watts:.0} W ({}). {}", names(&command.buttons), verdict.note),
        (GeyserIntent::Off, _) => format!("Switching the geyser's elements off ({}). {}", names(&command.buttons), verdict.note),
    };
    notify.push(Notice::info(GEYSER_TITLE, message));
    Some(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::agent::{LoadsDecision, LoadsNotes, LoadsRun, LoadsRunning};
    use crate::automation::weather::{DayWeather, HourWeather};

    fn decision(running: &[(&str, f64, &str)], plan: &[(&str, &str, &str, f64)]) -> LoadsDecision {
        LoadsDecision {
            running: running.iter().map(|(load, watts, since)| LoadsRunning { load: (*load).into(), watts: *watts, since: (*since).into() }).collect(),
            others: Vec::new(),
            sure: true,
            question: String::new(),
            plan: plan
                .iter()
                .map(|(load, start, end, watts)| LoadsRun { load: (*load).into(), start: (*start).into(), end: (*end).into(), watts: *watts })
                .collect(),
            scooter_first: false,
            notes: LoadsNotes { geyser: "Geyser on at 1200 W — the sun carries it until 2 PM.".into(), ..LoadsNotes::default() },
            recheck_minutes: 15.0,
            reason: "The load jumped by 1200 W at 10:57 and stayed: the geyser.".into(),
            model: Some("test-model".into()),
        }
    }

    fn ai_step<'a>(now: NaiveDateTime, load: f64, sun: &'a Forecast, config: &'a AutomationConfig) -> LoadsInput<'a> {
        LoadsInput { ai_available: true, ..input(now, 99.0, 1380.0, load, Some(sun), config) }
    }

    fn at(hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 11, 3).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    fn config() -> AutomationConfig {
        AutomationConfig { pv_array_watts: 4000.0, hotplate_enabled: false, geyser_winter_only: false, ..AutomationConfig::default() }
    }

    fn sunny(peak: f64) -> Forecast {
        let hourly = (0..24)
            .map(|hour| {
                let radiation = if (8..=17).contains(&hour) { peak * (1.0 - ((hour as f64 - 12.5) / 5.0).powi(2)).max(0.0) } else { 0.0 };
                HourWeather { at: at(hour, 0), temp_c: None, cloud_pct: Some(10.0), radiation_w_m2: Some(radiation) }
            })
            .collect();
        let today = DayWeather { date: at(0, 0).date(), radiation_kwh_m2: None, sunshine_h: None, rain_prob_pct: None, temp_min_c: Some(24.0), sunrise: None, sunset: None };
        Forecast { hourly, daily: vec![today], ..Forecast::default() }
    }

    fn input<'a>(now: NaiveDateTime, soc: f64, pv: f64, load: f64, forecast: Option<&'a Forecast>, config: &'a AutomationConfig) -> LoadsInput<'a> {
        LoadsInput {
            now,
            daytime: true,
            sunset: at(17, 15),
            soc: Some(soc),
            rated_ah: 100.0,
            volts: 26.0,
            max_charge_a: Some(60.0),
            charge_a: Some(10.0),
            pv_w: Some(pv),
            load_w: Some(load),
            forecast,
            pv_ratio: 0.75,
            pv_curve: &[],
            sky_factor: None,
            typical_load: &|_| Some(300.0),
            tonight_needs_soc: Some(45.0),
            config,
            water_pending: false,
            geyser_done_on: None,
            geyser_skip_on: None,
            geyser_asks: None,
            ev_skip_on: None,
            hotplate_on: None,
            hotplate_skip_on: None,
            ev_checked_on: None,
            answer: None,
            edits: &[],
            ai_available: false,
            recent: &[],
            ev_reading: None,
            ev_reader_busy: false,
            remote_ready: false,
            end_ready: false,
            geyser_request: None,
            geyser_heard_at: None,
            geyser_heard_button: None,
            appliances: &[],
            namings: &[],
            grid_on: Some(true),
            solar_mode: false,
            battery_w: None,
            no_battery: false,
            press_on_load: false,
            automatic: true,
            topups: TopUpInput::default(),
            auto_off: None,
            smart_load_on: false,
            resume: false,
            boost: GeyserBoost::default(),
            history: &[],
        }
    }

    #[test]
    fn geyser_levels_are_both_high_and_low() {
        assert_eq!(geyser_levels(&config()), vec![2000.0, 1200.0, 800.0]);
    }

    fn sun_up(memory: &mut LoadsMemory, now: NaiveDateTime, watts: f64) {
        memory.new_day(now.date());
        memory.geyser.sun_window = (1..=3).map(|index| (now - Duration::minutes(index * 5), watts)).collect();
    }

    /// The panels have already been read long enough to call the day dull.
    fn dull(memory: &mut LoadsMemory, now: NaiveDateTime) {
        sun_up(memory, now, 150.0);
    }

    #[test]
    fn a_sunny_midday_with_a_full_battery_says_turn_the_geyser_on() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        sun_up(&mut memory, at(11, 0), 1500.0);
        let result = step(&mut memory, &input(at(11, 0), 100.0, 400.0, 300.0, Some(&sun), &config));
        assert_eq!(result.status.geyser.row.phase, LoadPhase::Ready);
        assert_eq!(result.status.geyser.row.watts, Some(800.0));
        assert!(result.notify.iter().any(|Notice { title, body, .. }| *title == GEYSER_TITLE && body.contains("The sun is up")), "{:?}", result.notify);
        assert!(result.status.projected_sunset_soc.unwrap() >= result.status.sunset_target_soc.unwrap());
    }

    #[test]
    fn a_dark_day_asks_the_family_and_says_so_once() {
        let config = config();
        let sky = sunny(120.0);
        let mut memory = LoadsMemory::default();
        dull(&mut memory, at(10, 30));
        let first = step(&mut memory, &LoadsInput { no_battery: true, ..input(at(10, 30), 55.0, 150.0, 300.0, Some(&sky), &config) });
        assert_eq!(first.status.geyser.row.phase, LoadPhase::Ask);
        assert!(first.status.geyser.row.note.as_deref().unwrap().contains("Cloudy: asked you at 10:30"), "{:?}", first.status.geyser.row.note);
        assert_eq!(first.asks.iter().filter(|ask| ask.about == AskAbout::Geyser).count(), 1);
        let again = step(&mut memory, &LoadsInput { no_battery: true, ..input(at(10, 35), 55.0, 150.0, 300.0, Some(&sky), &config) });
        assert!(again.notify.is_empty());
        assert!(again.asks.is_empty());
    }

    fn cold(mut forecast: Forecast) -> Forecast {
        forecast.daily[0].temp_min_c = Some(12.0);
        forecast
    }

    #[test]
    fn outside_winter_the_app_never_plans_or_presses_the_geyser() {
        let config = AutomationConfig { geyser_winter_only: true, geyser_auto_control: true, geyser_esp32_host: "esp".into(), ..config() };
        assert!(config.geyser_planned_on(at(10, 30).date()));
        let may = NaiveDate::from_ymd_opt(2026, 5, 12).unwrap();
        assert!(!config.geyser_planned_on(may));
        let sky = sunny(900.0);
        let mut memory = LoadsMemory::default();
        let mut result = LoadsStep::default();
        for minute in [0, 5, 10, 15, 20] {
            let now = may.and_hms_opt(11, minute, 0).unwrap();
            result = step(&mut memory, &input(now, 100.0, 2400.0, 300.0, Some(&sky), &config));
            assert!(result.geyser_command.is_none());
        }
        assert_eq!(result.status.geyser.row.phase, LoadPhase::Off);
        assert!(result.status.geyser_required.is_none());
        assert!(!result.status.plan.iter().any(|slot| slot.kind == LoadKind::Geyser));
    }

    #[test]
    fn a_cold_sunny_day_heats_the_geyser_on_the_sun_alone() {
        let config = config();
        let sky = cold(sunny(800.0));
        let mut memory = LoadsMemory::default();
        let result = step(&mut memory, &input(at(10, 0), 90.0, 1500.0, 300.0, Some(&sky), &config));
        assert!(result.status.plan.iter().any(|slot| slot.kind == LoadKind::Geyser && !slot.topped_up));
        assert!(!result.status.grid_now);
    }

    #[test]
    fn a_required_scooter_on_the_charger_is_not_unplugged_on_a_dark_day() {
        let config = config();
        let sky = sunny(120.0);
        let mut memory = LoadsMemory::default();
        let reading = Some(EvReading { soc: 60.0, at: at(9, 0), live: false });
        let tick = |memory: &mut LoadsMemory, now: NaiveDateTime, load: f64| {
            step(memory, &LoadsInput { ev_reading: reading.clone(), ..input(now, 55.0, 150.0, load, Some(&sky), &config) })
        };
        tick(&mut memory, at(10, 0), 300.0);
        tick(&mut memory, at(10, 2), 300.0 + config.ev_charger_watts);
        let result = tick(&mut memory, at(10, 4), 300.0 + config.ev_charger_watts);
        let ev = &result.status.ev.row;
        assert_eq!(ev.phase, LoadPhase::Running, "{:?}", ev.note);
        assert!(ev.note.as_deref().unwrap().contains("grid tops"), "{:?}", ev.note);
        assert!(result.status.grid_now);
        assert!(memory.grid_now().unwrap().contains("scooter"));
    }

    #[test]
    fn the_battery_lends_to_a_required_load_when_the_sun_refills_it_later() {
        let config = config();
        let sky = cold(sunny(900.0));
        let mut memory = LoadsMemory::default();
        let reading = Some(EvReading { soc: 60.0, at: at(8, 0), live: false });
        let tick = |memory: &mut LoadsMemory, now: NaiveDateTime, load: f64| {
            step(memory, &LoadsInput { ev_reading: reading.clone(), ..input(now, 90.0, 300.0, load, Some(&sky), &config) })
        };
        tick(&mut memory, at(8, 30), 300.0);
        tick(&mut memory, at(8, 32), 300.0 + config.ev_charger_watts);
        let result = tick(&mut memory, at(8, 34), 300.0 + config.ev_charger_watts);
        assert_eq!(result.status.ev.row.phase, LoadPhase::Running, "{:?}", result.status.ev.row.note);
        assert!(!result.status.grid_now, "a sunny day ahead refills what the battery lends now");
    }

    #[test]
    fn the_loads_leave_the_battery_as_full_as_the_sun_alone() {
        let config = config();
        let sun = sunny(600.0);
        let mut memory = LoadsMemory::default();
        let result = step(&mut memory, &input(at(10, 15), 50.0, 1200.0, 300.0, Some(&sun), &config));
        let target = result.status.sunset_target_soc.unwrap();
        assert!(result.status.projected_sunset_soc.unwrap() >= target - 0.5);
        assert!(result.status.full_by.is_some());
        assert!(!result.status.plan.is_empty());
    }

    fn cooking() -> AutomationConfig {
        AutomationConfig { hotplate_enabled: true, ..config() }
    }

    #[test]
    fn hotplate_levels_step_down_from_the_top() {
        assert_eq!(hotplate_levels(1000.0), vec![1000.0, 800.0, 400.0]);
        assert_eq!(hotplate_levels(1730.0)[..3], [1730.0, 1600.0, 1400.0]);
    }

    #[test]
    fn an_unasked_jump_while_cooking_is_likely_asks_about_the_hotplate() {
        let config = AutomationConfig { geyser_enabled: false, ..cooking() };
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        step(&mut memory, &input(at(11, 0), 100.0, 400.0, 300.0, Some(&sun), &config));
        let asked = step(&mut memory, &input(at(11, 2), 100.0, 2300.0, 2300.0, Some(&sun), &config));
        assert_eq!(asked.status.hotplate.row.phase, LoadPhase::Ask);
        assert_eq!(asked.status.hotplate.asking_w, Some(2000.0));
        assert!(asked.asks.iter().any(|ask| ask.title == HOTPLATE_TITLE && ask.about == AskAbout::Loads && ask.body.contains("is it the hotplate")));
        assert!(memory.detector.running(LoadKind::Geyser).is_none());
    }

    #[test]
    fn no_hands_the_jump_back_to_the_geyser() {
        let config = cooking();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        step(&mut memory, &input(at(11, 0), 100.0, 400.0, 300.0, Some(&sun), &config));
        step(&mut memory, &input(at(11, 2), 100.0, 2300.0, 2300.0, Some(&sun), &config));
        let mut answer = input(at(11, 4), 100.0, 2300.0, 2300.0, Some(&sun), &config);
        answer.answer = Some(LoadsAnswer::No);
        let result = step(&mut memory, &answer);
        assert_eq!(memory.detector.running(LoadKind::Geyser).map(|r| r.watts), Some(2000.0));
        assert_ne!(result.status.hotplate.row.phase, LoadPhase::Ask);
    }

    #[test]
    fn yes_tracks_the_hotplate_and_asks_to_turn_it_down_when_the_sun_falls_short() {
        let config = AutomationConfig { geyser_enabled: false, ..cooking() };
        let sun = sunny(500.0);
        let mut memory = LoadsMemory::default();
        step(&mut memory, &input(at(11, 0), 100.0, 400.0, 300.0, Some(&sun), &config));
        step(&mut memory, &input(at(11, 2), 100.0, 2500.0, 2500.0, Some(&sun), &config));
        let mut answer = input(at(11, 4), 100.0, 1400.0, 2500.0, Some(&sun), &config);
        answer.answer = Some(LoadsAnswer::Yes);
        answer.hotplate_on = Some(at(11, 4).date());
        let cooking = step(&mut memory, &answer);
        let hotplate = &cooking.status.hotplate;
        assert_eq!(hotplate.row.running_w, Some(2200.0));
        assert_eq!(hotplate.row.phase, LoadPhase::Stop);
        assert!(hotplate.row.watts.unwrap() < 2200.0);
        assert!(hotplate.row.note.as_deref().unwrap().contains("Turn the hotplate down"));
        let level_up = step(&mut memory, &{
            let mut next = input(at(11, 6), 100.0, 1400.0, 3100.0, Some(&sun), &config);
            next.hotplate_on = Some(at(11, 4).date());
            next
        });
        assert!(memory.detector.running(LoadKind::Ev).is_none());
        assert_eq!(level_up.status.hotplate.row.running_w, Some(2800.0));
    }

    fn cooking_on_a_full_battery(pv: f64, load: f64, battery_w: Option<f64>, pv_known: bool) -> (LoadsStep, LoadsMemory) {
        let config = AutomationConfig { geyser_enabled: false, ..cooking() };
        let sun = sunny(500.0);
        let mut memory = LoadsMemory::default();
        step(&mut memory, &input(at(11, 0), 100.0, 400.0, 300.0, Some(&sun), &config));
        step(&mut memory, &input(at(11, 2), 100.0, 2500.0, 2500.0, Some(&sun), &config));
        let mut answer = input(at(11, 4), 100.0, pv, load, Some(&sun), &config);
        answer.answer = Some(LoadsAnswer::Yes);
        answer.hotplate_on = Some(at(11, 4).date());
        answer.battery_w = battery_w;
        if !pv_known {
            answer.pv_w = None;
        }
        (step(&mut memory, &answer), memory)
    }

    #[test]
    fn grid_power_is_not_called_the_sun_carrying_the_hotplate() {
        let (grid, _) = cooking_on_a_full_battery(905.0, 2176.0, Some(0.0), true);
        let row = &grid.status.hotplate.row;
        assert_eq!(row.phase, LoadPhase::Running);
        assert_eq!(
            row.note.as_deref(),
            Some("Mostly on the grid: the panels give 905 W and the house uses 2176 W, so about 1270 W comes from the grid.")
        );
        assert!(grid.notify.iter().all(|notice| notice.importance == Importance::Info), "{:?}", grid.notify.iter().map(|n| &n.body).collect::<Vec<_>>());

        let (sun, _) = cooking_on_a_full_battery(2100.0, 2176.0, Some(0.0), true);
        assert_eq!(sun.status.hotplate.row.phase, LoadPhase::Running);
        assert!(sun.status.hotplate.row.note.as_deref().unwrap().contains("the sun is carrying it"), "{:?}", sun.status.hotplate.row.note);

        let (partly, _) = cooking_on_a_full_battery(1500.0, 2176.0, Some(0.0), true);
        assert!(partly.status.hotplate.row.note.as_deref().unwrap().starts_with("Partly on the grid"), "{:?}", partly.status.hotplate.row.note);

        let (draining, _) = cooking_on_a_full_battery(905.0, 2176.0, Some(-1270.0), true);
        assert!(draining.status.hotplate.row.note.as_deref().unwrap().contains("the sun is carrying it") || draining.status.hotplate.row.phase != LoadPhase::Running);

        let (unknown, _) = cooking_on_a_full_battery(905.0, 2176.0, Some(0.0), false);
        let note = unknown.status.hotplate.row.note.as_deref().unwrap_or_default();
        assert!(!note.contains("the sun is carrying it"), "{note}");
    }

    #[test]
    fn the_loads_the_grid_tops_up_are_named_once_each() {
        let names = |list: &[&str]| join_loads(list.iter().map(|name| name.to_string()).collect());
        assert_eq!(names(&["the geyser", "the geyser"]), "the geyser");
        assert_eq!(names(&["the geyser", "the scooter", "the geyser"]), "the geyser and the scooter");
        assert_eq!(names(&["the geyser", "the scooter", "the motor", "the scooter"]), "the geyser, the scooter and the motor");
        assert_eq!(names(&[]), "the loads on now");
    }

    #[test]
    fn the_grid_share_is_the_house_load_the_panels_and_the_battery_leave() {
        assert_eq!(grid_share(Some(905.0), Some(2176.0), Some(0.0), false), GridShare::Grid { pv: 905.0, load: 2176.0, share: 1271.0 });
        assert_eq!(grid_share(Some(2100.0), Some(2176.0), Some(0.0), false), GridShare::Sun);
        assert_eq!(grid_share(Some(905.0), Some(2176.0), Some(-1271.0), false), GridShare::Sun);
        assert_eq!(grid_share(Some(905.0), Some(2176.0), Some(500.0), false), GridShare::Grid { pv: 905.0, load: 2176.0, share: 1271.0 });
        assert_eq!(grid_share(None, Some(2176.0), Some(0.0), false), GridShare::Unknown);
        assert_eq!(grid_share(Some(905.0), None, Some(0.0), false), GridShare::Unknown);
        assert_eq!(grid_share(Some(905.0), Some(2176.0), None, false), GridShare::Unknown);
        assert_eq!(grid_share(Some(905.0), Some(2176.0), None, true), GridShare::Grid { pv: 905.0, load: 2176.0, share: 1271.0 });
    }

    #[test]
    fn a_due_load_is_not_promised_more_sun_while_the_grid_feeds_the_house() {
        let slot = Slot { kind: LoadKind::Ev, start: at(11, 0), end: at(12, 0), watts: 1000.0, partial: false, topped_up: true };
        let ready = || Verdict { phase: LoadPhase::Ready, note: "Plug in the scooter.".into(), watts: Some(1000.0), slot: Some(slot.clone()) };
        let on_grid = GridShare::Grid { pv: 905.0, load: 2176.0, share: 1271.0 };
        assert_eq!(sun_carries(ready(), None, true, on_grid).note, "Plug in the scooter.");
        assert_eq!(sun_carries(ready(), None, true, GridShare::Unknown).note, "Plug in the scooter.");
        assert!(sun_carries(ready(), None, true, GridShare::Sun).note.contains("switch it on now"));
    }

    #[test]
    fn the_session_ends_once_the_hotplate_has_been_off_a_while() {
        let config = cooking();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let today = at(11, 0).date();
        let tick = |memory: &mut LoadsMemory, now: NaiveDateTime, load: f64, answer: Option<LoadsAnswer>| {
            let mut next = input(now, 100.0, 1500.0, load, Some(&sun), &config);
            next.answer = answer;
            next.hotplate_on = (now > at(11, 2)).then_some(today);
            step(memory, &next)
        };
        tick(&mut memory, at(11, 0), 300.0, None);
        tick(&mut memory, at(11, 2), 1800.0, None);
        tick(&mut memory, at(11, 4), 1800.0, Some(LoadsAnswer::Yes));
        tick(&mut memory, at(12, 0), 300.0, None);
        assert!(memory.hotplate.running.is_some());
        let done = tick(&mut memory, at(12, 11), 300.0, None);
        assert!(memory.hotplate.running.is_none());
        assert_eq!(done.status.hotplate.row.phase, LoadPhase::Done);
    }

    #[test]
    fn a_cooking_day_plans_a_session_and_the_day_after_does_not() {
        let config = cooking();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let today = step(&mut memory, &input(at(9, 30), 100.0, 1500.0, 300.0, Some(&sun), &config));
        assert!(today.status.hotplate.cooking_day);
        let session = today.status.plan.iter().find(|s| s.kind == LoadKind::Hotplate).unwrap();
        assert_eq!(session.watts, config.hotplate_watts);
        assert_eq!(session.end - session.start, Duration::minutes(150));
        assert!(session.start >= at(10, 0) && session.end <= at(15, 0));

        let mut memory = LoadsMemory::default();
        let mut after = input(at(9, 30), 100.0, 1500.0, 300.0, Some(&sun), &config);
        after.hotplate_on = Some(at(9, 30).date() - Duration::days(1));
        let after = step(&mut memory, &after);
        assert!(!after.status.hotplate.cooking_day);
        assert!(after.status.plan.iter().all(|s| s.kind != LoadKind::Hotplate));
        assert!(after.status.hotplate.row.note.as_deref().unwrap().contains("next one"));
    }

    #[test]
    fn fridays_and_cold_nights_put_the_geyser_first() {
        let config = cooking();
        let sun = sunny(800.0);
        let tuesday = input(at(9, 30), 100.0, 1500.0, 300.0, Some(&sun), &config);
        assert_eq!(geyser_first_reason(&tuesday), None);
        let friday = LoadsInput { now: at(9, 30) + Duration::days(3), ..input(at(9, 30), 100.0, 1500.0, 300.0, Some(&sun), &config) };
        assert_eq!(geyser_first_reason(&friday).as_deref(), Some("Friday: everyone bathes"));
        let mut cold = sunny(800.0);
        for hour in &mut cold.hourly {
            hour.temp_c = Some(7.0);
        }
        cold.hourly.extend((0..24).map(|hour| HourWeather {
            at: at(hour, 0) - Duration::days(1),
            temp_c: Some(7.0),
            cloud_pct: None,
            radiation_w_m2: None,
        }));
        let chilly = input(at(9, 30), 100.0, 1500.0, 300.0, Some(&cold), &config);
        assert!(geyser_first_reason(&chilly).unwrap().contains("7°C"));
    }

    #[test]
    fn with_no_provider_the_loads_never_ask_the_ai_or_read_the_scooter() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let step_off = |memory: &mut LoadsMemory| {
            step(memory, &LoadsInput { automatic: false, ..ai_step(at(11, 25), 1370.0, &sun, &config) })
        };
        let result = step_off(&mut memory);
        assert!(result.ai_request.is_none() && result.ev_read.is_none() && result.geyser_command.is_none());
        assert!(step(&mut memory, &ai_step(at(11, 26), 1370.0, &sun, &config)).ai_request.is_some());
    }

    #[test]
    fn the_ai_is_asked_at_the_start_and_again_on_a_big_change_in_the_load() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let first = step(&mut memory, &ai_step(at(11, 25), 1370.0, &sun, &config));
        let (input, checker) = first.ai_request.expect("asked at the start");
        assert_eq!(input.load_w, Some(1370.0));
        assert_eq!(input.time, "11:25");
        let answer = decision(&[("geyser", 1200.0, "10:57")], &[("geyser", "10:57", "13:30", 1200.0)]);
        memory.apply_ai(checker.check(&answer).unwrap(), &answer, Some(1370.0), at(11, 25));
        assert!(step(&mut memory, &ai_step(at(11, 27), 1390.0, &sun, &config)).ai_request.is_none());
        assert!(step(&mut memory, &ai_step(at(11, 39), 2200.0, &sun, &config)).ai_request.is_none(), "within 15 minutes of the last ask");
        assert!(step(&mut memory, &ai_step(at(11, 40), 2200.0, &sun, &config)).ai_request.is_some());
        assert!(step(&mut memory, &ai_step(at(11, 50), 2200.0, &sun, &config)).ai_request.is_none());
        assert!(step(&mut memory, &ai_step(at(12, 20), 2200.0, &sun, &config)).ai_request.is_none());
        assert!(step(&mut memory, &ai_step(at(12, 25), 2200.0, &sun, &config)).ai_request.is_some());
    }

    #[test]
    fn the_ai_cant_put_the_geyser_on_when_nothing_was_pressed_since_its_elements_went_off() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let mut input = ai_step(at(12, 50), 1100.0, &sun, &config);
        input.remote_ready = true;
        let (ai_input, checker) = step(&mut memory, &input).ai_request.unwrap();
        assert!(serde_json::to_string(&ai_input).unwrap().contains("it is not running"));
        let wrong = checker.check(&decision(&[("geyser", 800.0, "12:26")], &[])).unwrap_err();
        assert!(wrong.iter().any(|problem| problem.contains("can't be on")), "{wrong:?}");
        assert!(checker.check(&decision(&[("hotplate", 800.0, "12:26")], &[])).is_ok());
    }

    #[test]
    fn the_checker_wants_the_running_loads_to_explain_the_house_load() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let (_, checker) = step(&mut memory, &ai_step(at(11, 25), 1370.0, &sun, &config)).ai_request.unwrap();
        let nothing = checker.check(&decision(&[], &[])).unwrap_err();
        assert!(nothing[0].contains("isn't listed is on"), "{nothing:?}");
        let too_much = checker.check(&decision(&[("geyser", 2000.0, "10:57")], &[])).unwrap_err();
        assert!(too_much[0].contains("more than the 1370 W"), "{too_much:?}");
        let odd_level = checker.check(&decision(&[("geyser", 1500.0, "10:57")], &[])).unwrap_err();
        assert!(odd_level[0].contains("exactly"), "{odd_level:?}");
        assert!(checker.check(&decision(&[("geyser", 1200.0, "10:57")], &[("geyser", "10:57", "13:30", 1200.0)])).is_ok());
    }

    #[test]
    fn the_checker_holds_the_ai_to_the_windows_and_the_battery_rules() {
        let config = cooking();
        let sun = sunny(500.0);
        let mut memory = LoadsMemory::default();
        let mut late = ai_step(at(11, 25), 300.0, &sun, &config);
        late.hotplate_on = Some(at(11, 25).date());
        let (_, checker) = step(&mut memory, &late).ai_request.unwrap();
        let problems = checker.check(&decision(&[], &[("hotplate", "11:30", "14:00", 1800.0)])).unwrap_err();
        assert!(problems.iter().any(|p| p.contains("cooked today already")), "{problems:?}");
        assert!(checker.check(&decision(&[], &[("geyser", "15:00", "17:00", 2000.0)])).is_ok(), "the geyser follows its own rules, so a run for it is ignored");
    }

    #[test]
    fn a_checked_decision_runs_the_card_and_fills_in_what_the_geyser_already_gave() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let (_, checker) = step(&mut memory, &ai_step(at(11, 25), 1370.0, &sun, &config)).ai_request.unwrap();
        let answer = decision(&[("geyser", 1200.0, "10:57")], &[("geyser", "10:57", "13:30", 1200.0)]);
        let verified = checker.check(&answer).unwrap();
        memory.apply_ai(verified, &answer, Some(1370.0), at(11, 25));
        let shown = step(&mut memory, &ai_step(at(11, 26), 1370.0, &sun, &config));
        assert!(shown.ai_request.is_none());
        assert_eq!(shown.status.ai.mode, AiMode::Ai);
        assert_eq!(shown.status.geyser.row.phase, LoadPhase::Running);
        assert_eq!(shown.status.geyser.row.running_w, Some(1200.0));
        assert!(shown.status.geyser.row.note.as_deref().unwrap().contains("1200 W"), "{:?}", shown.status.geyser.row.note);
        assert!(shown.status.geyser.delivered_kwh >= 0.5, "{}", shown.status.geyser.delivered_kwh);
    }

    #[test]
    fn a_question_is_sent_once_and_a_no_drops_the_guess_and_asks_again() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let (_, checker) = step(&mut memory, &ai_step(at(11, 25), 1370.0, &sun, &config)).ai_request.unwrap();
        let mut unsure = decision(&[("geyser", 1200.0, "10:57")], &[("geyser", "10:57", "13:30", 1200.0)]);
        unsure.sure = false;
        unsure.question = "Is the geyser on at 1200 W?".into();
        memory.apply_ai(checker.check(&unsure).unwrap(), &unsure, Some(1370.0), at(11, 25));
        let asked = step(&mut memory, &ai_step(at(11, 26), 1370.0, &sun, &config));
        assert_eq!(asked.status.question.as_ref().map(|q| q.text.as_str()), Some("Is the geyser on at 1200 W?"));
        assert!(asked.asks.iter().any(|ask| ask.title == LOADS_TITLE && ask.body.starts_with("Is the geyser on")));
        assert!(step(&mut memory, &ai_step(at(11, 27), 1370.0, &sun, &config)).asks.is_empty());
        let mut no = ai_step(at(11, 28), 1370.0, &sun, &config);
        no.answer = Some(LoadsAnswer::No);
        let after = step(&mut memory, &no);
        assert!(after.status.question.is_none());
        assert!(memory.detector.running(LoadKind::Geyser).is_none());
        let (input, _) = after.ai_request.expect("asked again after the answer");
        assert!(input.answers[0].contains("the family said no"));
    }

    #[test]
    fn one_guess_of_the_hotplate_doesnt_make_it_a_cooking_day() {
        let config = cooking();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let (_, checker) = step(&mut memory, &ai_step(at(11, 39), 1363.0, &sun, &config)).ai_request.unwrap();
        let guess = decision(&[("hotplate", 1200.0, "10:34")], &[("hotplate", "11:39", "1:00 PM", 1200.0)]);
        memory.apply_ai(checker.check(&guess).unwrap(), &guess, Some(1363.0), at(11, 39));
        assert!(!step(&mut memory, &ai_step(at(11, 41), 1363.0, &sun, &config)).hotplate_cooked);
        let geyser = decision(&[("geyser", 1200.0, "10:57")], &[("geyser", "11:44", "14:00", 1200.0)]);
        memory.apply_ai(checker.check(&geyser).unwrap(), &geyser, Some(1363.0), at(11, 44));
        let after = step(&mut memory, &ai_step(at(11, 46), 1363.0, &sun, &config));
        assert!(!after.hotplate_cooked);
        assert_ne!(after.status.hotplate.row.phase, LoadPhase::Done);

        memory.apply_ai(checker.check(&guess).unwrap(), &guess, Some(1363.0), at(12, 0));
        memory.apply_ai(checker.check(&guess).unwrap(), &guess, Some(1363.0), at(12, 15));
        assert!(step(&mut memory, &ai_step(at(12, 31), 1363.0, &sun, &config)).hotplate_cooked);
    }

    #[test]
    fn an_edit_overrides_what_the_app_guessed_and_binds_the_ai() {
        let config = cooking();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        step(&mut memory, &input(at(11, 0), 100.0, 1500.0, 300.0, Some(&sun), &config));
        step(&mut memory, &input(at(11, 2), 100.0, 1500.0, 1500.0, Some(&sun), &config));
        memory.geyser_heated_at = Some(at(13, 12));
        memory.geyser_delivered_wh = 2700.0;

        let edits = [
            LoadEdit { load: LoadKind::Geyser, state: EditState::Off, watts: None, kwh: Some(1.4), soc: None },
            LoadEdit { load: LoadKind::Hotplate, state: EditState::On, watts: Some(1500.0), kwh: None, soc: None },
        ];
        let mut edited = ai_step(at(13, 20), 1700.0, &sun, &config);
        edited.edits = &edits;
        edited.hotplate_on = Some(at(13, 20).date());
        edited.geyser_skip_on = Some(at(13, 20).date());
        let result = step(&mut memory, &edited);
        assert!(memory.geyser_heated_at.is_none());
        assert_eq!(result.status.geyser.delivered_kwh, 1.4);
        assert_ne!(result.status.geyser.row.phase, LoadPhase::Done);
        assert_eq!(result.status.hotplate.row.running_w, Some(1500.0));

        let (input, checker) = result.ai_request.expect("asked after the edit");
        assert!(input.answers.iter().any(|said| said.contains("geyser to off: switched off by hand")));
        let contradicts = decision(&[("geyser", 1200.0, "10:57"), ("hotplate", 200.0, "13:20")], &[]);
        let problems = checker.check(&contradicts).unwrap_err();
        assert!(problems.iter().any(|p| p.contains("says the geyser is off")), "{problems:?}");
        let verdict = checker.check(&decision(&[("hotplate", 1500.0, "13:20")], &[("hotplate", "13:20", "14:30", 1500.0)]));
        assert!(verdict.is_ok(), "{verdict:?}");
    }

    #[test]
    fn two_live_reads_tell_whether_the_scooter_is_charging() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let read = |soc: f64, hour: u32, minute: u32| EvReading { soc, at: at(hour, minute), live: true };
        let tick = |memory: &mut LoadsMemory, reading: EvReading, now: NaiveDateTime| {
            let mut next = ai_step(now, 1600.0, &sun, &config);
            next.ev_reading = Some(reading);
            step(memory, &next)
        };
        tick(&mut memory, read(68.0, 13, 20), at(13, 20));
        assert!(memory.detector.running(LoadKind::Ev).is_none());
        let rose = tick(&mut memory, read(72.0, 13, 35), at(13, 35));
        let charger = memory.detector.running(LoadKind::Ev).expect("charging");
        assert_eq!(charger.watts, config.ev_charger_watts);
        assert!(charger.since >= at(13, 20) && charger.since < at(13, 35));
        assert!(rose.status.ev.charge_check.as_deref().unwrap().starts_with("Charging: 68.0% at 13:20"));
        let (input, checker) = rose.ai_request.expect("the AI hears about it");
        assert!(input.answers.iter().any(|said| said.contains("so it is charging")));
        assert!(checker.check(&decision(&[], &[])).unwrap_err().iter().any(|p| p.contains("says the scooter is on")));

        let same = tick(&mut memory, read(72.0, 13, 50), at(13, 50));
        assert!(memory.detector.running(LoadKind::Ev).is_none());
        assert!(same.status.ev.charge_check.as_deref().unwrap().starts_with("Not charging"));
    }

    #[test]
    fn a_live_read_above_the_last_known_percent_means_charging() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let mut first = ai_step(at(13, 0), 1600.0, &sun, &config);
        first.ev_reading = Some(EvReading { soc: 72.0, at: at(13, 0), live: false });
        step(&mut memory, &first);
        let mut live = ai_step(at(14, 3), 1600.0, &sun, &config);
        live.ev_reading = Some(EvReading { soc: 81.0, at: at(14, 3), live: true });
        let result = step(&mut memory, &live);
        assert!(memory.detector.running(LoadKind::Ev).is_some());
        assert!(result.status.ev.charge_check.as_deref().unwrap().starts_with("Charging: 72.0% last known"));
    }

    #[test]
    fn the_base_house_load_leaves_out_loads_that_run_part_of_the_hour() {
        let day = at(12, 0).date();
        let samples: Vec<Sample> = (1..=7)
            .flat_map(|back| {
                (0..12).map(move |minute| Sample {
                    at: (day - Duration::days(back)).and_hms_opt(12, minute * 5, 0).unwrap(),
                    soc: Some(100.0),
                    load_w: Some(if minute < 8 { 1350.0 } else { 150.0 }),
                    pv_w: Some(1400.0),
                    battery_a: Some(0.0),
                    battery_v: Some(26.0),
                    grid_on: Some(true),
                    grid_basis: String::new(),
                    mode: Some("SBG".into()),
                    source: String::new(),
                })
            })
            .collect();
        let base = crate::automation::history::day_base_profile(&samples, day, 7);
        assert_eq!(base.iter().find(|h| h.hour == 12).map(|h| h.load_w), Some(150.0));
    }

    fn with_tomorrow(mut forecast: Forecast, radiation_kwh_m2: f64) -> Forecast {
        let tomorrow = at(12, 0).date() + Duration::days(1);
        forecast.daily.push(DayWeather { date: tomorrow, radiation_kwh_m2: Some(radiation_kwh_m2), sunshine_h: None, rain_prob_pct: None, temp_min_c: None, sunrise: None, sunset: None });
        forecast
    }

    fn scooter_at<'a>(now: NaiveDateTime, soc: f64, sun: &'a Forecast, config: &'a AutomationConfig) -> LoadsInput<'a> {
        LoadsInput { ev_reading: Some(EvReading { soc, at: at(9, 0), live: false }), ..input(now, 100.0, 1500.0, 300.0, Some(sun), config) }
    }

    #[test]
    fn the_scooter_is_read_live_once_a_day_from_the_check_time() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        assert_ne!(step(&mut memory, &input(at(10, 29), 100.0, 1500.0, 300.0, Some(&sun), &config)).ev_read, Some(true));
        assert_eq!(step(&mut memory, &input(at(10, 30), 100.0, 1500.0, 300.0, Some(&sun), &config)).ev_read, Some(true));
        assert_ne!(step(&mut memory, &input(at(10, 45), 100.0, 1500.0, 300.0, Some(&sun), &config)).ev_read, Some(true), "30 minutes between tries");
        let read = step(&mut memory, &LoadsInput {
            ev_reading: Some(EvReading { soc: 96.0, at: at(10, 31), live: true }),
            ..input(at(11, 0), 100.0, 1500.0, 300.0, Some(&sun), &config)
        });
        assert!(read.ev_checked);
        assert_eq!(read.status.ev.checked_at, Some(at(10, 31)));
        assert_ne!(step(&mut memory, &input(at(11, 31), 100.0, 1500.0, 300.0, Some(&sun), &config)).ev_read, Some(true));

        let mut saved = LoadsMemory::default();
        let mut checked = input(at(11, 0), 100.0, 1500.0, 300.0, Some(&sun), &config);
        checked.ev_checked_on = Some(at(11, 0).date());
        assert_ne!(step(&mut saved, &checked).ev_read, Some(true), "already done today, before a restart");
    }

    #[test]
    fn an_unreachable_scooter_is_tried_three_times() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let tries = [(10, 30), (11, 0), (11, 30), (12, 0), (12, 30)]
            .iter()
            .filter(|(h, m)| step(&mut memory, &input(at(*h, *m), 100.0, 1500.0, 300.0, Some(&sun), &config)).ev_read == Some(true))
            .count();
        assert_eq!(tries, 3);
        assert!(step(&mut memory, &input(at(12, 40), 100.0, 1500.0, 300.0, Some(&sun), &config)).status.ev.check_failed);
    }

    #[test]
    fn at_or_below_the_threshold_the_scooter_charges_today() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let result = step(&mut memory, &scooter_at(at(10, 0), 72.0, &sun, &config));
        assert_eq!(result.status.ev.charge_today, Some(true));
        assert!(result.status.plan.iter().any(|slot| slot.kind == LoadKind::Ev));
    }

    #[test]
    fn after_sunset_the_scooter_is_not_asked_to_charge_today() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let mut night = scooter_at(at(22, 0), 79.0, &sun, &config);
        night.daytime = false;
        assert_eq!(step(&mut memory, &night).status.ev.charge_today, None);
    }

    #[test]
    fn above_the_threshold_with_a_good_tomorrow_no_charge_is_needed() {
        let config = config();
        let sun = with_tomorrow(sunny(800.0), 3.6);
        let mut memory = LoadsMemory::default();
        let result = step(&mut memory, &scooter_at(at(10, 0), 96.0, &sun, &config));
        assert_eq!(result.status.ev.charge_today, Some(false));
        assert_eq!(result.status.ev.row.phase, LoadPhase::Done);
        assert!(result.status.ev.row.note.as_deref().unwrap().starts_with("No charge needed"));
        assert!(result.status.plan.iter().all(|slot| slot.kind != LoadKind::Ev));
    }

    #[test]
    fn above_the_threshold_it_charges_when_tomorrow_is_cloudy_and_today_sunny() {
        let config = config();
        let sun = with_tomorrow(sunny(800.0), 0.4);
        let mut memory = LoadsMemory::default();
        let result = step(&mut memory, &scooter_at(at(10, 0), 90.0, &sun, &config));
        assert_eq!(result.status.ev.charge_today, Some(true));
        assert!(result.status.ev.charge_rule.as_deref().unwrap().contains("tomorrow looks too cloudy"));
        assert!(result.status.plan.iter().any(|slot| slot.kind == LoadKind::Ev));
    }

    #[test]
    fn a_charge_once_started_goes_on_to_full_even_above_the_threshold() {
        let config = config();
        let sun = with_tomorrow(sunny(800.0), 3.6);
        let mut memory = LoadsMemory::default();
        step(&mut memory, &scooter_at(at(9, 0), 75.0, &sun, &config));
        step(&mut memory, &input(at(9, 2), 100.0, 1500.0, 900.0, Some(&sun), &config));
        let unplugged = step(&mut memory, &LoadsInput {
            ev_reading: Some(EvReading { soc: 86.0, at: at(11, 0), live: true }),
            ..input(at(11, 0), 100.0, 1500.0, 300.0, Some(&sun), &config)
        });
        assert_eq!(unplugged.status.ev.charge_today, Some(true));
        assert!(unplugged.status.ev.charge_rule.as_deref().unwrap().contains("finishing today's charge to 100%"));
        let tomorrow = step(&mut memory, &scooter_at(at(11, 0) + Duration::days(1), 86.0, &sun, &config));
        assert_ne!(tomorrow.status.ev.charge_today, Some(true));
        assert_eq!(memory.ev.finishing_on, None);
    }

    #[test]
    fn plug_in_reminders_repeat_every_half_hour_until_the_charger_shows_up() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let reminded = |result: &LoadsStep| result.notify.iter().any(|Notice { title, body, .. }| *title == EV_TITLE && body.starts_with("Plug in"));
        assert!(reminded(&step(&mut memory, &scooter_at(at(11, 0), 72.0, &sun, &config))));
        assert!(!reminded(&step(&mut memory, &input(at(11, 15), 100.0, 1500.0, 300.0, Some(&sun), &config))));
        assert!(reminded(&step(&mut memory, &input(at(11, 30), 100.0, 1500.0, 300.0, Some(&sun), &config))));
        let plugged = step(&mut memory, &input(at(11, 32), 100.0, 1500.0, 900.0, Some(&sun), &config));
        assert_eq!(plugged.status.ev.row.phase, LoadPhase::Running);
        assert!(!reminded(&step(&mut memory, &input(at(12, 2), 100.0, 1500.0, 900.0, Some(&sun), &config))));
    }

    #[test]
    fn the_checker_holds_the_ai_to_the_scooter_rule() {
        let config = config();
        let fine = with_tomorrow(sunny(800.0), 3.6);
        let mut memory = LoadsMemory::default();
        let (_, checker) = step(&mut memory, &LoadsInput { ai_available: true, ..scooter_at(at(10, 0), 96.0, &fine, &config) }).ai_request.unwrap();
        let problems = checker.check(&decision(&[], &[("scooter", "10:00", "10:30", 600.0)])).unwrap_err();
        assert!(problems.iter().any(|p| p.contains("no charge needed today")), "{problems:?}");

        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let (_, checker) = step(&mut memory, &LoadsInput { ai_available: true, ..scooter_at(at(10, 0), 72.0, &sun, &config) }).ai_request.unwrap();
        let problems = checker.check(&decision(&[], &[])).unwrap_err();
        assert!(problems.iter().any(|p| p.contains("must charge today")), "{problems:?}");
    }

    #[test]
    fn the_checker_uses_the_sky_the_readings_show_not_the_forecast() {
        let config = config();
        let sun = sunny(800.0);

        let dark: Vec<PvPoint> = (0..96)
            .map(|step| {
                let at = at(0, 0) + Duration::minutes(15 * step);
                PvPoint { at, watts: if (7..17).contains(&at.hour()) { 450.0 } else { 0.0 } }
            })
            .collect();
        let mut memory = LoadsMemory::default();
        let (request, _) = step(
            &mut memory,
            &LoadsInput { ai_available: true, pv_curve: &dark, sky_factor: Some(0.3), ..input(at(9, 5), 46.0, 450.0, 150.0, Some(&sun), &config) },
        )
        .ai_request
        .unwrap();
        assert!(request.hours.iter().all(|hour| hour.sun_w <= 450.0), "{:?}", request.hours);
        assert_eq!(request.sky_vs_forecast_pct, Some(30.0));
    }

    #[test]
    fn a_motor_already_on_is_not_held_against_the_ai_on_a_dark_day() {
        let config = config();
        let sun = sunny(800.0);
        let dark: Vec<PvPoint> = (0..96)
            .map(|step| {
                let at = at(0, 0) + Duration::minutes(15 * step);
                PvPoint { at, watts: if (7..17).contains(&at.hour()) { 450.0 } else { 0.0 } }
            })
            .collect();
        let mut memory = LoadsMemory::default();
        let tick = |memory: &mut LoadsMemory, now: NaiveDateTime, load: f64, ai: bool| {
            step(
                memory,
                &LoadsInput { water_pending: true, ai_available: ai, pv_curve: &dark, ..input(now, 50.0, 450.0, load, Some(&sun), &config) },
            )
        };
        tick(&mut memory, at(11, 58), 200.0, false);
        tick(&mut memory, at(12, 0), 1200.0, false);
        let (_, checker) = tick(&mut memory, at(12, 2), 1200.0, true).ai_request.unwrap();
        let motor = decision(&[("water", 1000.0, "12:00")], &[("water", "12:00", "12:30", 1000.0)]);
        assert!(checker.check(&motor).is_ok(), "{:?}", checker.check(&motor));
    }

    #[test]
    fn a_nearly_full_scooter_is_not_charged_for_a_cloudy_tomorrow() {
        let config = config();
        let sun = with_tomorrow(sunny(800.0), 0.4);
        let mut memory = LoadsMemory::default();
        let result = step(&mut memory, &scooter_at(at(10, 0), 99.0, &sun, &config));
        assert_eq!(result.status.ev.charge_today, Some(false));
        assert!(result.status.plan.iter().all(|slot| slot.kind != LoadKind::Ev));
    }

    #[test]
    fn a_motor_run_that_stops_asks_whether_the_tank_is_full() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let tick = |memory: &mut LoadsMemory, now: NaiveDateTime, load: f64| {
            step(memory, &LoadsInput { water_pending: true, ..input(now, 100.0, 1500.0, load, Some(&sun), &config) })
        };
        tick(&mut memory, at(11, 0), 300.0);
        tick(&mut memory, at(11, 2), 1300.0);
        assert!(tick(&mut memory, at(11, 15), 1300.0).status.tank_question.is_none());
        let stopped = tick(&mut memory, at(11, 22), 300.0);
        assert_eq!(stopped.status.tank_question, Some(at(11, 22)));
        let edits = [LoadEdit { load: LoadKind::Water, state: EditState::Done, watts: None, kwh: None, soc: None }];
        let answered = step(&mut memory, &LoadsInput { edits: &edits, water_pending: false, ..input(at(11, 23), 100.0, 1500.0, 300.0, Some(&sun), &config) });
        assert!(answered.status.tank_question.is_none());
    }

    #[test]
    fn the_spare_sun_hours_start_now_and_carry_a_running_load_through_its_run() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        step(&mut memory, &input(at(10, 50), 100.0, 1500.0, 300.0, Some(&sun), &config));
        let result = step(&mut memory, &input(at(10, 52), 100.0, 1500.0, 1500.0, Some(&sun), &config));
        let hours = &result.status.sun_hours;
        assert_eq!(hours[0].at, at(10, 52));
        assert_eq!(hours[1].at, at(11, 0));
        assert_eq!(hours[0].loads_w, 1200.0);
        let geyser = result.status.plan.iter().find(|slot| slot.kind == LoadKind::Geyser).unwrap();
        let after = hours.iter().find(|hour| hour.at >= geyser.end).unwrap();
        assert_eq!(after.loads_w, 0.0);
        assert!(hours.last().unwrap().at < at(17, 15));
    }

    #[test]
    fn a_rejected_decision_falls_back_to_the_apps_plan() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        step(&mut memory, &ai_step(at(11, 25), 300.0, &sun, &config));
        memory.ai_rejected(at(11, 25), vec!["bad".into()], "x".into(), None);
        let shown = step(&mut memory, &ai_step(at(11, 26), 300.0, &sun, &config));
        assert_eq!(shown.status.ai.mode, AiMode::Fallback);
        assert_eq!(shown.status.ai.problems, vec!["bad".to_string()]);
        assert!(shown.status.plan.iter().any(|slot| slot.kind == LoadKind::Geyser));
    }

    #[test]
    fn a_full_battery_lets_the_scooter_start_now_beside_the_tank() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let mut now = input(at(10, 15), 100.0, 150.0, 160.0, Some(&sun), &config);
        now.water_pending = true;
        now.ev_reading = Some(EvReading { soc: 63.0, at: at(10, 10), live: false });
        let result = step(&mut memory, &now);
        let water = result.status.plan.iter().find(|s| s.kind == LoadKind::Water).unwrap();
        let ev = result.status.plan.iter().find(|s| s.kind == LoadKind::Ev).unwrap();
        assert_eq!(ev.start, at(10, 15));
        assert!(ev.end > water.start);
        assert_eq!(result.status.ev.row.phase, LoadPhase::Ready);
    }

    #[test]
    fn the_loads_draw_the_battery_no_lower_than_the_day_floor() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let result = step(&mut memory, &input(at(11, 0), 100.0, 400.0, 300.0, Some(&sun), &config));
        let pv_at = |at: NaiveDateTime| sun.radiation_during(at).map(|r| r * 4.0 * 0.75);
        let house = |_: u32| Some(300.0);
        let probe = Sun {
            now: at(11, 0),
            sunset: at(17, 15),
            soc: 100.0,
            rated_ah: 100.0,
            volts: 26.0,
            max_charge_a: Some(60.0),
            floor: config.min_soc_percent,
            day_low: config.day_low_soc,
            pv_now_w: Some(400.0_f64.max(pv_at(at(11, 0)).unwrap())),
            house_now_w: Some(300.0),
            pv_at: &pv_at,
            house_at: &house,
            spare_only: false,
        };
        let steps = steps(&probe);
        let mut extra = vec![0.0; steps.len()];
        for slot in &result.status.plan {
            for (i, step) in steps.iter().enumerate() {
                if step.start >= slot.start && step.start < slot.end {
                    extra[i] += slot.watts;
                }
            }
        }
        assert!(simulate(&probe, &steps, &extra).low_soc >= config.day_low_soc - 0.5);
    }

    #[test]
    fn detector_tells_the_loads_apart_by_their_step() {
        let config = config();
        let options = load_options(&config);
        let mut detector = Detector::default();
        assert!(detector.observe(at(11, 0), 300.0, &options, &[]).is_empty());
        assert_eq!(detector.observe(at(11, 2), 1510.0, &options, &[]), vec![Change::Started(LoadKind::Geyser, 1200.0)]);
        assert_eq!(detector.observe(at(11, 4), 2090.0, &options, &[]), vec![Change::Started(LoadKind::Ev, 600.0)]);
        assert_eq!(detector.observe(at(11, 6), 2890.0, &options, &[]), vec![Change::Level(LoadKind::Geyser, 1200.0, 2000.0)]);
        assert_eq!(detector.observe(at(11, 8), 900.0, &options, &[]), vec![Change::Stopped(LoadKind::Geyser, 2000.0)]);
        assert_eq!(detector.observe(at(11, 10), 250.0, &options, &[]), vec![Change::Stopped(LoadKind::Ev, 600.0)]);
    }

    #[test]
    fn an_appliance_going_off_isnt_taken_as_the_scooter() {
        let config = config();
        let options = load_options(&config);
        let mut detector = Detector::default();
        detector.observe(at(8, 15), 0.0, &options, &[]);
        assert_eq!(detector.observe(at(8, 17), 605.0, &options, &[]), vec![Change::Started(LoadKind::Ev, 600.0)]);
        assert!(detector.observe(at(8, 21), 1139.0, &options, &[]).is_empty());
        assert!(detector.observe(at(8, 23), 595.0, &options, &[]).is_empty());
        assert!(detector.running(LoadKind::Ev).is_some());
        assert_eq!(detector.observe(at(8, 30), 60.0, &options, &[]), vec![Change::Stopped(LoadKind::Ev, 600.0)]);
    }

    #[test]
    fn an_expected_load_wins_a_close_match() {
        let config = config();
        let options = load_options(&config);
        let mut detector = Detector::default();
        detector.observe(at(11, 0), 300.0, &options, &[]);
        assert_eq!(detector.observe(at(11, 2), 1400.0, &options, &[LoadKind::Water]), vec![Change::Started(LoadKind::Water, 1000.0)]);
    }

    #[test]
    fn a_geyser_found_lower_after_a_missed_reading_steps_down_instead_of_vanishing() {
        let config = config();
        let options = load_options(&config);
        let mut detector = Detector::default();
        detector.observe(at(10, 0), 250.0, &options, &[]);
        detector.observe(at(10, 2), 2250.0, &options, &[]);
        detector.last = None;
        let changes = detector.observe(at(11, 3), 1104.0, &options, &[]);
        assert_eq!(changes, vec![Change::Level(LoadKind::Geyser, 2000.0, 800.0)]);
        assert_eq!(detector.running(LoadKind::Geyser).map(|r| r.watts), Some(800.0));
    }

    #[test]
    fn a_load_that_vanished_between_reads_is_dropped() {
        let config = config();
        let options = load_options(&config);
        let mut detector = Detector::default();
        detector.observe(at(11, 0), 300.0, &options, &[]);
        detector.observe(at(11, 2), 2300.0, &options, &[]);
        let changes = detector.observe(at(11, 40), 350.0, &options, &[]);
        assert_eq!(changes, vec![Change::Lost(LoadKind::Geyser)]);
    }

    #[test]
    fn an_on_press_that_switched_off_a_hidden_element_is_taken_as_off_and_not_pressed_again() {
        let config = config();
        let mut memory = LoadsMemory::default();
        let mut notify = Vec::new();
        let on = Verdict { phase: LoadPhase::Ready, note: String::new(), watts: Some(800.0), slot: None };
        memory.geyser.last_load_w = Some(2200.0);
        let command = geyser_command(&mut memory, &on, None, Control::Full, at(11, 54), &config, &mut notify).unwrap();
        assert_eq!(command.buttons, vec![Button::W800]);
        memory.geyser_sent(&command, at(11, 54), Sent::Pressed);
        memory.geyser.last_load_w = Some(1489.0);
        memory.geyser.reading_at = Some(at(11, 58));
        assert!(geyser_command(&mut memory, &on, None, Control::Full, at(11, 58), &config, &mut notify).is_none());
        assert_eq!(memory.elements.selected, Some((false, false)));
        assert!(memory.geyser.failed_on.is_none() && memory.geyser.pending.is_none());
        assert!(notify.iter().any(|Notice { body: text, .. }| text.contains("already heating")));
    }

    #[test]
    fn the_thermostat_cutting_out_marks_the_water_hot() {
        let config = AutomationConfig { geyser_daily_kwh: 1.0, ..config() };
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        step(&mut memory, &input(at(11, 0), 100.0, 400.0, 300.0, Some(&sun), &config));
        step(&mut memory, &input(at(11, 2), 100.0, 1600.0, 1500.0, Some(&sun), &config));
        for minute in (10..=50).step_by(10) {
            step(&mut memory, &input(at(11, minute), 100.0, 1600.0, 1500.0, Some(&sun), &config));
        }
        let running = step(&mut memory, &input(at(12, 0), 100.0, 1600.0, 1500.0, Some(&sun), &config));
        assert_eq!(running.status.geyser.row.phase, LoadPhase::Running);
        let cut = step(&mut memory, &input(at(12, 2), 100.0, 300.0, 300.0, Some(&sun), &config));
        assert_eq!(cut.status.geyser.row.phase, LoadPhase::Done);
        assert!(cut.notify.iter().any(|Notice { body, .. }| body.contains("the water is hot")));
        assert!(cut.status.geyser.delivered_kwh >= 0.75);
    }

    #[test]
    fn a_short_run_that_stops_is_not_taken_as_hot_water() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        step(&mut memory, &input(at(11, 0), 100.0, 400.0, 300.0, Some(&sun), &config));
        step(&mut memory, &input(at(11, 2), 100.0, 1600.0, 1500.0, Some(&sun), &config));
        let off = step(&mut memory, &input(at(11, 4), 100.0, 300.0, 300.0, Some(&sun), &config));
        assert_ne!(off.status.geyser.row.phase, LoadPhase::Done);
        assert!(memory.geyser_heated_at.is_none());
        assert!(off.notify.iter().any(|Notice { body, .. }| body.contains("switched off by hand")));
    }

    #[test]
    fn the_geyser_is_switched_off_at_night() {
        let config = config();
        let mut memory = LoadsMemory::default();
        step(&mut memory, &input(at(18, 0), 80.0, 0.0, 300.0, None, &config));
        let mut night = input(at(18, 2), 80.0, 0.0, 1500.0, None, &config);
        night.daytime = false;
        let result = step(&mut memory, &night);
        assert_eq!(result.status.geyser.row.phase, LoadPhase::Stop);
    }

    fn night_input(now: NaiveDateTime, load: f64, remote_ready: bool, config: &AutomationConfig) -> LoadsInput<'_> {
        let mut night = input(now, 80.0, 0.0, load, None, config);
        night.daytime = false;
        night.remote_ready = remote_ready;
        night
    }

    fn left_on_tonight() -> (AutomationConfig, LoadsMemory) {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), dry_run: false, ..config() };
        let mut memory = running_app();
        memory.elements.set((false, true), at(14, 26), "the load shows it drawing about 1200 W at 2:26 PM".into());
        (config, memory)
    }

    #[test]
    fn an_element_left_on_is_switched_off_at_night_and_the_load_checks_it() {
        let (config, mut memory) = left_on_tonight();
        let first = step(&mut memory, &night_input(at(19, 0), 200.0, true, &config));
        let command = first.geyser_command.unwrap();
        assert_eq!(command, GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W1200] });
        memory.geyser_sent(&command, at(19, 0), Sent::Pressed);

        let seen = step(&mut memory, &night_input(at(19, 2), 1400.0, true, &config));
        assert!(seen.geyser_command.is_none(), "no second press on the spot");
        assert!(seen.notify.iter().any(|Notice { body, .. }| body.contains("switched an element on")));
        assert_eq!(memory.elements.selected, Some((false, true)));
        assert!(!memory.elements.unsure, "the load made it clear");
        let later = step(&mut memory, &night_input(at(19, 8), 1402.0, true, &config));
        assert_eq!(later.geyser_command, Some(GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W1200] }));
    }

    #[test]
    fn an_element_left_on_is_pressed_off_once_even_across_midnight() {
        let (config, mut memory) = left_on_tonight();
        let evening = step(&mut memory, &night_input(at(17, 30), 200.0, true, &config));
        memory.geyser_sent(&evening.geyser_command.unwrap(), at(17, 30), Sent::Pressed);
        memory.elements.set((false, true), at(23, 0), "the load shows it drawing about 1200 W".into());
        let next_morning = NaiveDate::from_ymd_opt(2026, 11, 4).unwrap().and_hms_opt(5, 40, 0).unwrap();
        assert!(step(&mut memory, &night_input(next_morning, 210.0, true, &config)).geyser_command.is_none());
        assert_eq!(night_of(next_morning), at(17, 30).date());
    }

    #[test]
    fn an_element_left_on_is_not_pressed_twice_in_a_night() {
        let (config, mut memory) = left_on_tonight();
        let command = step(&mut memory, &night_input(at(19, 0), 200.0, true, &config)).geyser_command.unwrap();
        memory.geyser_sent(&command, at(19, 0), Sent::Unsure);
        let quiet = step(&mut memory, &night_input(at(19, 3), 210.0, true, &config));
        assert!(quiet.notify.iter().any(|Notice { body, .. }| body.contains("can't show whether the press")));
        for minutes in [10, 30, 50] {
            assert!(step(&mut memory, &night_input(at(19, minutes), 200.0 + f64::from(minutes), true, &config)).geyser_command.is_none());
        }
    }

    #[test]
    fn an_element_left_on_with_the_esp32_offline_is_told_once() {
        let (config, mut memory) = left_on_tonight();
        let first = step(&mut memory, &night_input(at(19, 0), 200.0, false, &config));
        assert!(first.geyser_command.is_none());
        assert!(first.notify.iter().any(|Notice { body, .. }| body.contains("1200 W element is still switched on")));
        let later = step(&mut memory, &night_input(at(19, 30), 210.0, false, &config));
        assert!(later.notify.iter().all(|Notice { body, .. }| !body.contains("still switched on")));
    }

    #[test]
    fn an_element_button_toggles_just_that_element_from_what_is_on() {
        let (config, mut memory) = left_on_tonight();
        let sun = sunny(800.0);
        let mut click = auto_input(at(11, 0), 300.0, &sun, &config);
        click.geyser_request = Some(GeyserRequest::Toggle(Button::W800));
        let add = step(&mut memory, &click).geyser_command.unwrap();
        assert_eq!(add, GeyserCommand { intent: GeyserIntent::On(2000.0), buttons: vec![Button::W800] }, "the 1200 W element is still switched on");
        memory.geyser_sent(&add, at(11, 0), Sent::Pressed);
        assert!(memory.elements.unsure, "the light waits for the load");
        assert_eq!(memory.elements.selected, Some((false, true)));
        step(&mut memory, &auto_input(at(11, 2), 2300.0, &sun, &config));
        assert_eq!(memory.elements.selected, Some((true, true)), "the load shows both on");
        assert!(!memory.elements.unsure);

        let mut click = auto_input(at(11, 3), 2310.0, &sun, &config);
        click.geyser_request = Some(GeyserRequest::Toggle(Button::W1200));
        let drop = step(&mut memory, &click).geyser_command.unwrap();
        assert_eq!(drop, GeyserCommand { intent: GeyserIntent::On(800.0), buttons: vec![Button::W1200] });
    }

    #[test]
    fn an_element_button_switches_off_an_idle_element() {
        let (config, mut memory) = left_on_tonight();
        let sun = sunny(800.0);
        let mut click = auto_input(at(11, 0), 300.0, &sun, &config);
        click.geyser_request = Some(GeyserRequest::Toggle(Button::W1200));
        let press = step(&mut memory, &click).geyser_command.unwrap();
        assert_eq!(press, GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W1200] }, "switched on and not drawing is hot, not off");

        let (config, mut memory) = left_on_tonight();
        let mut night = night_input(at(19, 0), 200.0, true, &config);
        night.geyser_request = Some(GeyserRequest::Toggle(Button::W1200));
        let off = step(&mut memory, &night).geyser_command.unwrap();
        assert_eq!(off, GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W1200] });
        assert!(memory.geyser.idle_off);
        memory.geyser_sent(&off, at(19, 0), Sent::Pressed);
        assert!(memory.elements.unsure, "nothing was drawing, so the light can't be decided yet");
        let after = step(&mut memory, &night_input(at(19, 3), 210.0, true, &config));
        assert!(after.notify.iter().any(|Notice { body, .. }| body.contains("Check the panel")));
    }

    fn hot_by_afternoon() -> (AutomationConfig, LoadsMemory) {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), dry_run: false, ..config() };
        let mut memory = running_app();
        memory.geyser_heated_at = Some(at(12, 25));
        memory.geyser_delivered_wh = 2900.0;
        memory.geyser.reheated_at = Some(at(13, 30));
        memory.elements.set((false, false), at(14, 31), "the app pressed 1200 W".into());
        (config, memory)
    }

    fn rules_config() -> AutomationConfig {
        AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), dry_run: false, ..config() }
    }

    fn day_at(now: NaiveDateTime, soc: f64, pv: f64, load: f64, sky: &'static Forecast, config: &'static AutomationConfig) -> LoadsInput<'static> {
        let mut input = input(now, soc, pv, load, Some(sky), config);
        input.remote_ready = true;
        input
    }

    fn leak<T>(value: T) -> &'static T {
        Box::leak(Box::new(value))
    }

    fn cloudy_morning(config: &'static AutomationConfig, sky: &'static Forecast, memory: &mut LoadsMemory, from: (u32, u32), to: (u32, u32)) -> Vec<LoadsStep> {
        morning(config, sky, memory, from, to, false)
    }

    fn cloudy_morning_without_battery(config: &'static AutomationConfig, sky: &'static Forecast, memory: &mut LoadsMemory, from: (u32, u32), to: (u32, u32)) -> Vec<LoadsStep> {
        morning(config, sky, memory, from, to, true)
    }

    fn morning(config: &'static AutomationConfig, sky: &'static Forecast, memory: &mut LoadsMemory, from: (u32, u32), to: (u32, u32), no_battery: bool) -> Vec<LoadsStep> {
        let mut now = at(from.0, from.1);
        let mut steps = Vec::new();
        while now <= at(to.0, to.1) {
            steps.push(step(memory, &LoadsInput { no_battery, ..day_at(now, 55.0, 150.0, 300.0, sky, config) }));
            now += Duration::minutes(5);
        }
        steps
    }

    fn asks_about_geyser(steps: &[LoadsStep]) -> usize {
        steps.iter().flat_map(|step| &step.asks).filter(|ask| ask.about == AskAbout::Geyser).count()
    }

    #[test]
    fn once_the_sun_is_up_the_geyser_goes_on_at_800_whatever_the_source() {
        let (config, sky) = (leak(rules_config()), leak(sunny(800.0)));
        let mut memory = sunny_app(at(9, 30));
        let result = step(&mut memory, &day_at(at(9, 30), 70.0, 1800.0, 300.0, sky, config));
        assert_eq!(result.geyser_command.map(|c| c.intent), Some(GeyserIntent::On(800.0)), "{:?}", result.status.geyser.row.note);
        assert!(result.status.geyser.row.note.as_deref().unwrap().starts_with("The sun is up"));
        assert!(result.status.geyser_required.is_some());
        assert!(result.asks.is_empty());
    }

    #[test]
    fn the_sun_is_judged_on_a_half_hour_average_not_one_reading() {
        let (config, sky) = (leak(rules_config()), leak(sunny(150.0)));
        let mut memory = running_app();
        for minute in [0, 5, 10, 15] {
            let result = step(&mut memory, &day_at(at(8, minute), 55.0, 150.0, 300.0, sky, config));
            assert!(result.geyser_command.is_none());
        }
        let spike = step(&mut memory, &day_at(at(8, 20), 55.0, 1500.0, 300.0, sky, config));
        assert!(spike.geyser_command.is_none(), "{:?}", spike.status.geyser.row.note);
        assert_eq!(spike.status.geyser.row.phase, LoadPhase::Waiting);
    }

    #[test]
    fn a_held_back_battery_judges_the_sun_on_the_forecast() {
        let (config, sky) = (leak(rules_config()), leak(sunny(800.0)));
        let mut memory = running_app();
        let mut command = None;
        for minute in [0, 5, 10] {
            let result = step(&mut memory, &day_at(at(11, minute), 100.0, 350.0, 300.0, sky, config));
            command = command.or(result.geyser_command);
        }
        assert_eq!(command.map(|c| c.intent), Some(GeyserIntent::On(800.0)));
    }

    fn heating_at_800(config: &'static AutomationConfig, sky: &'static Forecast) -> LoadsMemory {
        let mut memory = sunny_app(at(11, 0));
        let command = step(&mut memory, &day_at(at(11, 0), 100.0, 400.0, 300.0, sky, config)).geyser_command.unwrap();
        memory.geyser_sent(&command, at(11, 0), Sent::Pressed);
        let on = step(&mut memory, &day_at(at(11, 3), 100.0, 400.0, 1100.0, sky, config));
        assert_eq!(on.status.geyser.row.running_w, Some(800.0));
        memory
    }

    #[test]
    fn a_higher_level_only_while_the_sun_left_today_refills_the_battery() {
        let (config, sky) = (leak(rules_config()), leak(sunny(800.0)));
        let mut memory = heating_at_800(config, sky);
        let up = step(&mut memory, &day_at(at(11, 20), 100.0, 2400.0, 1100.0, sky, config));
        assert_eq!(up.geyser_command.map(|c| c.intent), Some(GeyserIntent::On(2000.0)), "the highest level the sun covers: {:?}", up.status.geyser.row.note);

        let (dim, dark) = (leak(rules_config()), leak(sunny(150.0)));
        let mut memory = heating_at_800(dim, dark);
        let held = step(&mut memory, &day_at(at(11, 20), 60.0, 700.0, 1100.0, dark, dim));
        assert!(held.geyser_command.is_none(), "{:?}", held.status.geyser.row.note);
        assert_eq!(held.status.geyser.row.running_w, Some(800.0));
    }

    #[test]
    fn a_drain_never_switches_the_800_level_off_and_the_grid_covers_the_rest() {
        let (config, sky) = (leak(rules_config()), leak(sunny(300.0)));
        let mut memory = heating_at_800(config, sky);
        let draining = |minute: u32| {
            let mut input = day_at(at(11, minute), 85.0, 500.0, 1100.0, sky, config);
            input.battery_w = Some(-700.0);
            input
        };
        for minute in [15, 18, 21, 24, 27] {
            let result = step(&mut memory, &draining(minute));
            assert!(result.geyser_command.is_none(), "minute {minute}: {:?}", result.status.geyser.row.note);
            assert_ne!(result.status.geyser.row.phase, LoadPhase::Stop, "minute {minute}");
            assert_eq!(result.status.geyser.row.running_w, Some(800.0));
        }
        let last = step(&mut memory, &draining(30));
        assert!(last.status.grid_now, "the battery can't refill what it lends: Solar mode");
        assert!(last.status.geyser_required.is_some());
    }

    #[test]
    fn a_drain_steps_a_higher_level_down_to_800_not_off() {
        let (config, sky) = (leak(rules_config()), leak(sunny(150.0)));
        let mut memory = sunny_app(at(11, 0));
        memory.detector.running.insert(LoadKind::Geyser, Running { watts: 2000.0, since: at(10, 0) });
        memory.elements.set((true, true), at(10, 0), "test".into());
        let draining = |minute: u32| {
            let mut input = day_at(at(11, minute), 85.0, 400.0, 2300.0, sky, config);
            input.battery_w = Some(-900.0);
            input
        };
        step(&mut memory, &draining(0));
        let down = (3..=9).find_map(|minute| step(&mut memory, &draining(minute)).geyser_command).expect("steps down");
        assert_eq!(down.intent, GeyserIntent::On(800.0));
    }

    #[test]
    fn with_no_battery_the_family_is_asked_three_times_on_a_cloudy_morning_and_nothing_goes_on() {
        let (config, sky) = (leak(rules_config()), leak(sunny(120.0)));
        let mut memory = running_app();
        let steps = cloudy_morning_without_battery(config, sky, &mut memory, (8, 0), (11, 55));
        assert_eq!(asks_about_geyser(&steps), 3);
        assert!(steps.iter().all(|step| step.geyser_command.is_none()));
        let asked: Vec<_> = steps.iter().enumerate().filter(|(_, step)| !step.asks.is_empty()).map(|(index, _)| 8 * 60 + index as i64 * 5).collect();
        assert_eq!(asked, vec![9 * 60 + 30, 10 * 60 + 30, 11 * 60 + 30]);
        let last = steps.last().unwrap();
        assert_eq!(last.status.geyser.row.phase, LoadPhase::Ask);
        assert_eq!(last.status.geyser.row.note.as_deref(), Some("Cloudy: asked you at 11:30. It heats once the sun has 800 W to spare, or when you say On now."));
        assert!(last.status.geyser.asking_since.is_some());
        assert_eq!(steps[0].status.geyser.row.phase, LoadPhase::Waiting);
    }

    #[test]
    fn a_restart_continues_the_ask_count_instead_of_starting_over() {
        let (config, sky) = (leak(rules_config()), leak(sunny(120.0)));
        let mut memory = running_app();
        dull(&mut memory, at(9, 30));
        let first = cloudy_morning_without_battery(config, sky, &mut memory, (9, 30), (10, 35));
        assert_eq!(asks_about_geyser(&first), 2);
        let saved = memory.geyser_asks().unwrap();
        assert_eq!(saved.count, 2);

        let mut restarted = running_app();
        let mut asks = 0;
        let mut now = at(10, 40);
        while now <= at(11, 55) {
            let mut input = LoadsInput { no_battery: true, ..day_at(now, 55.0, 150.0, 300.0, sky, config) };
            input.geyser_asks = Some(saved);
            asks += asks_about_geyser(&[step(&mut restarted, &input)]);
            now += Duration::minutes(5);
        }
        assert_eq!(asks, 1);
    }

    #[test]
    fn asks_saved_on_another_day_do_not_count() {
        let (config, sky) = (leak(rules_config()), leak(sunny(120.0)));
        let mut memory = running_app();
        dull(&mut memory, at(9, 30));
        let mut input = LoadsInput { no_battery: true, ..day_at(at(9, 30), 55.0, 150.0, 300.0, sky, config) };
        input.geyser_asks = Some(GeyserAsks { day: at(9, 30).date() - Duration::days(1), count: 3, last_at: at(11, 30) - Duration::days(1) });
        assert_eq!(asks_about_geyser(&[step(&mut memory, &input)]), 1);
    }

    #[test]
    fn the_cloudy_question_has_the_agreed_words() {
        let (config, sky) = (leak(rules_config()), leak(sunny(120.0)));
        let mut memory = running_app();
        dull(&mut memory, at(9, 30));
        let steps = cloudy_morning_without_battery(config, sky, &mut memory, (9, 30), (9, 30));
        let ask = steps[0].asks.first().unwrap();
        assert_eq!((ask.title, ask.body.as_str()), (GEYSER_TITLE, "Cloudy today: do you need the geyser?"));
        assert_eq!(ask.about.buttons(), ("On now", "Not today"));
    }

    #[test]
    fn on_now_switches_the_geyser_on_at_800_at_once() {
        let (config, sky) = (leak(rules_config()), leak(sunny(120.0)));
        let mut memory = running_app();
        cloudy_morning(config, sky, &mut memory, (9, 30), (10, 5));
        let mut answered = day_at(at(10, 10), 55.0, 150.0, 300.0, sky, config);
        answered.answer = Some(LoadsAnswer::GeyserOnNow);
        let result = step(&mut memory, &answered);
        assert_eq!(result.geyser_command.map(|c| c.intent), Some(GeyserIntent::On(800.0)), "{:?}", result.status.geyser.row.note);
        assert!(result.asks.is_empty());
        let later = step(&mut memory, &day_at(at(10, 40), 55.0, 150.0, 300.0, sky, config));
        assert!(later.asks.is_empty());
    }

    #[test]
    fn not_today_means_no_geyser_by_day_and_no_night_heating() {
        let (config, sky) = (leak(rules_config()), leak(sunny(120.0)));
        let today = at(12, 0).date();
        let mut memory = running_app();
        let mut ordinary = Vec::new();
        for (hour, minute) in [(9, 30), (11, 30), (12, 0), (12, 5), (13, 0), (15, 0)] {
            let mut input = day_at(at(hour, minute), 55.0, 150.0, 300.0, sky, config);
            input.geyser_skip_on = Some(today);
            ordinary.push(step(&mut memory, &input));
        }
        assert!(ordinary.iter().all(|step| step.geyser_command.is_none() && step.asks.is_empty()));
        assert_eq!(ordinary.last().unwrap().status.geyser.row.phase, LoadPhase::Skipped);
        assert!(ordinary.iter().all(|step| !step.notify.iter().any(|Notice { body, .. }| body.contains("Use gas"))));

        let mut late = Vec::new();
        for (hour, minute) in [(17, 30), (23, 0), (3, 0)] {
            let now = if hour < 12 { at(hour, minute) + Duration::days(1) } else { at(hour, minute) };
            let mut input = night_input(now, 200.0, true, config);
            input.geyser_skip_on = Some(today);
            late.push(step(&mut memory, &input));
        }
        assert!(late.iter().all(|step| step.geyser_command.is_none()));
        assert_eq!(memory.geyser.night_for, None);
        assert!(late.iter().all(|step| step.status.geyser.row.phase != LoadPhase::Ready && step.status.geyser.row.phase != LoadPhase::Running));
    }

    #[test]
    fn on_a_cloudy_day_with_a_battery_nobody_is_asked_and_the_first_burst_starts_at_noon() {
        let (config, sky) = (leak(rules_config()), leak(sunny(120.0)));
        let mut memory = running_app();
        let before = cloudy_morning(config, sky, &mut memory, (9, 0), (11, 55));
        assert!(before.iter().all(|step| step.geyser_command.is_none() && step.asks.is_empty()));
        assert!(before.iter().all(|step| step.notify.iter().all(|notice| notice.importance == Importance::Info)));
        let note = before.last().unwrap().status.geyser.row.note.clone().unwrap();
        assert_eq!(note, "Rainy day: heating on the grid from 12, 3 and 5 PM until the thermostat cuts out. Next: 12:00 PM.");
        assert!(before.last().unwrap().status.geyser.rainy_plan);
        let noon = step(&mut memory, &day_at(at(12, 0), 55.0, 150.0, 300.0, sky, config));
        assert_eq!(noon.geyser_command.map(|c| c.intent), Some(GeyserIntent::On(800.0)), "{:?}", noon.status.geyser.row.note);
        assert!(noon.status.geyser_required.is_none());
    }

    #[test]
    fn when_the_sun_comes_out_on_a_cloudy_morning_the_geyser_goes_on_at_once() {
        let (config, sky) = (leak(rules_config()), leak(sunny(120.0)));
        let mut memory = running_app();
        let cloudy = cloudy_morning(config, sky, &mut memory, (9, 30), (10, 0));
        assert_eq!(asks_about_geyser(&cloudy), 0);
        let mut command = None;
        let mut asks = 0;
        for minute in [5, 10, 15, 20, 25, 30, 35] {
            let result = step(&mut memory, &day_at(at(10, minute), 55.0, 1500.0, 300.0, sky, config));
            asks += result.asks.len();
            command = command.or(result.geyser_command);
        }
        assert_eq!(command.map(|c| c.intent), Some(GeyserIntent::On(800.0)));
        assert_eq!(asks, 0);
    }

    #[test]
    fn a_geyser_that_is_already_hot_is_never_asked_about() {
        let (config, sky) = (leak(rules_config()), leak(sunny(120.0)));
        let mut memory = running_app();
        memory.new_day(at(9, 0).date());
        memory.geyser_heated_at = Some(at(9, 0));
        memory.geyser_delivered_wh = 3000.0;
        let hot = cloudy_morning(config, sky, &mut memory, (9, 30), (12, 30));
        assert_eq!(asks_about_geyser(&hot), 0);
        assert!(hot.iter().all(|step| step.geyser_command.is_none()));
    }

    #[test]
    fn with_the_grid_off_the_geyser_waits_for_sun_that_carries_it() {
        let (config, sky) = (leak(rules_config()), leak(sunny(120.0)));
        let mut memory = running_app();
        let mut last = None;
        for minute in [0, 5, 10] {
            let mut input = day_at(at(12, minute), 55.0, 300.0, 300.0, sky, config);
            input.grid_on = Some(false);
            last = Some(step(&mut memory, &input));
        }
        let last = last.unwrap();
        assert!(last.geyser_command.is_none());
        assert_eq!(last.status.geyser.row.phase, LoadPhase::Waiting);
        assert!(last.status.geyser.row.note.as_deref().unwrap().contains("load-shedding"));
        assert!(last.status.geyser_required.is_none());
    }

    #[test]
    fn by_day_the_battery_only_hints_and_the_house_load_confirms_the_press() {
        let (config, sky) = (leak(rules_config()), leak(sunny(800.0)));
        let mut memory = sunny_app(at(11, 0));
        let command = step(&mut memory, &day_at(at(11, 0), 100.0, 400.0, 300.0, sky, config)).geyser_command.unwrap();
        memory.geyser_sent(&command, at(11, 0), Sent::Pressed);

        memory.geyser_battery_hint(&command, BatteryCheck { before_w: 100.0, after_w: 1134.0 }, config);
        let check = memory.geyser.check.clone().unwrap();
        assert_eq!(check.state, CheckState::Checking);
        assert_eq!(check.note, "Battery draw rose 1034 W; waiting for the house load to confirm.");
        assert!(memory.geyser.pending.is_some());

        memory.geyser_battery_hint(&command, BatteryCheck { before_w: 100.0, after_w: 110.0 }, config);
        assert!(memory.geyser.check.as_ref().unwrap().note.starts_with("Battery draw didn't change"));
        assert!(memory.geyser.pending.is_some());
        assert_eq!(memory.geyser.check.as_ref().unwrap().state, CheckState::Checking);
        let waiting = step(&mut memory, &day_at(at(11, 1), 100.0, 400.0, 300.0, sky, config));
        assert!(waiting.geyser_command.is_none(), "a battery that didn't move presses nothing");

        let settled = step(&mut memory, &day_at(at(11, 3), 100.0, 400.0, 1100.0, sky, config));
        assert!(settled.geyser_command.is_none());
        assert_eq!(settled.status.geyser.check.map(|check| check.state), Some(CheckState::Confirmed));
        assert!(memory.geyser.pending.is_none());
    }

    #[test]
    fn by_day_a_battery_that_fell_never_presses_again() {
        let (config, sky) = (leak(rules_config()), leak(sunny(800.0)));
        let mut memory = sunny_app(at(11, 0));
        let command = step(&mut memory, &day_at(at(11, 0), 100.0, 400.0, 300.0, sky, config)).geyser_command.unwrap();
        memory.geyser_sent(&command, at(11, 0), Sent::Pressed);
        memory.geyser_battery_hint(&command, BatteryCheck { before_w: 900.0, after_w: 100.0 }, config);
        assert_eq!(memory.geyser.check.as_ref().unwrap().note, "Battery draw fell 800 W; waiting for the house load to confirm.");
        assert!(memory.geyser.pending.is_some());
        let quiet = step(&mut memory, &day_at(at(11, 2), 100.0, 400.0, 300.0, sky, config));
        assert!(quiet.geyser_command.is_none());
    }

    #[test]
    fn the_ai_is_told_the_geyser_rules_and_cant_plan_the_geyser() {
        let config = AutomationConfig { ..rules_config() };
        let sky = sunny(120.0);
        let mut memory = running_app();
        let mut noon = day_at(at(12, 0), 100.0, 300.0, 300.0, leak(sky), leak(config));
        noon.ai_available = true;
        let result = step(&mut memory, &noon);
        let (input, checker) = result.ai_request.expect("asked");
        assert!(input.geyser.contains("800 W whatever the source"), "{}", input.geyser);
        assert!(input.geyser.contains("Not today"), "{}", input.geyser);
        assert!(!input.geyser.contains("when the day is sunny"), "{}", input.geyser);
        assert!(checker.check(&decision(&[], &[])).is_ok());
        assert!(checker.check(&decision(&[], &[("geyser", "12:00", "14:00", 1200.0)])).is_ok(), "the geyser run is the app's, not the AI's");
        let claims_on = checker.check(&decision(&[("geyser", 800.0, "12:00")], &[])).unwrap_err();
        assert!(claims_on.iter().any(|problem| problem.contains("geyser")), "{claims_on:?}");
    }

    #[test]
    fn at_night_the_battery_check_still_decides_on_the_battery() {
        let config = rules_config();
        let command = GeyserCommand { intent: GeyserIntent::On(800.0), buttons: vec![Button::W800] };
        let mut memory = running_app();
        memory.geyser_sent(&command, at(23, 0), Sent::Pressed);
        let message = memory.geyser_battery_checked(&command, BatteryCheck { before_w: 100.0, after_w: 900.0 }, at(23, 0), &config);
        assert!(message.unwrap().starts_with("Confirmed on the battery"));
        assert!(memory.geyser.pending.is_none());
        assert_eq!(memory.geyser.check.as_ref().unwrap().state, CheckState::Confirmed);
    }

    #[test]
    fn a_geyser_switched_off_for_a_drain_stays_off_for_a_while() {
        let (config, sky) = (leak(rules_config()), leak(sunny(150.0)));
        let mut memory = running_app();
        step(&mut memory, &day_at(at(11, 50), 100.0, 300.0, 300.0, sky, config));
        memory.geyser.stepped_down_at = Some(at(12, 0));
        memory.geyser.last_sent_at = None;
        sun_up(&mut memory, at(12, 5), 1500.0);
        let charging = step(&mut memory, &day_at(at(12, 5), 100.0, 1400.0, 300.0, sky, config));
        assert!(charging.geyser_command.is_none(), "{:?}", charging.status.geyser.row.note);
        assert!(charging.status.geyser.row.note.as_deref().unwrap().contains("tries again at 12:30 PM"), "{:?}", charging.status.geyser.row.note);
        sun_up(&mut memory, at(12, 31), 1500.0);
        let later = step(&mut memory, &day_at(at(12, 31), 100.0, 1400.0, 300.0, sky, config));
        assert!(later.geyser_command.is_some(), "{:?}", later.status.geyser.row.note);
    }

    #[test]
    fn a_press_that_draws_nothing_early_is_never_taken_as_hot() {
        let config = rules_config();
        let sun = sunny(800.0);
        let mut memory = sunny_app(at(11, 0));
        let command = step(&mut memory, &auto_input(at(11, 0), 300.0, &sun, &config)).geyser_command.unwrap();
        memory.geyser_sent(&command, at(11, 0), Sent::Pressed);
        step(&mut memory, &auto_input(at(11, 4), 300.0, &sun, &config));
        let quiet = step(&mut memory, &auto_input(at(11, 5), 310.0, &sun, &config));
        assert_eq!(memory.geyser_heated_at, None);
        assert!(quiet.notify.iter().any(|Notice { body, .. }| body.contains("can't be hot yet")), "{:?}", quiet.notify);
        assert!(memory.geyser.failed_on.is_none(), "one more try is allowed");
    }

    #[test]
    fn a_hot_mark_without_the_heat_behind_it_is_dropped() {
        let config = rules_config();
        let sun = sunny(800.0);
        let mut memory = running_app();
        step(&mut memory, &auto_input(at(11, 0), 300.0, &sun, &config));
        memory.geyser_delivered_wh = 910.0;
        memory.geyser_heated_at = Some(at(11, 17));
        let result = step(&mut memory, &auto_input(at(11, 40), 300.0, &sun, &config));
        assert_eq!(memory.geyser_heated_at, None);
        assert_ne!(result.status.geyser.row.phase, LoadPhase::Done);
    }

    #[test]
    fn water_not_hot_by_sunset_heats_on_the_grid_before_morning() {
        let config = rules_config();
        let mut memory = running_app();
        let evening = step(&mut memory, &night_input(at(17, 30), 200.0, true, &config));
        assert!(evening.geyser_command.is_none());
        assert_eq!(memory.geyser.night_for, Some(at(0, 0).date() + Duration::days(1)));
        let late = step(&mut memory, &night_input(at(23, 0), 200.0, true, &config));
        assert!(late.geyser_command.is_none());
        assert!(late.status.geyser.row.note.as_deref().unwrap().contains("heats on the grid at 800 W from 2:45 AM"), "{:?}", late.status.geyser.row.note);

        let morning = |hour: u32, minute: u32, load: f64| {
            let mut input = night_input(at(hour, minute) + Duration::days(1), load, true, &config);
            input.solar_mode = true;
            input
        };
        let on = step(&mut memory, &morning(2, 50, 200.0));
        let command = on.geyser_command.expect("it starts at 2:45 AM on the grid");
        assert_eq!(command.intent, GeyserIntent::On(800.0));
        memory.geyser_sent(&command, at(2, 50) + Duration::days(1), Sent::Pressed);
        step(&mut memory, &morning(2, 55, 1000.0));
        let heating = step(&mut memory, &morning(3, 30, 1000.0));
        for minutes in (40..=200).step_by(5) {
            let at = at(2, 50) + Duration::minutes(minutes);
            step(&mut memory, &morning(at.hour(), at.minute(), 1000.0));
        }
        assert_eq!(heating.status.geyser.row.phase, LoadPhase::Running, "{:?}", heating.status.geyser.row.note);

        let cut = step(&mut memory, &morning(6, 25, 200.0));
        assert!(cut.notify.iter().any(|Notice { body, .. }| body.contains("thermostat cut the geyser out")), "{:?}", cut.notify);
        assert_eq!(memory.geyser.night_done, Some(at(0, 0).date() + Duration::days(1)));
        assert!(cut.geyser_command.is_none(), "no tidy-up press right after the thermostat");
        let later = step(&mut memory, &morning(6, 56, 210.0));
        assert_eq!(later.geyser_command.map(|c| c.intent), Some(GeyserIntent::Off), "its element is switched off so it doesn't heat again");
    }

    #[test]
    fn the_night_heat_never_uses_the_battery() {
        let config = rules_config();
        let mut memory = running_app();
        step(&mut memory, &night_input(at(17, 30), 200.0, true, &config));
        let mut shedding = night_input(at(3, 0) + Duration::days(1), 200.0, true, &config);
        shedding.solar_mode = true;
        shedding.grid_on = Some(false);
        let result = step(&mut memory, &shedding);
        assert!(result.geyser_command.is_none());
        assert!(result.status.geyser.row.note.as_deref().unwrap().contains("load-shedding"));

        let on_battery = night_input(at(3, 5) + Duration::days(1), 200.0, true, &config);
        let result = step(&mut memory, &on_battery);
        assert!(result.geyser_command.is_none());
        assert!(result.status.geyser.row.note.as_deref().unwrap().contains("Solar mode"));
    }

    #[test]
    fn hot_water_by_sunset_means_no_night_heat() {
        let config = rules_config();
        let sun = sunny(800.0);
        let mut memory = running_app();
        step(&mut memory, &auto_input(at(16, 0), 300.0, &sun, &config));
        memory.geyser_heated_at = Some(at(15, 30));
        memory.last_hot_at = Some(at(15, 30));
        step(&mut memory, &night_input(at(17, 30), 200.0, true, &config));
        assert_eq!(memory.geyser.night_for, None);
        let mut early = night_input(at(3, 0) + Duration::days(1), 200.0, true, &config);
        early.solar_mode = true;
        assert!(step(&mut memory, &early).geyser_command.is_none());
    }

    #[test]
    fn an_on_press_is_checked_on_the_battery() {
        let config = config();
        let on = GeyserCommand { intent: GeyserIntent::On(800.0), buttons: vec![Button::W800] };
        let mut memory = LoadsMemory::default();
        let message = memory.geyser_battery_checked(&on, BatteryCheck { before_w: -900.0, after_w: -110.0 }, at(10, 0), &config);
        assert!(message.unwrap().contains("rose by 790 W"));
        assert_eq!(memory.elements.selected, Some((true, false)));

        let mut memory = LoadsMemory::default();
        memory.detector.running.insert(LoadKind::Geyser, Running { watts: 800.0, since: at(9, 0) });
        let message = memory.geyser_battery_checked(&on, BatteryCheck { before_w: 200.0, after_w: -600.0 }, at(10, 0), &config);
        assert!(message.unwrap().contains("hasn't pressed again"), "the press switched it off: nothing is pressed a second time");
        assert!(memory.detector.running(LoadKind::Geyser).is_none());

        let mut memory = LoadsMemory::default();
        let message = memory.geyser_battery_checked(&on, BatteryCheck { before_w: 100.0, after_w: 120.0 }, at(10, 0), &config);
        assert!(message.unwrap().contains("line of sight"), "no heat has gone in, so the water can't be hot: the press missed");
        assert!(memory.elements.unsure);
        assert_eq!(memory.geyser_heated_at, None, "never taken as hot without the heat");

        let mut memory = LoadsMemory::default();
        memory.geyser_delivered_wh = 2900.0;
        let message = memory.geyser_battery_checked(&on, BatteryCheck { before_w: 100.0, after_w: 120.0 }, at(14, 0), &config);
        assert!(message.unwrap().contains("the water is hot"));
        assert_eq!(memory.geyser_heated_at, Some(at(14, 0)));
    }

    #[test]
    fn hot_water_leaves_the_geyser_alone_for_the_rest_of_the_day() {
        let (config, mut memory) = hot_by_afternoon();
        let sun = sunny(800.0);
        step(&mut memory, &auto_input(at(14, 58), 310.0, &sun, &config));
        memory.geyser_heated_at = Some(at(12, 25));
        memory.last_hot_at = Some(at(12, 25));
        memory.geyser.reheated_at = Some(at(13, 30));
        for minutes in [0, 15, 30, 59] {
            let later = step(&mut memory, &auto_input(at(15, minutes), 300.0 + f64::from(minutes), &sun, &config));
            assert!(later.geyser_command.is_none(), "{:?}", later.status.geyser.row.note);
            assert_eq!(later.status.geyser.row.phase, LoadPhase::Done);
        }
    }

    #[test]
    fn at_night_a_manual_on_is_accepted_and_the_deadline_is_15_minutes_from_the_press() {
        let (config, mut memory) = left_on_tonight();
        memory.elements.set((false, false), at(18, 0), "you said it's off".into());
        let mut click = night_input(at(19, 0), 200.0, true, &config);
        click.geyser_request = Some(GeyserRequest::Toggle(Button::W800));
        let result = step(&mut memory, &click);
        assert_eq!(result.geyser_command, Some(GeyserCommand { intent: GeyserIntent::On(800.0), buttons: vec![Button::W800] }));
        assert!(result.notify.iter().all(|Notice { body, .. }| !body.contains("doesn't run at night")));
        assert!(result.notify.iter().any(|Notice { body, .. }| body.contains("switches itself off at 7:15 PM")), "{:?}", result.notify);
        assert_eq!(memory.geyser.run_end, Some(at(19, 15)));
        memory.geyser_sent(result.geyser_command.as_ref().unwrap(), at(19, 0), Sent::Pressed);

        let mut ask = night_input(at(19, 10), 1010.0, true, &config);
        ask.geyser_request = Some(GeyserRequest::Switch(GeyserIntent::On(2000.0)));
        let more = step(&mut memory, &ask);
        assert_eq!(more.geyser_command.map(|command| command.buttons), Some(vec![Button::W1200]));
        assert_eq!(memory.geyser.run_end, Some(at(19, 15)), "a second element doesn't extend the run");
    }

    fn off_1200() -> GeyserCommand {
        GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W1200] }
    }

    #[test]
    fn a_fall_on_the_battery_confirms_off_and_ends_geyser_guesses_for_the_night() {
        let (config, mut memory) = left_on_tonight();
        memory.detector.running.insert(LoadKind::Geyser, Running { watts: 1200.0, since: at(19, 0) });
        memory.geyser_sent(&off_1200(), at(19, 2), Sent::Pressed);
        let message = memory.geyser_battery_checked(&off_1200(), BatteryCheck { before_w: 1450.0, after_w: 260.0 }, at(19, 2), &config);
        assert!(message.unwrap().contains("fell by 1190 W"));
        assert!(memory.detector.running(LoadKind::Geyser).is_none());
        assert_eq!(memory.elements.selected, Some((false, false)));

        step(&mut memory, &night_input(at(19, 10), 250.0, true, &config));
        let iron = step(&mut memory, &night_input(at(19, 14), 1460.0, true, &config));
        assert!(iron.geyser_command.is_none());
        assert!(memory.detector.running(LoadKind::Geyser).is_none(), "a 1200 W step tonight is something else");
    }

    #[test]
    fn an_off_press_the_battery_shows_switching_on_gets_one_more_off() {
        let (config, mut memory) = left_on_tonight();
        memory.elements.set((false, false), at(18, 0), "taken as off".into());
        memory.geyser_sent(&off_1200(), at(19, 2), Sent::Pressed);
        let message = memory.geyser_battery_checked(&off_1200(), BatteryCheck { before_w: 1450.0, after_w: 2640.0 }, at(19, 2), &config);
        assert!(message.unwrap().contains("presses off once more"));
        assert_eq!(memory.geyser.redo_off, Some((false, true)));
        assert_eq!(memory.elements.selected, Some((false, true)));
        assert_eq!(memory.detector.running(LoadKind::Geyser).map(|r| r.watts), Some(1200.0));
        assert!(memory.geyser.pending.is_none() && !memory.elements.unsure);
    }

    #[test]
    fn no_change_on_the_battery_tells_the_family_instead_of_pressing_again() {
        let (config, mut memory) = left_on_tonight();
        memory.detector.running.insert(LoadKind::Geyser, Running { watts: 1200.0, since: at(19, 0) });
        memory.geyser_sent(&off_1200(), at(19, 2), Sent::Pressed);
        let message = memory.geyser_battery_checked(&off_1200(), BatteryCheck { before_w: 1450.0, after_w: 1420.0 }, at(19, 2), &config);
        assert!(message.unwrap().contains("Check the panel"));
        assert!(memory.geyser.off_known_at.is_none());

        let (config, mut memory) = left_on_tonight();
        memory.geyser_sent(&off_1200(), at(19, 2), Sent::Pressed);
        let message = memory.geyser_battery_checked(&off_1200(), BatteryCheck { before_w: 250.0, after_w: 262.0 }, at(19, 2), &config);
        assert!(message.unwrap().contains("can't show"), "an idle element shows nothing on the battery, so the press is unproven");
        assert!(memory.elements.unsure);
        assert!(memory.geyser.off_known_at.is_none());
    }

    #[test]
    fn a_load_the_family_names_is_learned_by_its_size() {
        let config = AutomationConfig { hotplate_enabled: true, ..config() };
        let mut memory = running_app();
        step(&mut memory, &input(at(10, 10), 100.0, 2000.0, 300.0, None, &config));
        step(&mut memory, &input(at(10, 14), 100.0, 2000.0, 1830.0, None, &config));
        let names = vec!["Kettle".to_string()];
        let mut named = input(at(10, 15), 100.0, 2000.0, 1830.0, None, &config);
        named.namings = &names;
        let result = step(&mut memory, &named);
        let kettle = result.learned.first().expect("the named load is learned");
        assert_eq!(kettle.name, "Kettle");
        assert!((kettle.watts - 1530.0).abs() < 1.0, "{kettle:?}");
        assert!(result.status.others.iter().any(|other| other.name == "Kettle"));
        assert!(memory.hotplate.running.is_none() && memory.hotplate.asking.is_none());
        assert!(result.notify.iter().any(|Notice { body, .. }| body.contains("knows it by its size")));

        let off = step(&mut memory, &input(at(10, 20), 100.0, 2000.0, 300.0, None, &config));
        assert!(off.status.others.is_empty());
    }

    #[test]
    fn a_jump_the_size_of_a_named_appliance_is_that_appliance_not_the_hotplate() {
        let config = AutomationConfig { hotplate_enabled: true, ..config() };
        let known = vec![Appliance { name: "Kettle".into(), watts: 1530.0, minutes: Some(6.0) }];
        let mut memory = running_app();
        let reading = |minute: u32, load: f64| {
            let mut reading = input(at(11, minute), 100.0, 2000.0, load, None, &config);
            reading.appliances = &known;
            reading
        };
        step(&mut memory, &reading(0, 300.0));
        let on = step(&mut memory, &reading(3, 1820.0));
        assert!(on.status.others.iter().any(|other| other.name == "Kettle"), "{:?}", on.status.others);
        assert!(memory.hotplate.running.is_none() && memory.hotplate.asking.is_none(), "no hotplate question for the kettle");
        assert!(on.asks.is_empty());

        let off = step(&mut memory, &reading(9, 310.0));
        assert!(off.status.others.is_empty());
        let learned = off.learned.iter().find(|appliance| appliance.name == "Kettle").expect("its run time is learned");
        assert!(learned.minutes.is_some_and(|minutes| (minutes - 6.0).abs() < 0.5), "{learned:?}");
    }

    #[test]
    fn the_ai_may_list_an_appliance_that_isnt_one_of_the_loads() {
        let (config, sun) = (config(), sunny(800.0));
        let known = vec![Appliance { name: "Kettle".into(), watts: 1530.0, minutes: None }];
        let mut memory = running_app();
        let mut now = ai_step(at(11, 0), 1830.0, &sun, &config);
        now.appliances = &known;
        let (_, checker) = step(&mut memory, &now).ai_request.expect("the AI is asked");
        let mut answer = decision(&[], &[]);
        assert!(checker.check(&answer).is_err(), "1.5 kW nobody explains");
        answer.others = vec![crate::automation::agent::LoadsOther { name: "kettle".into(), watts: 1500.0 }];
        let verified = checker.check(&answer).map_err(|problems| problems.join(" | "));
        assert!(verified.as_ref().is_ok_and(|verified| verified.others.len() == 1), "{verified:?}");
        answer.others = vec![crate::automation::agent::LoadsOther { name: "hotplate".into(), watts: 1500.0 }];
        assert!(checker.check(&answer).is_err_and(|problems| problems.iter().any(|problem| problem.contains("one of the loads"))));
    }

    #[test]
    fn a_load_hours_after_an_unproven_night_press_does_not_settle_it() {
        let (config, mut memory) = left_on_tonight();
        memory.elements.set((true, true), at(13, 37), "the load shows it drawing about 2000 W".into());
        let both = GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800, Button::W1200] };
        memory.geyser_sent(&both, at(17, 6), Sent::Pressed);
        memory.geyser_battery_checked(&both, BatteryCheck { before_w: 305.0, after_w: 305.0 }, at(17, 6), &config);
        assert!(memory.elements.unsure);

        for minute in [30, 33, 35] {
            step(&mut memory, &night_input(at(21, minute), 160.0, true, &config));
        }
        for minute in [37, 38, 43, 49] {
            let heating = step(&mut memory, &night_input(at(21, minute), 990.0 + f64::from(minute % 3), true, &config));
            assert!(heating.geyser_command.is_none(), "{:?}", heating.log);
        }
        assert!(memory.elements.unsure);
        assert_eq!(memory.elements.selected, Some((false, false)));
    }

    #[test]
    fn a_press_the_esp32_never_answered_is_checked_on_the_load() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let mut memory = sunny_app(at(11, 0));
        let command = step(&mut memory, &auto_input(at(11, 0), 300.0, &sun, &config)).geyser_command.unwrap();
        let GeyserIntent::On(target) = command.intent else { panic!("expected an On command") };
        memory.geyser_sent(&command, at(11, 0), Sent::Unsure);
        assert!(memory.geyser.failed_on.is_none());
        assert!(memory.geyser.pending.is_some());
        assert!(memory.elements.unsure);
        let settled = step(&mut memory, &auto_input(at(11, 2), 300.0 + target, &sun, &config));
        assert!(settled.notify.iter().any(|Notice { body, .. }| body.starts_with("Confirmed: the geyser is on")));
        assert!(!memory.elements.unsure);
    }

    #[test]
    fn scooter_charge_is_estimated_while_the_charger_runs() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let mut first = input(at(11, 0), 100.0, 400.0, 300.0, Some(&sun), &config);
        first.ev_reading = Some(EvReading { soc: 50.0, at: at(10, 55), live: false });
        step(&mut memory, &first);
        step(&mut memory, &input(at(11, 2), 100.0, 900.0, 900.0, Some(&sun), &config));
        let later = step(&mut memory, &input(at(12, 2), 100.0, 900.0, 900.0, Some(&sun), &config));
        let soc = later.status.ev.soc.unwrap();
        assert!((soc - 75.0).abs() < 1.0, "600 W × 0.9 on 2.16 kWh is 25%/h, got {soc}");
        assert_eq!(later.status.ev.soc_basis, Some(SocBasis::Estimated));
    }

    #[test]
    fn a_repeated_frozen_scooter_reading_is_not_news() {
        let config = config();
        let mut memory = LoadsMemory::default();
        memory.update_ev_soc(Some(&EvReading { soc: 50.0, at: at(9, 0), live: false }), false, at(9, 0), &config);
        memory.ev.soc.as_mut().unwrap().soc = 90.0;
        memory.update_ev_soc(Some(&EvReading { soc: 50.0, at: at(13, 0), live: false }), false, at(13, 0), &config);
        assert_eq!(memory.ev.soc.as_ref().unwrap().soc, 90.0, "the scooter wasn't switched on since, so 50% is stale");
        memory.update_ev_soc(Some(&EvReading { soc: 70.0, at: at(18, 0), live: false }), false, at(18, 0), &config);
        assert_eq!(memory.ev.soc.as_ref().unwrap().soc, 70.0);
    }

    #[test]
    fn pv_ratio_learns_from_charging_samples() {
        let sun = sunny(800.0);
        let sample = |i: u32, amps: f64| Sample {
            at: at(12, i * 2),
            soc: Some(70.0),
            load_w: Some(300.0),
            pv_w: Some(800.0 * 4.0 * 0.62),
            battery_a: Some(amps),
            battery_v: Some(26.0),
            grid_on: Some(true),
            grid_basis: String::new(),
            mode: Some("SBG".into()),
            source: String::new(),
        };
        let mut samples: Vec<Sample> = (0..20).map(|i| sample(i, if i % 2 == 0 { 20.0 } else { 47.0 })).collect();
        let ratio = pv_ratio(&samples, &sun, 4000.0, at(0, 0)).unwrap();
        let radiation = sun.radiation_during(at(12, 0)).unwrap();
        assert!((ratio - 800.0 * 4.0 * 0.62 / (radiation * 4.0)).abs() < 0.01);
        let undersized = pv_ratio(&samples, &sun, 2000.0, at(0, 0)).unwrap();
        assert!(undersized > 1.0, "a panel size set too low is learned past 1: {undersized}");
        assert_eq!(pv_ratio(&samples[..5], &sun, 4000.0, at(0, 0)), None);
        samples.iter_mut().for_each(|s| s.battery_a = Some(0.2));
        assert_eq!(pv_ratio(&samples, &sun, 4000.0, at(0, 0)), None);
    }

    #[test]
    fn cloud_readings_level_with_the_house_never_move_a_learned_ratio() {
        let sun = sunny(800.0);
        let radiation = sun.radiation_during(at(12, 0)).unwrap();
        let local = |i: u32| Sample {
            at: at(12, i),
            soc: Some(70.0),
            load_w: Some(300.0),
            pv_w: Some(radiation * 4.0 * 0.6),
            battery_a: Some(20.0),
            battery_v: Some(26.5),
            grid_on: Some(false),
            grid_basis: String::new(),
            mode: Some("SBG".into()),
            source: "inverter+bms".into(),
        };
        let held = |i: u32| Sample {
            at: at(13, i),
            soc: None,
            load_w: Some(radiation * 4.0 * 0.3),
            pv_w: Some(radiation * 4.0 * 0.3),
            battery_a: None,
            battery_v: Some(27.0),
            grid_on: Some(true),
            grid_basis: String::new(),
            mode: None,
            source: CLOUD_SOURCE.into(),
        };
        let mut samples: Vec<Sample> = (0..14).map(local).collect();
        let before = pv_ratio(&crate::automation::history::panel_samples(&samples, at(0, 0)), &sun, 4000.0, at(0, 0)).unwrap();
        samples.extend((0..30).map(held));
        let after = pv_ratio(&crate::automation::history::panel_samples(&samples, at(0, 0)), &sun, 4000.0, at(0, 0)).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn cloud_readings_under_the_house_load_count_as_free_panel_output() {
        let sun = sunny(800.0);
        let radiation = sun.radiation_during(at(12, 0)).unwrap();
        let draw = |i: u32| Sample {
            at: at(12, i),
            soc: None,
            load_w: Some(radiation * 4.0 * 0.9),
            pv_w: Some(radiation * 4.0 * 0.55),
            battery_a: None,
            battery_v: Some(27.0),
            grid_on: Some(true),
            grid_basis: String::new(),
            mode: None,
            source: CLOUD_SOURCE.into(),
        };
        let samples: Vec<Sample> = (0..14).map(draw).collect();
        assert_eq!(pv_ratio(&samples, &sun, 4000.0, at(0, 0)), None);
        let ratio = pv_ratio(&crate::automation::history::panel_samples(&samples, at(0, 0)), &sun, 4000.0, at(0, 0)).unwrap();
        assert!((ratio - 0.55).abs() < 0.01, "{ratio}");
    }

    #[test]
    fn readings_at_the_charge_limit_or_full_only_set_a_floor() {
        let sun = sunny(800.0);
        let radiation = sun.radiation_during(at(12, 0)).unwrap();
        let sample = |i: u32, pv: f64, amps: f64, soc: f64| Sample {
            at: at(12, i),
            soc: Some(soc),
            load_w: Some(300.0),
            pv_w: Some(pv),
            battery_a: Some(amps),
            battery_v: Some(27.0),
            grid_on: Some(false),
            grid_basis: String::new(),
            mode: Some("SBG".into()),
            source: String::new(),
        };
        let capped: Vec<Sample> = (0..14).map(|i| sample(i, radiation * 4.0 * 0.4, 46.6, 70.0)).collect();
        let free: Vec<Sample> = (20..34).map(|i| sample(i, radiation * 4.0 * 0.5, 20.0, 70.0)).collect();
        let full: Vec<Sample> = (40..54).map(|i| sample(i, radiation * 4.0 * 0.7, 0.0, 100.0)).collect();
        let mixed: Vec<Sample> = capped.iter().chain(&free).cloned().collect();
        let ratio = pv_ratio(&mixed, &sun, 4000.0, at(0, 0)).unwrap();
        assert!((ratio - 0.5).abs() < 0.01, "capped readings don't pull it down: {ratio}");
        let with_full: Vec<Sample> = mixed.iter().chain(&full).cloned().collect();
        let ratio = pv_ratio(&with_full, &sun, 4000.0, at(0, 0)).unwrap();
        assert!((ratio - 0.7).abs() < 0.01, "a full battery's readings set a floor above it: {ratio}");
    }

    #[test]
    fn geyser_readings_map_to_its_elements() {
        let config = config();
        assert_eq!(geyser_elements(800.0, &config), Some((true, false)));
        assert_eq!(geyser_elements(1150.0, &config), Some((false, true)));
        assert_eq!(geyser_elements(2000.0, &config), Some((true, true)));
        assert_eq!(geyser_elements(400.0, &config), None);
    }

    #[test]
    fn element_toggles_add_before_they_remove() {
        let config = config();
        assert_eq!(geyser_toggles((true, false), 1200.0, &config), Some(vec![Button::W1200, Button::W800]));
        assert_eq!(geyser_toggles((false, true), 800.0, &config), Some(vec![Button::W800, Button::W1200]));
        assert_eq!(geyser_toggles((true, true), 1200.0, &config), Some(vec![Button::W800]));
        assert_eq!(geyser_toggles((true, true), 800.0, &config), Some(vec![Button::W1200]));
        assert_eq!(geyser_toggles((false, true), 2000.0, &config), Some(vec![Button::W800]));
        assert_eq!(geyser_toggles((true, false), 800.0, &config), None);
    }

    fn running_app() -> LoadsMemory {
        let mut memory = LoadsMemory::default();
        memory.geyser.readings_seen = READINGS_BEFORE_STEP_UP;
        memory
    }

    fn sunny_app(now: NaiveDateTime) -> LoadsMemory {
        let mut memory = running_app();
        sun_up(&mut memory, now, 1500.0);
        memory
    }

    #[test]
    fn after_a_start_nothing_is_pressed_until_a_fresh_reading_and_beliefs_come_back() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let mut started = LoadsMemory::default();
        assert!(step(&mut started, &auto_input(at(11, 0), 300.0, &sun, &config)).geyser_command.is_none(), "the first reading may be old");
        assert!(step(&mut started, &auto_input(at(11, 1), 300.0, &sun, &config)).geyser_command.is_none(), "the same reading again");
        assert!(step(&mut started, &auto_input(at(11, 2), 310.0, &sun, &config)).geyser_command.is_some());

        let by_hand = AutomationConfig { geyser_auto_control: false, ..config.clone() };
        let mut before = running_app();
        step(&mut before, &input(at(11, 0), 100.0, 400.0, 300.0, Some(&sun), &by_hand));
        step(&mut before, &input(at(11, 2), 100.0, 1600.0, 1500.0, Some(&sun), &by_hand));
        let saved = before.saved(at(11, 3));
        let mut after = LoadsMemory::default();
        assert!(after.restore(saved.clone(), at(11, 10)));
        assert_eq!(after.detector.running(LoadKind::Geyser).map(|r| r.watts), Some(1200.0));
        assert!(!LoadsMemory::default().restore(saved, at(11, 40)), "too old to trust");
    }

    fn auto_input<'a>(now: NaiveDateTime, load: f64, sun: &'a Forecast, config: &'a AutomationConfig) -> LoadsInput<'a> {
        let mut input = input(now, 100.0, 400.0, load, Some(sun), config);
        input.remote_ready = true;
        input
    }

    #[test]
    fn a_manual_switch_on_is_checked_and_then_held_until_the_water_is_hot() {
        let config = AutomationConfig { geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let mut memory = running_app();
        let mut ask = input(at(11, 0), 100.0, 400.0, 300.0, Some(&sun), &config);
        ask.geyser_request = Some(GeyserRequest::Switch(GeyserIntent::On(1200.0)));
        let first = step(&mut memory, &ask);
        let command = first.geyser_command.unwrap();
        assert_eq!(command, GeyserCommand { intent: GeyserIntent::On(1200.0), buttons: vec![Button::W1200] });
        assert!(first.notify.iter().any(|Notice { body, .. }| body.starts_with("You asked for the geyser on at 1200 W")));
        memory.geyser_sent(&command, at(11, 0), Sent::Pressed);

        let on = step(&mut memory, &input(at(11, 2), 100.0, 400.0, 1500.0, Some(&sun), &config));
        assert!(on.geyser_command.is_none());
        assert_eq!(on.status.geyser.check.as_ref().map(|check| check.state), Some(CheckState::Confirmed));
        assert_eq!(on.status.geyser.watch_until, None, "a switch-on by hand isn't second-guessed");
        let note = on.status.geyser.row.note.as_deref().unwrap();
        assert_eq!(note, "On by hand until the water is hot.");
        let later = step(&mut memory, &input(at(11, 20), 100.0, 400.0, 1500.0, Some(&sun), &config));
        assert!(!later.notify.iter().any(|Notice { body, .. }| body.starts_with("Watched")));
    }

    fn importance_of(notify: &[Notice], text: &str) -> Importance {
        notify.iter().find(|notice| notice.body.contains(text)).unwrap_or_else(|| panic!("no notice with {text:?}: {notify:?}")).importance
    }

    #[test]
    fn automatic_switching_and_confirmations_stay_in_the_app() {
        let (config, sky) = (leak(rules_config()), leak(sunny(800.0)));
        let mut memory = sunny_app(at(11, 0));
        let first = step(&mut memory, &day_at(at(11, 0), 100.0, 400.0, 300.0, sky, config));
        assert_eq!(importance_of(&first.notify, "Switching the geyser on at 800 W"), Importance::Info);
        memory.geyser_sent(&first.geyser_command.unwrap(), at(11, 0), Sent::Pressed);
        let settled = step(&mut memory, &day_at(at(11, 3), 100.0, 400.0, 1100.0, sky, config));
        assert_eq!(importance_of(&settled.notify, "Confirmed: the geyser is on at 800 W"), Importance::Info);
        assert!(settled.notify.iter().all(|notice| notice.importance == Importance::Info));
    }

    #[test]
    fn a_reminder_to_switch_something_by_hand_notifies() {
        let config = config();
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let reminder = step(&mut memory, &scooter_at(at(11, 0), 72.0, &sun, &config));
        assert_eq!(importance_of(&reminder.notify, "Plug in"), Importance::Action);
    }

    #[test]
    fn a_geyser_that_cant_be_switched_off_is_an_alert() {
        let (config, mut memory) = left_on_tonight();
        let first = step(&mut memory, &night_input(at(19, 0), 200.0, false, &config));
        assert_eq!(importance_of(&first.notify, "1200 W element is still switched on"), Importance::Alert);
    }

    #[test]
    fn the_family_answering_a_cloudy_morning_question_is_a_question_not_a_notice() {
        let (config, sky) = (leak(rules_config()), leak(sunny(120.0)));
        let mut memory = running_app();
        dull(&mut memory, at(9, 30));
        let steps = cloudy_morning_without_battery(config, sky, &mut memory, (9, 30), (9, 30));
        assert_eq!(steps[0].asks.len(), 1);
        assert!(steps[0].notify.iter().all(|notice| notice.importance == Importance::Info));
    }

    #[test]
    fn the_watch_readings_say_whether_the_battery_drains() {
        let sample = |minute: u32, battery_a: f64| Sample {
            at: at(12, minute),
            soc: Some(99.0 - f64::from(minute) / 10.0),
            load_w: Some(1700.0),
            pv_w: Some(1400.0),
            battery_a: Some(battery_a),
            battery_v: Some(52.0),
            grid_on: Some(true),
            grid_basis: String::new(),
            mode: Some("SBG".into()),
            source: String::new(),
        };
        let samples: Vec<Sample> = (0..10).map(|minute| sample(minute, -6.0)).collect();
        let summary = watch_summary(&samples, at(12, 0)).unwrap();
        assert_eq!(summary, "sun 1.4 kW, house 1.7 kW with the geyser, battery draining 312 W, 99% → 98%");
        assert!(watch_summary(&samples, at(13, 0)).is_none());
    }

    #[test]
    fn auto_control_presses_only_the_elements_and_checks_the_load() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let mut memory = sunny_app(at(11, 0));
        let first = step(&mut memory, &auto_input(at(11, 0), 300.0, &sun, &config));
        let command = first.geyser_command.unwrap();
        let GeyserIntent::On(target) = command.intent else { panic!("expected an On command") };
        assert_eq!(Some(command.buttons.clone()), geyser_toggles((false, false), target, &config));
        assert!(!command.buttons.contains(&Button::Power), "On/Off is never pressed");
        memory.geyser_sent(&command, at(11, 0), Sent::Pressed);
        assert_eq!(memory.geyser.check.as_ref().map(|check| check.state), Some(CheckState::Checking));

        let settled = step(&mut memory, &auto_input(at(11, 2), 300.0 + target, &sun, &config));
        assert!(settled.geyser_command.is_none());
        assert!(settled.notify.iter().any(|Notice { body, .. }| body.starts_with("Confirmed: the geyser is on")));
        assert_eq!(settled.status.geyser.check.map(|check| check.state), Some(CheckState::Confirmed));
    }

    #[test]
    fn a_level_that_comes_out_wrong_is_fixed_from_what_the_load_shows() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let mut memory = sunny_app(at(11, 0));
        let command = step(&mut memory, &auto_input(at(11, 0), 300.0, &sun, &config)).geyser_command.unwrap();
        let GeyserIntent::On(target) = command.intent else { panic!("expected an On command") };
        memory.geyser_sent(&command, at(11, 0), Sent::Pressed);
        let other = if (target - config.geyser_low_watts).abs() > 1.0 { config.geyser_low_watts } else { config.geyser_high_watts };
        let other_elements = geyser_elements(other, &config).unwrap();
        assert!(step(&mut memory, &auto_input(at(11, 2), 300.0 + other, &sun, &config)).geyser_command.is_none(), "waits a few minutes");
        let seen = step(&mut memory, &auto_input(at(11, 4), 310.0 + other, &sun, &config));
        assert!(seen.geyser_command.is_none(), "no repeat press on the spot: {:?}", seen.geyser_command);
        assert_eq!(memory.elements.selected, Some(other_elements));
        assert!(!memory.elements.unsure && memory.geyser.pending.is_none());
    }

    #[test]
    fn a_switch_on_that_draws_nothing_after_enough_heat_is_taken_as_hot() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), geyser_daily_kwh: 0.5, ..config() };
        let sun = sunny(800.0);
        let mut memory = sunny_app(at(11, 0));
        let command = step(&mut memory, &auto_input(at(11, 0), 300.0, &sun, &config)).geyser_command.unwrap();
        memory.geyser_delivered_wh = 450.0;
        memory.geyser_sent(&command, at(11, 0), Sent::Pressed);
        let stale = step(&mut memory, &auto_input(at(11, 4), 300.0, &sun, &config));
        assert!(stale.geyser_command.is_none() && memory.geyser.pending.is_some(), "no reading since the press yet");
        let quiet = step(&mut memory, &auto_input(at(11, 5), 310.0, &sun, &config));
        assert!(quiet.geyser_command.is_none());
        assert!(quiet.notify.iter().any(|Notice { body, .. }| body.contains("isn't drawing power")));
        assert!(memory.geyser.failed_on.is_none(), "the app keeps control: the day and night rules still work");
        assert_eq!(memory.geyser_heated_at, Some(at(11, 5)), "taken as hot");
        assert_eq!(quiet.status.geyser.check.map(|check| check.state), Some(CheckState::NotConfirmed));
        for minutes in [10, 30, 60] {
            let later = auto_input(at(11, 5) + Duration::minutes(minutes), 300.0, &sun, &config);
            assert!(step(&mut memory, &later).geyser_command.is_none(), "nothing is pressed again the same day");
        }
    }

    fn drawing(watts: f64) -> Running {
        Running { watts, since: at(11, 0) }
    }

    fn manual(memory: &mut LoadsMemory, intent: GeyserIntent, running: Option<&Running>) -> (Option<GeyserCommand>, Vec<Notice>) {
        memory.geyser.room_w = 5000.0;
        let mut notify = Vec::new();
        let command = manual_geyser(memory, intent, running, true, at(11, 0), &config(), &mut notify);
        (command, notify)
    }

    #[test]
    fn off_presses_only_the_elements_that_draw() {
        for (watts, buttons) in [(800.0, vec![Button::W800]), (1200.0, vec![Button::W1200]), (2000.0, vec![Button::W800, Button::W1200])] {
            let mut memory = LoadsMemory::default();
            let running = drawing(watts);
            memory.detector.running.insert(LoadKind::Geyser, running.clone());
            let (command, _) = manual(&mut memory, GeyserIntent::Off, Some(&running));
            assert_eq!(command, Some(GeyserCommand { intent: GeyserIntent::Off, buttons }), "{watts} W");
            assert!(memory.geyser.quick);
        }
    }

    #[test]
    fn off_when_nothing_draws_says_already_off_and_presses_nothing() {
        let mut memory = LoadsMemory::default();
        let (command, notify) = manual(&mut memory, GeyserIntent::Off, None);
        assert!(command.is_none());
        assert!(notify.iter().any(|Notice { body, .. }| body.contains("already off")), "{notify:?}");
    }

    #[test]
    fn off_where_the_press_does_not_land_is_not_pressed_again_on_the_spot() {
        let config = config();
        let off = Verdict { phase: LoadPhase::Stop, note: String::new(), watts: None, slot: None };
        let mut memory = LoadsMemory::default();
        let running = drawing(1200.0);
        memory.detector.running.insert(LoadKind::Geyser, running.clone());
        let (command, _) = manual(&mut memory, GeyserIntent::Off, Some(&running));
        let command = command.unwrap();
        memory.geyser_sent(&command, at(11, 0), Sent::Pressed);
        let mut notify = Vec::new();

        memory.geyser.reading_at = Some(at(11, 1));
        assert!(geyser_command(&mut memory, &off, Some(&running), Control::VerifyOnly, at(11, 1), &config, &mut notify).is_none(), "the load hasn't had its say yet");
        memory.geyser.reading_at = Some(at(11, 2));
        assert!(geyser_command(&mut memory, &off, Some(&running), Control::VerifyOnly, at(11, 2), &config, &mut notify).is_none(), "no repeat press");
        assert_eq!(memory.geyser.check.as_ref().map(|check| check.state), Some(CheckState::NotConfirmed));
        assert_eq!(memory.elements.selected, Some((false, true)), "the load shows it still on");
    }

    #[test]
    fn a_press_that_stays_unconfirmed_ends_as_not_confirmed_with_no_retry() {
        let config = config();
        let off = Verdict { phase: LoadPhase::Stop, note: String::new(), watts: None, slot: None };
        let mut memory = LoadsMemory::default();
        let running = drawing(800.0);
        memory.detector.running.insert(LoadKind::Geyser, running.clone());
        let (command, _) = manual(&mut memory, GeyserIntent::Off, Some(&running));
        memory.geyser_sent(&command.unwrap(), at(11, 0), Sent::Pressed);
        let mut notify = Vec::new();
        memory.geyser.reading_at = Some(at(11, 2));
        assert!(geyser_command(&mut memory, &off, Some(&running), Control::VerifyOnly, at(11, 2), &config, &mut notify).is_none());
        assert!(memory.geyser_check_failed());
        assert!(memory.geyser.pending.is_none());
    }

    #[test]
    fn on_from_nothing_presses_800_and_holds_it_for_one_burst() {
        let mut memory = LoadsMemory::default();
        let (command, _) = manual(&mut memory, GeyserIntent::On(800.0), None);
        let command = command.unwrap();
        assert_eq!(command, GeyserCommand { intent: GeyserIntent::On(800.0), buttons: vec![Button::W800] });
        memory.geyser_sent(&command, at(11, 0), Sent::Pressed);
        assert!(memory.holds.iter().any(|hold| hold.button == Button::W800));
    }

    #[test]
    fn an_unanswered_press_is_remembered_and_never_repeated_before_the_load_is_read() {
        let config = config();
        let on = Verdict { phase: LoadPhase::Ready, note: String::new(), watts: Some(800.0), slot: None };
        let mut memory = LoadsMemory::default();
        let (command, _) = manual(&mut memory, GeyserIntent::On(800.0), None);
        let command = command.unwrap();
        memory.geyser_sent(&command, at(11, 0), Sent::Unsure);
        assert_eq!(memory.unsure_press().map(|(sent, at)| (sent.buttons, at)), Some((vec![Button::W800], at(11, 0))));
        let mut notify = Vec::new();
        memory.geyser.reading_at = Some(at(11, 1));
        assert!(geyser_command(&mut memory, &on, None, Control::Full, at(11, 1), &config, &mut notify).is_none());
        memory.geyser_sent(&command, at(11, 1), Sent::Pressed);
        assert!(memory.unsure_press().is_none());
    }

    #[test]
    fn off_clears_the_hold_and_leaves_every_burst_for_after_the_hour() {
        let mut memory = LoadsMemory::default();
        let running = drawing(800.0);
        memory.detector.running.insert(LoadKind::Geyser, running.clone());
        memory.holds.push(Hold { button: Button::W800, since: at(11, 0), heated_s: 0.0, day: false, own: true });
        memory.geyser.burst_run = Some(0);
        let (command, _) = manual(&mut memory, GeyserIntent::Off, Some(&running));
        assert!(command.is_some());
        assert!(memory.holds.is_empty());
        assert!(memory.geyser.burst_run.is_none());
        assert!(memory.geyser.bursts.iter().all(|slot| !slot.closed));
    }

    #[test]
    fn switching_off_toggles_the_elements_that_are_on() {
        let config = config();
        let off = Verdict { phase: LoadPhase::Stop, note: "Sunset.".into(), watts: None, slot: None };
        let mut notify = Vec::new();
        let mut memory = LoadsMemory::default();
        assert!(geyser_command(&mut memory, &off, None, Control::Full, at(17, 30), &config, &mut notify).is_none());

        let both = Running { watts: 2000.0, since: at(17, 0) };
        memory.detector.running.insert(LoadKind::Geyser, both.clone());
        let command = geyser_command(&mut memory, &off, Some(&both), Control::Full, at(17, 30), &config, &mut notify).unwrap();
        assert_eq!(command, GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800, Button::W1200] });
        memory.geyser_sent(&command, at(17, 30), Sent::Pressed);
        memory.geyser.reading_at = Some(at(17, 34));
        let high = Running { watts: 1200.0, since: at(17, 0) };
        assert!(geyser_command(&mut memory, &off, Some(&high), Control::Full, at(17, 34), &config, &mut notify).is_none(), "no second press on the spot");
        memory.geyser.reading_at = Some(at(17, 40));
        let again = geyser_command(&mut memory, &off, Some(&high), Control::Full, at(17, 40), &config, &mut notify).unwrap();
        assert_eq!(again.buttons, vec![Button::W1200], "only what is still on");
        memory.geyser_sent(&again, at(17, 40), Sent::Pressed);
        assert!(geyser_command(&mut memory, &off, None, Control::Full, at(17, 41), &config, &mut notify).is_none());
        assert_eq!(memory.geyser.check.as_ref().map(|check| check.state), Some(CheckState::Checking), "waits for a reading after the press");
        memory.geyser.reading_at = Some(at(17, 42));
        assert!(geyser_command(&mut memory, &off, None, Control::Full, at(17, 42), &config, &mut notify).is_none());
        assert_eq!(memory.geyser.check.as_ref().map(|check| check.state), Some(CheckState::Confirmed));
        assert!(notify.iter().all(|Notice { body, .. }| !body.contains("On/Off")));
    }

    #[test]
    fn after_a_failed_day_a_drawing_geyser_still_has_its_elements_switched_off() {
        let config = config();
        let off = Verdict { phase: LoadPhase::Stop, note: "Switch the geyser off for the night.".into(), watts: None, slot: None };
        let down = Verdict { phase: LoadPhase::Stop, note: "Clouds.".into(), watts: Some(config.geyser_low_watts), slot: None };
        let on = Verdict { phase: LoadPhase::Ready, note: "Sun.".into(), watts: Some(config.geyser_low_watts), slot: None };
        let drawing = Running { watts: config.geyser_low_watts + config.geyser_high_watts, since: at(18, 0) };
        let mut notify = Vec::new();
        let mut memory = LoadsMemory::default();
        assert!(geyser_command(&mut memory, &on, None, Control::OffOnly, at(18, 0), &config, &mut notify).is_none());
        assert!(geyser_command(&mut memory, &down, Some(&drawing), Control::OffOnly, at(18, 0), &config, &mut notify).is_none());
        let command = geyser_command(&mut memory, &off, Some(&drawing), Control::OffOnly, at(18, 0), &config, &mut notify).unwrap();
        assert_eq!(command, GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800, Button::W1200] });
    }

    #[test]
    fn manual_switching_works_from_the_load_and_never_presses_on_off() {
        let config = AutomationConfig { geyser_esp32_host: "geyser".into(), ..config() };
        let high = Running { watts: 1200.0, since: at(12, 0) };
        let mut notify = Vec::new();
        let mut memory = LoadsMemory::default();
        memory.geyser.room_w = 3000.0;
        assert!(manual_geyser(&mut memory, GeyserIntent::Off, None, true, at(11, 0), &config, &mut notify).is_none());
        assert!(notify[0].body.contains("already off"));
        assert_eq!(manual_geyser(&mut memory, GeyserIntent::Off, Some(&high), true, at(11, 0), &config, &mut notify).unwrap().buttons, vec![Button::W1200]);
        assert_eq!(manual_geyser(&mut memory, GeyserIntent::On(800.0), Some(&high), true, at(11, 0), &config, &mut notify).unwrap().buttons, vec![Button::W800, Button::W1200]);
        assert_eq!(manual_geyser(&mut memory, GeyserIntent::On(2000.0), None, true, at(11, 0), &config, &mut notify).unwrap().buttons, vec![Button::W800, Button::W1200]);
        assert!(manual_geyser(&mut memory, GeyserIntent::On(1200.0), Some(&high), true, at(11, 0), &config, &mut notify).is_none());
        assert!(notify.last().unwrap().body.contains("already on at 1200 W"));

        memory.geyser.unknown_w = 1900.0;
        assert!(manual_geyser(&mut memory, GeyserIntent::On(2000.0), None, true, at(11, 0), &config, &mut notify).is_none());
        assert!(notify.last().unwrap().body.contains("can't place"));
    }

    #[test]
    fn with_the_esp32_in_charge_a_load_step_is_the_geyser_only_after_a_press() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let quiet = |at_: NaiveDateTime, load: f64| {
            let mut input = auto_input(at_, load, &sun, &config);
            input.remote_ready = false;
            input
        };
        let mut unheard = running_app();
        step(&mut unheard, &quiet(at(11, 0), 300.0));
        step(&mut unheard, &quiet(at(11, 2), 1500.0));
        assert!(unheard.detector.running(LoadKind::Geyser).is_none(), "nobody pressed: another load");

        let mut heard = running_app();
        step(&mut heard, &quiet(at(11, 0), 300.0));
        let mut remote = quiet(at(11, 2), 1500.0);
        remote.geyser_heard_at = Some(at(11, 1));
        step(&mut heard, &remote);
        assert_eq!(heard.detector.running(LoadKind::Geyser).map(|r| r.watts), Some(1200.0));
        step(&mut heard, &quiet(at(11, 30), 2500.0));
        assert_eq!(heard.detector.running(LoadKind::Geyser).map(|r| r.watts), Some(1200.0), "a later step isn't a level change");
        step(&mut heard, &quiet(at(11, 32), 1300.0));
        step(&mut heard, &quiet(at(11, 34), 300.0));
        assert!(heard.detector.running(LoadKind::Geyser).is_none(), "its thermostat can still switch it off");
    }

    #[test]
    fn the_hotplate_coming_on_switches_the_geyser_off_at_once() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let mut memory = running_app();
        let mut ask = auto_input(at(11, 0), 300.0, &sun, &config);
        ask.geyser_request = Some(GeyserRequest::Switch(GeyserIntent::On(1200.0)));
        let command = step(&mut memory, &ask).geyser_command.unwrap();
        memory.geyser_sent(&command, at(11, 0), Sent::Pressed);
        step(&mut memory, &auto_input(at(11, 2), 1500.0, &sun, &config));
        assert_eq!(memory.detector.running(LoadKind::Geyser).map(|r| r.watts), Some(1200.0));

        let cooking = step(&mut memory, &auto_input(at(11, 4), 2600.0, &sun, &config));
        assert_eq!(memory.detector.running(LoadKind::Geyser).map(|r| r.watts), Some(1200.0), "the step is the hotplate, not the geyser");
        let down = cooking.geyser_command.expect("the geyser comes down at once, press gap or not");
        assert_eq!(down, GeyserCommand { intent: GeyserIntent::On(800.0), buttons: vec![Button::W800, Button::W1200] });
        assert!(cooking.notify.iter().any(|Notice { body, .. }| body.contains("inverter isn't overloaded")));
    }

    #[test]
    fn beside_the_hotplate_the_geyser_runs_at_800_and_goes_off_above_3300_w() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), hotplate_enabled: true, ..config() };
        let sun = sunny(800.0);
        let mut memory = running_app();
        sun_up(&mut memory, at(12, 40), 1500.0);
        step(&mut memory, &auto_input(at(12, 40), 1100.0, &sun, &config));
        let mut yes = auto_input(at(12, 41), 1100.0, &sun, &config);
        yes.answer = Some(LoadsAnswer::Yes);
        let on = step(&mut memory, &yes);
        let command = on.geyser_command.expect("the geyser takes the sun at 800 W beside the hotplate");
        assert_eq!(command.intent, GeyserIntent::On(800.0));
        assert!(on.notify.iter().any(|Notice { body, .. }| body.contains("Keep the hotplate at 1800 W or below")), "{:?}", on.notify);
        let log = on.log.as_ref().expect("an answer and a press are logged");
        assert_eq!(log["command"]["buttons"], serde_json::json!(["800"]));
        assert_eq!(log["answer"], "Yes");
        assert_eq!(log["hotplate_maybe_on"], true);
        memory.geyser_sent(&command, at(12, 41), Sent::Pressed);
        step(&mut memory, &auto_input(at(12, 46), 1900.0, &sun, &config));
        assert_eq!(memory.detector.running(LoadKind::Geyser).map(|r| r.watts), Some(800.0));

        let high = step(&mut memory, &auto_input(at(12, 51), 3500.0, &sun, &config));
        let off = high.geyser_command.expect("off at once above 3300 W");
        assert_eq!(off.intent, GeyserIntent::Off);
    }

    #[test]
    fn the_geyser_never_takes_more_than_the_inverter_has_left() {
        let config = AutomationConfig { geyser_esp32_host: "geyser".into(), inverter_max_w: 3600.0, ..config() };
        let sun = sunny(800.0);
        let input = |load: f64| LoadsInput { load_w: Some(load), ..input(at(11, 0), 100.0, 3000.0, load, Some(&sun), &config) };
        assert!((geyser_room(&input(1240.0), &None, &None, &None, false, &config) - 2000.0).abs() < 1.0);
        assert_eq!(geyser_room(&input(300.0), &None, &None, &None, true, &config), 800.0, "only the lowest level beside the hotplate");
        assert_eq!(geyser_room(&input(2300.0), &None, &None, &None, true, &config), 0.0, "no room to start below 3000 W");
        let low = Some(Running { watts: 800.0, since: at(12, 0) });
        assert_eq!(geyser_room(&input(3250.0), &low, &None, &None, true, &config), 800.0, "stays on up to 3300 W");
        assert_eq!(geyser_room(&input(3400.0), &low, &None, &None, true, &config), 0.0, "off above 3300 W");
        let both = Running { watts: 2000.0, since: at(10, 0) };
        let down = keep_inverter_safe(&both, 1300.0, false, &config);
        assert_eq!((down.phase, down.watts), (LoadPhase::Stop, Some(1200.0)));

        let mut memory = LoadsMemory::default();
        memory.geyser.room_w = 1000.0;
        let mut notify = Vec::new();
        let capped = manual_geyser(&mut memory, GeyserIntent::On(2000.0), None, true, at(11, 0), &config, &mut notify).unwrap();
        assert_eq!(capped.intent, GeyserIntent::On(800.0));
        memory.geyser.room_w = 0.0;
        assert!(manual_geyser(&mut memory, GeyserIntent::On(800.0), None, true, at(11, 0), &config, &mut notify).is_none());
    }

    #[test]
    fn the_element_lights_follow_the_load_the_thermostat_and_the_presses() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let mut by_hand = auto_input(at(11, 0), 300.0, &sun, &config);
        by_hand.remote_ready = false;
        let first = step(&mut memory, &by_hand);
        assert!(first.status.geyser.elements.is_none());
        let mut heating = auto_input(at(11, 2), 2300.0, &sun, &config);
        heating.remote_ready = false;
        heating.geyser_heard_at = Some(at(11, 1));
        let on = step(&mut memory, &heating).status.geyser.elements.unwrap();
        assert_eq!((on.low, on.high, on.unsure), (ElementState::Heating, ElementState::Heating, false));
        let mut cut = auto_input(at(11, 40), 300.0, &sun, &config);
        cut.remote_ready = false;
        let warm = step(&mut memory, &cut).status.geyser.elements.unwrap();
        assert_eq!((warm.low, warm.high), (ElementState::KeepWarm, ElementState::KeepWarm));
        memory.geyser_sent(&GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W1200] }, at(11, 41), Sent::Pressed);
        let mut after = auto_input(at(11, 42), 300.0, &sun, &config);
        after.remote_ready = false;
        let one = step(&mut memory, &after).status.geyser.elements.unwrap();
        assert_eq!((one.low, one.high), (ElementState::KeepWarm, ElementState::Off));
        let mut remote = auto_input(at(11, 50), 300.0, &sun, &config);
        remote.remote_ready = false;
        remote.geyser_heard_at = Some(at(11, 49));
        remote.geyser_heard_button = Some(Button::W800);
        let pressed = step(&mut memory, &remote).status.geyser.elements.unwrap();
        assert_eq!((pressed.low, pressed.high, pressed.unsure), (ElementState::Off, ElementState::Off, false));
        assert!(pressed.why.contains("800 W pressed on the remote"));
        let mut same = auto_input(at(11, 51), 300.0, &sun, &config);
        same.remote_ready = false;
        same.geyser_heard_at = Some(at(11, 49) + Duration::seconds(2));
        same.geyser_heard_button = Some(Button::W800);
        let still = step(&mut memory, &same).status.geyser.elements.unwrap();
        assert_eq!(still.low, ElementState::Off);
        let mut power = auto_input(at(11, 55), 300.0, &sun, &config);
        power.remote_ready = false;
        power.geyser_heard_at = Some(at(11, 54));
        power.geyser_heard_button = Some(Button::Power);
        assert!(step(&mut memory, &power).status.geyser.elements.unwrap().unsure);
    }

    #[test]
    fn hot_water_has_its_elements_switched_off_so_it_doesnt_heat_again() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), geyser_daily_kwh: 1.0, ..config() };
        let sun = sunny(800.0);
        let mut memory = LoadsMemory::default();
        let mut by_hand = auto_input(at(11, 0), 300.0, &sun, &config);
        by_hand.remote_ready = false;
        step(&mut memory, &by_hand);
        for minute in (2..=58).step_by(8) {
            let mut heating = auto_input(at(11, minute), 1500.0, &sun, &config);
            heating.remote_ready = false;
            heating.geyser_heard_at = Some(at(11, 1));
            step(&mut memory, &heating);
        }
        let cut = step(&mut memory, &auto_input(at(12, 2), 300.0, &sun, &config));
        assert_eq!(cut.status.geyser.row.phase, LoadPhase::Done);
        assert!(cut.geyser_command.is_none(), "no tidy-up press right after the thermostat");
        step(&mut memory, &auto_input(at(16, 30), 305.0, &sun, &config));
        let evening = step(&mut memory, &auto_input(at(16, 50), 300.0, &sun, &config));
        let command = evening.geyser_command.expect("the selected element is switched off before sunset");
        assert_eq!(command, GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W1200] });
    }

    #[test]
    fn the_family_saying_the_geyser_is_on_sticks_although_the_app_pressed_nothing() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let mut memory = running_app();
        step(&mut memory, &auto_input(at(13, 47), 600.0, &sun, &config));
        step(&mut memory, &auto_input(at(13, 49), 2650.0, &sun, &config));
        let edits = [LoadEdit { load: LoadKind::Geyser, state: EditState::On, watts: Some(2000.0), kwh: None, soc: None }];
        let mut edited = auto_input(at(13, 50), 2650.0, &sun, &config);
        edited.edits = &edits;
        step(&mut memory, &edited);
        let later = step(&mut memory, &auto_input(at(13, 53), 2650.0, &sun, &config));
        assert_eq!(memory.detector.running(LoadKind::Geyser).map(|r| r.watts), Some(2000.0));
        assert_ne!(later.status.geyser.row.phase, LoadPhase::Waiting);
    }

    #[test]
    fn a_manual_2000_w_is_not_turned_down_for_a_drain() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sky = sunny(150.0);
        let mut memory = running_app();
        let mut ask = auto_input(at(11, 0), 300.0, &sky, &config);
        ask.geyser_request = Some(GeyserRequest::Switch(GeyserIntent::On(2000.0)));
        let command = step(&mut memory, &ask).geyser_command.unwrap();
        memory.geyser_sent(&command, at(11, 0), Sent::Pressed);
        let on = step(&mut memory, &auto_input(at(11, 2), 2300.0, &sky, &config));
        assert_eq!(on.status.geyser.row.running_w, Some(2000.0));

        for minute in 3..=20 {
            let mut input = auto_input(at(11, minute), 2300.0, &sky, &config);
            input.soc = Some(70.0);
            input.battery_w = Some(-900.0);
            let result = step(&mut memory, &input);
            assert!(result.geyser_command.is_none(), "minute {minute}: {:?}", result.status.geyser.row.note);
            assert_eq!(result.status.geyser.row.running_w, Some(2000.0));
        }
    }

    #[test]
    fn a_short_drain_the_sun_refills_later_leaves_the_geyser_on() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let mut memory = running_app();
        let mut ask = auto_input(at(11, 0), 300.0, &sun, &config);
        ask.geyser_request = Some(GeyserRequest::Switch(GeyserIntent::On(800.0)));
        let command = step(&mut memory, &ask).geyser_command.unwrap();
        memory.geyser_sent(&command, at(11, 0), Sent::Pressed);
        let reading = |minute: u32| {
            let mut input = input(at(11, minute), 97.0, 2300.0, 1550.0, Some(&sun), &config);
            input.remote_ready = true;
            input.battery_w = Some(-450.0);
            input
        };
        step(&mut memory, &auto_input(at(11, 2), 1100.0, &sun, &config));
        for minute in [4, 7, 10, 13] {
            let result = step(&mut memory, &reading(minute));
            assert!(
                result.geyser_command.as_ref().is_none_or(|command| command.intent != GeyserIntent::Off),
                "minute {minute}: {:?} {:?}",
                result.geyser_command,
                result.status.geyser.row.note
            );
        }
    }

    #[test]
    fn a_draining_battery_turns_the_geyser_down_to_what_the_sun_carries() {
        let config = config();
        let both = Running { watts: 2000.0, since: at(12, 0) };
        let down = turn_down_for_drain(&both, 894.0, &config);
        assert_eq!((down.phase, down.watts), (LoadPhase::Stop, Some(800.0)));
        let a_little = turn_down_for_drain(&both, 400.0, &config);
        assert_eq!(a_little.watts, Some(1200.0));
        let low = Running { watts: 800.0, since: at(12, 0) };
        assert_eq!(turn_down_for_drain(&low, 500.0, &config).watts, None, "nothing lower fits: off");
    }

    #[test]
    fn a_full_battery_starts_the_geyser_high_and_steps_it_up_a_level_at_a_time() {
        let config = config();
        let sunny_full = SunNow { spare: 1800.0, full: true, draining: false, explained: true, step_up_ok: true };
        let planned_low = Verdict { phase: LoadPhase::Ready, note: "Turn the geyser on at 800 W.".into(), watts: Some(800.0), slot: None };
        assert_eq!(sun_for_geyser(planned_low, &sunny_full, None, &config).watts, Some(2000.0));

        let running = |watts: f64| Verdict { phase: LoadPhase::Running, note: "Heating.".into(), watts: Some(watts), slot: None };
        let low = Running { watts: 800.0, since: at(11, 0) };
        assert_eq!(sun_for_geyser(running(800.0), &sunny_full, Some(&low), &config).watts, Some(1200.0), "one level at a time");
        let high = Running { watts: 1200.0, since: at(11, 0) };
        assert_eq!(sun_for_geyser(running(1200.0), &sunny_full, Some(&high), &config).watts, Some(2000.0));
        let waiting = SunNow { step_up_ok: false, ..sunny_full };
        assert_eq!(sun_for_geyser(running(800.0), &waiting, Some(&low), &config).watts, Some(800.0));
        let draining = SunNow { draining: true, ..sunny_full };
        assert_eq!(sun_for_geyser(running(800.0), &draining, Some(&low), &config).watts, Some(800.0));

        let mut memory = LoadsMemory::default();
        let mut notify = Vec::new();
        let up = geyser_command(&mut memory, &running(1200.0), Some(&low), Control::Full, at(11, 30), &config, &mut notify).unwrap();
        assert_eq!(up, GeyserCommand { intent: GeyserIntent::On(1200.0), buttons: vec![Button::W1200, Button::W800] });
        assert!(notify[0].body.starts_with("Turning the geyser up to 1200 W"));
    }

    #[test]
    fn a_full_battery_that_isnt_draining_keeps_running_loads_on() {
        let stop = || Verdict { phase: LoadPhase::Stop, note: "Unplug the scooter — the sun can't carry the charger right now.".into(), watts: None, slot: None };
        let kept = sun_carries(stop(), Some(600.0), true, GridShare::Sun);
        assert_eq!((kept.phase, kept.watts), (LoadPhase::Running, Some(600.0)));
        assert_eq!(sun_carries(stop(), Some(600.0), false, GridShare::Sun).phase, LoadPhase::Stop);
        assert_eq!(sun_carries(stop(), None, true, GridShare::Sun).phase, LoadPhase::Stop);

        let charging = sun_covers(stop(), Some(600.0), Some(at(10, 0)), false);
        assert_eq!(charging.phase, LoadPhase::Running);
        assert!(charging.note.contains("fills by about 10:00"), "{}", charging.note);
        assert_eq!(sun_covers(stop(), Some(600.0), None, false).phase, LoadPhase::Stop);
        assert_eq!(sun_covers(stop(), Some(600.0), None, true).phase, LoadPhase::Running);
    }

    #[test]
    fn unused_sun_goes_to_the_geyser_and_keeps_it_on() {
        let config = config();
        let waiting = || Verdict { phase: LoadPhase::Waiting, note: "Best sun for it: 12:00 PM.".into(), watts: Some(800.0), slot: None };
        let full = SunNow { spare: 1500.0, full: true, draining: false, explained: true, step_up_ok: true };
        let now = sun_for_geyser(waiting(), &full, None, &config);
        assert_eq!((now.phase, now.watts), (LoadPhase::Ready, Some(1200.0)));
        assert!(now.note.contains("battery is full"));

        let charging = SunNow { full: false, ..full };
        assert_eq!(sun_for_geyser(waiting(), &charging, None, &config).phase, LoadPhase::Waiting, "only sun the full battery can't take");
        let little = SunNow { spare: 300.0, ..full };
        let unknown = SunNow { explained: false, ..full };
        assert_eq!(sun_for_geyser(waiting(), &unknown, None, &config).phase, LoadPhase::Waiting, "a big load it can't place may be the geyser");
        assert_eq!(sun_for_geyser(waiting(), &little, None, &config).phase, LoadPhase::Waiting);

        let stop = || Verdict { phase: LoadPhase::Stop, note: "Switch the geyser off.".into(), watts: None, slot: None };
        let heating = Running { watts: 1200.0, since: at(11, 0) };
        let carried = sun_for_geyser(stop(), &SunNow { spare: 1300.0, full: false, draining: false, explained: true, step_up_ok: true }, Some(&heating), &config);
        assert_eq!(carried.phase, LoadPhase::Running);
        let drains = sun_for_geyser(stop(), &SunNow { spare: 1300.0, full: false, draining: true, explained: true, step_up_ok: true }, Some(&heating), &config);
        assert_eq!(drains.phase, LoadPhase::Stop);
        let both = Running { watts: 2000.0, since: at(11, 0) };
        assert_eq!(sun_for_geyser(stop(), &SunNow { spare: 1300.0, full: false, draining: false, explained: true, step_up_ok: true }, Some(&both), &config).phase, LoadPhase::Stop);
    }

    #[test]
    fn on_off_is_not_pressed_to_switch_on_while_an_unplaced_load_could_be_the_geyser() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let mut quiet = sunny_app(at(11, 0));
        assert!(step(&mut quiet, &auto_input(at(11, 0), 300.0, &sun, &config)).geyser_command.is_some());

        let mut restarted = LoadsMemory::default();
        let first = step(&mut restarted, &auto_input(at(11, 0), 1100.0, &sun, &config));
        assert!(first.geyser_command.is_none(), "800 W the app can't place may be the geyser already on");
        let mut ask = auto_input(at(11, 1), 1110.0, &sun, &config);
        ask.geyser_request = Some(GeyserRequest::Switch(GeyserIntent::On(1200.0)));
        let manual = step(&mut restarted, &ask);
        assert!(manual.geyser_command.is_none());
        assert!(manual.notify.iter().any(|Notice { body, .. }| body.contains("can't place")));
    }

    #[test]
    fn spare_sun_held_off_by_an_unplaced_load_asks_and_a_no_lets_the_geyser_on() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), hotplate_enabled: true, ..config() };
        let sun = sunny(800.0);
        let mut memory = running_app();
        let first = step(&mut memory, &auto_input(at(12, 40), 850.0, &sun, &config));
        assert!(first.geyser_command.is_none());
        let ask = first.asks.iter().find(|ask| ask.title == HOTPLATE_TITLE).expect("asks about the unplaced load");
        assert!(ask.body.contains("Is the hotplate on?"));
        let again = step(&mut memory, &auto_input(at(12, 45), 860.0, &sun, &config));
        assert!(again.asks.is_empty());

        let mut answered = auto_input(at(12, 46), 860.0, &sun, &config);
        answered.answer = Some(LoadsAnswer::No);
        let on = step(&mut memory, &answered);
        assert!(on.geyser_command.is_some_and(|command| matches!(command.intent, GeyserIntent::On(_))));
    }

    #[test]
    fn the_motor_stopping_beside_the_esp32_geyser_isnt_taken_as_hot_water() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), hotplate_enabled: true, ..config() };
        let sun = sunny(800.0);
        let mut memory = running_app();
        step(&mut memory, &auto_input(at(13, 22), 830.0, &sun, &config));
        memory.detector.running.insert(LoadKind::Water, Running { watts: 1000.0, since: at(13, 20) });
        memory.detector.running.insert(LoadKind::Geyser, Running { watts: 800.0, since: at(13, 24) });
        step(&mut memory, &auto_input(at(13, 40), 1670.0, &sun, &config));
        memory.geyser_delivered_wh = 2100.0;

        let motor_off = step(&mut memory, &auto_input(at(13, 53), 890.0, &sun, &config));
        assert_eq!(memory.detector.running(LoadKind::Geyser).map(|r| r.watts), Some(800.0), "{:?}", motor_off.log);
        assert!(memory.detector.running(LoadKind::Water).is_none());
        assert!(memory.geyser_heated_at.is_none());
        assert!(motor_off.geyser_command.as_ref().is_none_or(|command| command.intent != GeyserIntent::Off), "{:?}", motor_off.geyser_command);
    }

    #[test]
    fn a_drop_after_switching_an_idle_geyser_off_means_it_was_still_heating() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), geyser_daily_kwh: 1.0, ..config() };
        let sun = sunny(800.0);
        let mut memory = running_app();
        memory.detector.running.insert(LoadKind::Geyser, Running { watts: 800.0, since: at(13, 0) });
        step(&mut memory, &auto_input(at(13, 40), 1100.0, &sun, &config));
        memory.geyser_delivered_wh = 2100.0;
        let cut = step(&mut memory, &auto_input(at(13, 53), 300.0, &sun, &config));
        assert!(memory.geyser_heated_at.is_some(), "{}", cut.log.as_ref().unwrap());
        assert!(cut.geyser_command.is_none(), "no tidy-up press after the thermostat: {:?}", cut.geyser_command);
        step(&mut memory, &auto_input(at(16, 35), 805.0, &sun, &config));
        let evening = step(&mut memory, &auto_input(at(16, 50), 802.0, &sun, &config));
        let command = evening.geyser_command.expect("the idle element is switched off before sunset");
        memory.geyser_sent(&command, at(16, 50), Sent::Pressed);

        let after = step(&mut memory, &auto_input(at(16, 55), 300.0, &sun, &config));
        assert!(memory.geyser_heated_at.is_none(), "{:?}", after.log);
        assert!(after.notify.iter().any(|Notice { body, .. }| body.contains("still heating")));
    }

    fn hot_since_11_33(config: &AutomationConfig, sun: &Forecast) -> LoadsMemory {
        let mut memory = running_app();
        step(&mut memory, &auto_input(at(11, 30), 300.0, sun, config));
        memory.geyser_heated_at = Some(at(11, 33));
        memory.geyser_delivered_wh = 2700.0;
        memory
    }

    #[test]
    fn the_hot_geyser_tops_up_once_on_spare_sun_before_its_window_ends() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let mut memory = hot_since_11_33(&config, &sun);

        let early = step(&mut memory, &auto_input(at(12, 30), 310.0, &sun, &config));
        assert!(early.geyser_command.is_none());
        assert_eq!(early.status.geyser.row.phase, LoadPhase::Done);
        assert!(early.status.geyser.row.note.as_deref().unwrap_or_default().contains("tops up once more"), "{:?}", early.status.geyser.row.note);

        let on = step(&mut memory, &auto_input(at(13, 10), 320.0, &sun, &config));
        let command = on.geyser_command.clone().unwrap_or_else(|| panic!("{}", on.log.as_ref().unwrap()));
        let GeyserIntent::On(level) = command.intent else { panic!("{command:?}") };
        assert!(on.notify.iter().any(|Notice { body, .. }| body.contains("topping it up")));
        memory.geyser_sent(&command, at(13, 10), Sent::Pressed);
        step(&mut memory, &auto_input(at(13, 14), 320.0 + level, &sun, &config));
        assert!(memory.detector.running(LoadKind::Geyser).is_some());

        step(&mut memory, &auto_input(at(13, 30), 325.0 + level, &sun, &config));
        let cut = step(&mut memory, &auto_input(at(13,  45), 330.0, &sun, &config));
        assert!(memory.geyser.reheated_at.is_some(), "{}", cut.log.as_ref().unwrap());
        assert!(cut.notify.iter().any(|Notice { body, .. }| body.starts_with("Topped up")));
        assert!(cut.geyser_command.is_none(), "no tidy-up press after the thermostat");

        let later = step(&mut memory, &auto_input(at(14, 30), 340.0, &sun, &config));
        assert!(later.geyser_command.is_none());
        assert_eq!(later.status.geyser.row.phase, LoadPhase::Done);
        assert!(later.status.geyser.row.note.as_deref().unwrap_or_default().contains("again at 1:45 PM"), "{:?}", later.status.geyser.row.note);

        let before_sunset = step(&mut memory, &auto_input(at(16, 50), 345.0, &sun, &config));
        assert_eq!(before_sunset.geyser_command.map(|command| command.intent), Some(GeyserIntent::Off));
    }

    #[test]
    fn a_top_up_press_that_draws_nothing_switches_the_elements_off_before_sunset() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let mut memory = hot_since_11_33(&config, &sun);
        let on = step(&mut memory, &auto_input(at(13, 10), 320.0, &sun, &config));
        let command = on.geyser_command.unwrap();
        memory.geyser_sent(&command, at(13, 10), Sent::Pressed);

        let none = step(&mut memory, &auto_input(at(13, 14), 325.0, &sun, &config));
        assert!(none.geyser_command.is_none());
        assert!(none.notify.iter().any(|Notice { body, .. }| body.contains("still hot")));
        assert!(memory.geyser.failed_on.is_none());
        assert!(memory.elements.hot && memory.selected_on().is_some());

        assert!(step(&mut memory, &auto_input(at(13, 20), 330.0, &sun, &config)).geyser_command.is_none());
        let off = step(&mut memory, &auto_input(at(16, 50), 335.0, &sun, &config)).geyser_command.expect("the elements go back off");
        assert_eq!(off.intent, GeyserIntent::Off);
        assert_eq!(off.buttons, command.buttons);
    }

    #[test]
    fn the_top_up_waits_while_a_big_load_is_on() {
        let config = AutomationConfig { geyser_auto_control: true, geyser_esp32_host: "geyser".into(), ..config() };
        let sun = sunny(800.0);
        let mut memory = hot_since_11_33(&config, &sun);
        memory.detector.running.insert(LoadKind::Water, Running { watts: 750.0, since: at(13, 0) });
        let busy = step(&mut memory, &auto_input(at(13, 10), 1070.0, &sun, &config));
        assert!(busy.geyser_command.is_none(), "{:?}", busy.geyser_command);
        assert_eq!(busy.status.geyser.row.phase, LoadPhase::Waiting);
        assert!(busy.status.geyser.row.note.as_deref().unwrap_or_default().contains("Tops it up once more"));
    }

    #[test]
    fn a_turn_down_toggles_one_element() {
        let config = config();
        let down = Verdict { phase: LoadPhase::Stop, note: "Clouds.".into(), watts: Some(1200.0), slot: None };
        let both = Running { watts: 2000.0, since: at(12, 0) };
        let mut memory = LoadsMemory::default();
        let mut notify = Vec::new();
        let command = geyser_command(&mut memory, &down, Some(&both), Control::Full, at(12, 30), &config, &mut notify).unwrap();
        assert_eq!(command, GeyserCommand { intent: GeyserIntent::On(1200.0), buttons: vec![Button::W800] });
        assert!(notify[0].body.starts_with("Turning the geyser down to 1200 W"));
    }

    fn without_battery(mut input: LoadsInput<'_>) -> LoadsInput<'_> {
        input.soc = None;
        input.rated_ah = 0.0;
        input.charge_a = None;
        input.battery_w = None;
        input.tonight_needs_soc = None;
        input.no_battery = true;
        input.press_on_load = true;
        input
    }

    #[test]
    fn without_a_battery_the_cloudy_morning_still_asks_but_nothing_starts_at_noon() {
        let (config, sky) = (leak(rules_config()), leak(sunny(120.0)));
        let mut memory = running_app();
        let mut steps = Vec::new();
        let mut now = at(9, 30);
        while now <= at(15, 0) {
            steps.push(step(&mut memory, &without_battery(day_at(now, 55.0, 150.0, 300.0, sky, config))));
            now += Duration::minutes(5);
        }
        assert_eq!(asks_about_geyser(&steps), 3);
        assert!(steps.iter().all(|step| step.geyser_command.is_none()), "no automatic 12:00 start");
        assert!(steps.iter().all(|step| step.status.geyser_required.is_none()));
        assert!(steps.iter().all(|step| !step.status.grid_now));
    }

    #[test]
    fn without_a_battery_on_now_still_starts_the_geyser_and_the_grid_covers_the_rest() {
        let (config, sky) = (leak(rules_config()), leak(sunny(120.0)));
        let mut memory = running_app();
        let mut now = at(9, 30);
        while now <= at(10, 5) {
            step(&mut memory, &without_battery(day_at(now, 55.0, 150.0, 300.0, sky, config)));
            now += Duration::minutes(5);
        }
        let mut answered = without_battery(day_at(at(10, 10), 55.0, 150.0, 300.0, sky, config));
        answered.answer = Some(LoadsAnswer::GeyserOnNow);
        let result = step(&mut memory, &answered);
        assert_eq!(result.geyser_command.map(|c| c.intent), Some(GeyserIntent::On(800.0)), "{:?}", result.status.geyser.row.note);
        let note = result.status.geyser.row.note.unwrap();
        assert!(note.contains("grid covers what the sun doesn't") && !note.contains("battery"), "{note}");
    }

    #[test]
    fn without_a_battery_a_load_goes_on_only_where_the_spare_sun_covers_it() {
        let (config, sky) = (leak(rules_config()), leak(sunny(800.0)));
        let mut memory = sunny_app(at(11, 0));
        let bright = step(&mut memory, &without_battery(day_at(at(11, 0), 0.0, 1800.0, 300.0, sky, config)));
        let GeyserIntent::On(level) = bright.geyser_command.clone().expect("the spare sun covers the geyser").intent else { panic!("not an on") };
        let spare = bright.log.as_ref().and_then(|line| line["spare_w"].as_f64()).expect("the log carries the spare sun");
        assert!(level <= spare + 1.0, "{level} W must fit the {spare:.0} W spare");
        assert!(memory.grid_now().is_none(), "nothing is topped up from the grid");
        assert!(bright.status.plan.iter().all(|slot| slot.watts <= spare + 1.0));

        let (config, dim) = (leak(rules_config()), leak(sunny(150.0)));
        let mut memory = running_app();
        let weak = step(&mut memory, &without_battery(day_at(at(11, 0), 0.0, 300.0, 300.0, dim, config)));
        assert!(weak.geyser_command.is_none(), "{:?}", weak.status.geyser.row.note);
        assert!(memory.grid_now().is_none());
    }

    fn geyser_row_without_battery(memory: &mut LoadsMemory, now: NaiveDateTime, pv: f64, load: f64, sky: &'static Forecast, config: &'static AutomationConfig) -> LoadsStep {
        step(memory, &without_battery(day_at(now, 0.0, pv, load, sky, config)))
    }

    fn geyser_on_at_800(memory: &mut LoadsMemory) {
        memory.detector.running.insert(LoadKind::Geyser, Running { watts: 800.0, since: at(10, 40) });
    }

    #[test]
    fn without_a_battery_a_clearly_importing_house_stops_the_geyser_after_a_short_wait() {
        let (config, sky) = (leak(rules_config()), leak(sunny(550.0)));
        let mut memory = sunny_app(at(11, 0));
        geyser_on_at_800(&mut memory);
        let first = geyser_row_without_battery(&mut memory, at(11, 0), 500.0, 1100.0, sky, config);
        assert_ne!(first.status.geyser.row.phase, LoadPhase::Stop, "one low reading is not an import");
        let mut last = first;
        for minute in 1..=4 {
            last = geyser_row_without_battery(&mut memory, at(11, minute), 500.0, 1100.0, sky, config);
        }
        assert_eq!(last.status.geyser.row.phase, LoadPhase::Stop, "{:?}", last.status.geyser.row.note);
        assert!(last.status.geyser.row.note.unwrap().contains("spare sun can't carry"));
    }

    #[test]
    fn without_a_battery_a_held_back_panel_keeps_the_geyser_on_the_forecast() {
        let (config, sky) = (leak(rules_config()), leak(sunny(550.0)));
        let mut memory = sunny_app(at(11, 0));
        geyser_on_at_800(&mut memory);
        for minute in 0..=10 {
            let result = geyser_row_without_battery(&mut memory, at(11, minute), 1100.0, 1100.0, sky, config);
            assert_ne!(result.status.geyser.row.phase, LoadPhase::Stop, "minute {minute}: {:?}", result.status.geyser.row.note);
        }
    }

    #[test]
    fn without_a_battery_a_geyser_just_turned_down_waits_before_trusting_the_forecast_again() {
        let (config, sky) = (leak(rules_config()), leak(sunny(550.0)));
        let mut fresh = sunny_app(at(11, 10));
        let ready = geyser_row_without_battery(&mut fresh, at(11, 10), 300.0, 300.0, sky, config);
        assert!(ready.geyser_command.is_some(), "{:?}", ready.status.geyser.row.note);

        let mut cooling = sunny_app(at(11, 10));
        cooling.geyser.stepped_down_at = Some(at(11, 0));
        let waiting = geyser_row_without_battery(&mut cooling, at(11, 10), 300.0, 300.0, sky, config);
        assert!(waiting.geyser_command.is_none(), "{:?}", waiting.status.geyser.row.note);

        let mut later = sunny_app(at(11, 40));
        later.geyser.stepped_down_at = Some(at(11, 0));
        let again = geyser_row_without_battery(&mut later, at(11, 40), 300.0, 300.0, sky, config);
        assert!(again.geyser_command.is_some(), "{:?}", again.status.geyser.row.note);
    }

    #[test]
    fn without_a_battery_a_required_scooter_is_not_topped_up_from_the_grid() {
        let config = leak(AutomationConfig { ev_enabled: true, ..rules_config() });
        let dark = leak(sunny(60.0));
        let mut memory = running_app();
        let mut input = without_battery(day_at(at(11, 0), 0.0, 200.0, 300.0, dark, config));
        input.ev_reading = Some(EvReading { soc: 10.0, at: at(10, 55), live: true });
        let result = step(&mut memory, &input);
        assert!(result.status.plan.is_empty(), "{:?}", result.status.plan);
        assert!(memory.grid_now().is_none());

        let mut with_battery = day_at(at(11, 0), 70.0, 200.0, 300.0, dark, config);
        with_battery.ev_reading = Some(EvReading { soc: 10.0, at: at(10, 55), live: true });
        let mut other = running_app();
        step(&mut other, &with_battery);
        assert!(other.grid_now().is_some(), "with a battery the required scooter is topped up from the grid");
    }

    #[test]
    fn without_a_battery_nothing_heats_on_the_grid_at_night() {
        let config = rules_config();
        let flow = |no_battery: bool| {
            let mut memory = running_app();
            let night = |now: NaiveDateTime, load: f64, solar_mode: bool| {
                let mut input = night_input(now, load, true, &config);
                input.solar_mode = solar_mode;
                if no_battery {
                    input = without_battery(input);
                }
                input
            };
            step(&mut memory, &night(at(17, 30), 200.0, false));
            let late = step(&mut memory, &night(at(23, 0), 200.0, false));
            let start = step(&mut memory, &night(at(2, 50) + Duration::days(1), 200.0, true));
            (late.status.geyser.row.note, start.geyser_command)
        };
        let (_, with_battery) = flow(false);
        assert_eq!(with_battery.map(|command| command.intent), Some(GeyserIntent::On(800.0)));
        let (note, without) = flow(true);
        assert!(without.is_none());
        assert!(note.unwrap().contains("Off for the night"));
    }

    #[test]
    fn a_press_is_confirmed_on_the_house_load_even_out_of_season_when_the_battery_cant_check_it() {
        let config = AutomationConfig { geyser_winter_only: true, ..rules_config() };
        let july = Duration::days(240);
        let pressed = |press_on_load: bool| {
            let mut memory = running_app();
            let input = |now: NaiveDateTime, load: f64| LoadsInput { press_on_load, ..day_at(now + july, 80.0, 400.0, load, leak(sunny(800.0)), leak(config.clone())) };
            step(&mut memory, &input(at(11, 0), 1500.0));
            let off = GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] };
            memory.geyser_sent(&off, at(11, 1) + july, Sent::Pressed);
            for (minute, load) in [(2, 1500.0), (3, 700.0), (4, 310.0), (5, 320.0), (6, 330.0)] {
                step(&mut memory, &input(at(11, minute), load));
            }
            memory.geyser.pending.is_none()
        };
        assert!(!pressed(false), "the battery check would have cleared it; out of season nothing else does");
        assert!(pressed(true), "the load confirms the press");
    }

    struct Home {
        memory: LoadsMemory,
        config: &'static AutomationConfig,
        sky: &'static Forecast,
        on: (bool, bool),
        grid: bool,
        soc: f64,
        battery_w: Option<f64>,
        skip: bool,
        done: bool,
        sunset: Option<NaiveDateTime>,
        cuts: Vec<(NaiveDateTime, NaiveDateTime)>,
        pv: f64,
        presses: Vec<(NaiveDateTime, GeyserIntent, Vec<Button>)>,
    }

    impl Home {
        fn rainy() -> Home {
            Home {
                memory: running_app(),
                config: leak(rules_config()),
                sky: leak(sunny(120.0)),
                on: (false, false),
                grid: true,
                soc: 90.0,
                battery_w: None,
                skip: false,
                done: false,
                sunset: None,
                cuts: Vec::new(),
                pv: 150.0,
                presses: Vec::new(),
            }
        }

        fn cut(mut self, from: (u32, u32), until: (u32, u32)) -> Home {
            self.cuts.push((at(from.0, from.1), at(until.0, until.1)));
            self
        }

        fn load(&self, now: NaiveDateTime) -> f64 {
            let hot = self.cuts.iter().any(|(from, until)| now >= *from && now < *until);
            300.0
                + f64::from(now.minute() % 7)
                + if self.on.0 && !hot { 800.0 } else { 0.0 }
                + if self.on.1 && !hot { 1200.0 } else { 0.0 }
        }

        fn tick(&mut self, now: NaiveDateTime, request: Option<GeyserRequest>) -> LoadsStep {
            if !self.cuts.is_empty() && self.memory.day != Some(now.date()) {
                self.memory.new_day(now.date());
                self.memory.geyser_delivered_wh = 3000.0;
            }
            let mut input = day_at(now, self.soc, self.pv, self.load(now), self.sky, self.config);
            input.grid_on = Some(self.grid);
            input.battery_w = self.battery_w;
            if let Some(sunset) = self.sunset {
                input.sunset = sunset;
                input.daytime = now < sunset;
            }
            input.geyser_request = request;
            if self.skip {
                input.geyser_skip_on = Some(now.date());
            }
            if self.done {
                input.geyser_done_on = Some(now.date());
            }
            let result = step(&mut self.memory, &input);
            if let Some(command) = &result.geyser_command {
                for button in &command.buttons {
                    match button {
                        Button::W800 => self.on.0 = !self.on.0,
                        Button::W1200 => self.on.1 = !self.on.1,
                        _ => {}
                    }
                }
                self.memory.geyser_sent(command, now, Sent::Pressed);
                self.presses.push((now, command.intent, command.buttons.clone()));
            }
            result
        }

        fn run(&mut self, from: (u32, u32), to: (u32, u32)) {
            let mut now = at(from.0, from.1);
            while now <= at(to.0, to.1) {
                self.tick(now, None);
                now += Duration::minutes(2);
            }
        }

        fn on_presses(&self) -> Vec<NaiveDateTime> {
            self.presses.iter().filter(|(_, intent, _)| matches!(intent, GeyserIntent::On(_))).map(|(at, _, _)| *at).collect()
        }

        fn off_presses(&self) -> Vec<NaiveDateTime> {
            self.presses.iter().filter(|(_, intent, _)| *intent == GeyserIntent::Off).map(|(at, _, _)| *at).collect()
        }
    }

    fn minutes_between(from: NaiveDateTime, to: NaiveDateTime) -> i64 {
        (to - from).num_minutes()
    }

    #[test]
    fn todays_stale_belief_no_longer_turns_the_press_into_an_off_that_the_app_repeats() {
        let config = leak(rules_config());
        let sky = leak(sunny(120.0));
        let mut memory = running_app();
        memory.elements.set((true, false), at(10, 40), "remote".into());
        let load = |minute: u32, on: bool| 300.0 + f64::from(minute % 7) + if on { 750.0 } else { 0.0 };
        let tick = |memory: &mut LoadsMemory, hour: u32, minute: u32, on: bool, request: Option<GeyserRequest>| {
            let mut input = day_at(at(hour, minute), 90.0, 150.0, load(minute, on), sky, config);
            input.geyser_request = request;
            step(memory, &input)
        };
        tick(&mut memory, 10, 40, false, None);
        tick(&mut memory, 10, 46, true, None);
        assert!(memory.detector.running(LoadKind::Geyser).is_some(), "the start with no command is seen on the load");
        tick(&mut memory, 10, 50, true, None);
        let stopped = tick(&mut memory, 10, 54, false, None);
        assert!(stopped.notify.iter().any(|Notice { body, .. }| body.contains("switched off by hand")), "{:?}", stopped.notify);
        assert_eq!(memory.elements.selected, Some((false, false)), "the geyser stopped with no press from the app: the elements are off");

        tick(&mut memory, 11, 40, false, None);
        let press = tick(&mut memory, 11, 46, false, Some(GeyserRequest::Toggle(Button::W800))).geyser_command.expect("the press goes out");
        assert_eq!(press, GeyserCommand { intent: GeyserIntent::On(800.0), buttons: vec![Button::W800] }, "nothing was drawing, so it is an On");
        memory.geyser_sent(&press, at(11, 46), Sent::Pressed);

        let mut commands = Vec::new();
        for (minute, on) in [(48, true), (51, true), (54, true), (57, true)] {
            let result = tick(&mut memory, 11, minute, on, None);
            commands.extend(result.geyser_command);
        }
        assert!(commands.is_empty(), "the geyser is on after the press: nothing is pressed again, got {commands:?}");
        assert!(memory.detector.running(LoadKind::Geyser).is_some());
    }

    #[test]
    fn an_off_press_that_made_the_geyser_draw_is_taken_as_on_and_not_pressed_again() {
        let config = leak(rules_config());
        let sky = leak(sunny(120.0));
        let mut memory = running_app();
        memory.elements.set((true, false), at(10, 46), "the load shows it drawing about 800 W".into());
        let tick = |memory: &mut LoadsMemory, minute: u32, load: f64| step(memory, &day_at(at(11, minute), 90.0, 150.0, load, sky, config));
        tick(&mut memory, 40, 300.0);
        let off = GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] };
        memory.geyser.manual = Some(ManualPress { pressed: vec![Button::W800], added: Vec::new(), toggle: true });
        memory.geyser_sent(&off, at(11, 46), Sent::Pressed);
        tick(&mut memory, 48, 1100.0);
        let mut commands = Vec::new();
        for minute in [51, 53, 56, 59] {
            let result = tick(&mut memory, minute, 1100.0 + f64::from(minute));
            commands.extend(result.geyser_command);
            assert!(result.status.geyser.check.as_ref().is_none_or(|check| check.state != CheckState::NotConfirmed));
        }
        assert!(commands.is_empty(), "{commands:?}");
        assert_eq!(memory.elements.selected, Some((true, false)));
        assert!(memory.holds.iter().any(|hold| hold.button == Button::W800));
        assert!(memory.geyser.pending.is_none());
    }

    #[test]
    fn an_off_press_for_a_geyser_that_was_drawing_and_still_draws_is_not_pressed_again_on_the_spot() {
        let config = leak(rules_config());
        let sky = leak(sunny(120.0));
        let mut memory = running_app();
        memory.detector.running.insert(LoadKind::Geyser, Running { watts: 800.0, since: at(11, 0) });
        memory.elements.set((true, false), at(11, 0), "test".into());
        let tick = |memory: &mut LoadsMemory, minute: u32| step(memory, &day_at(at(11, minute), 90.0, 150.0, 1100.0 + f64::from(minute % 7), sky, config));
        tick(&mut memory, 44);
        let off = GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] };
        memory.geyser_sent(&off, at(11, 45), Sent::Pressed);
        for minute in [47, 49] {
            assert!(tick(&mut memory, minute).geyser_command.is_none(), "no repeat press");
        }
        assert_eq!(memory.elements.selected, Some((true, false)), "it was drawing before and still is: a missed press");
        assert!(memory.geyser_check_failed() && !memory.elements.unsure);
    }

    #[test]
    fn a_rainy_day_heats_on_the_grid_from_noon_three_and_five_each_run_until_the_thermostat_cuts_out() {
        let mut home = Home::rainy().cut((13, 40), (14, 30)).cut((16, 0), (16, 30)).cut((17, 55), (18, 30));
        home.run((9, 0), (15, 2));
        assert_eq!(home.memory.geyser.burst_run, Some(1), "3 PM owns the reheat with no press: {:?}", home.presses);
        home.run((15, 4), (17, 2));
        assert_eq!(home.memory.geyser.burst_run, Some(2), "and so does 5 PM: {:?}", home.presses);
        home.run((17, 4), (18, 40));
        let on = home.on_presses();
        let off = home.off_presses();
        let hours: Vec<(u32, u32)> = on.iter().map(|at| (at.hour(), at.minute() / 5)).collect();
        assert_eq!(hours, vec![(12, 0)], "it stays switched on, so there is nothing to press again: {on:?}");
        assert_eq!(off.len(), 1, "no tidy-up press after a cut-out; switched off once at the end: {off:?}");
        assert!(off[0] >= at(18, 20), "{off:?}");
        assert!(home.presses.iter().all(|(_, intent, buttons)| buttons == &vec![Button::W800] && matches!(intent, GeyserIntent::On(800.0) | GeyserIntent::Off)));
        assert!(home.memory.geyser_heated_at.is_none(), "a run's thermostat cut-out leaves the next start to top it up");
        assert!(home.memory.geyser.night_for.is_none(), "no night heating after a rainy day");
    }

    #[test]
    fn a_run_still_heating_at_the_next_start_time_is_one_run_with_no_press_in_between() {
        let mut home = Home::rainy().cut((15, 30), (16, 30));
        home.run((9, 0), (15, 28));
        assert_eq!(home.on_presses().len(), 1, "{:?}", home.presses);
        assert!(home.off_presses().is_empty(), "no off and on at 3 PM: {:?}", home.presses);
        assert!(home.on.0);
        assert!(home.memory.geyser.bursts[1].closed, "3 PM belongs to the run already going");
        home.run((15, 30), (17, 10));
        assert!(home.off_presses().is_empty(), "no tidy-up press after the cut-out: {:?}", home.presses);
        assert_eq!(home.on_presses().len(), 1, "it is still switched on, so 5 PM presses nothing: {:?}", home.presses);
        assert_eq!(home.memory.geyser.burst_run, Some(2), "the 5 PM start owns the reheat");
    }

    #[test]
    fn a_grid_outage_pauses_the_run_and_it_resumes_whenever_the_grid_is_back_before_the_cut_out() {
        let mut home = Home::rainy().cut((16, 0), (17, 30));
        home.run((9, 0), (12, 20));
        assert!(home.on.0, "heating");
        home.grid = false;
        home.run((12, 22), (14, 28));
        assert!(!home.on.0, "paused when the grid went");
        let paused = home.tick(at(14, 30), None);
        assert!(paused.status.geyser.row.note.as_deref().unwrap().contains("load-shedding"), "{:?}", paused.status.geyser.row.note);
        assert_eq!(home.on_presses().len(), 1, "no new start while the grid is off");
        home.grid = true;
        home.run((14, 32), (15, 58));
        assert_eq!(home.on_presses().len(), 2, "resumed long after the old one-hour window: {:?}", home.presses);
        assert!(home.on_presses()[1] < at(14, 40));
        assert!(home.on.0, "still heating through the 3 PM start: one run");
        assert!(home.memory.geyser.bursts[1].closed);
        home.run((16, 0), (16, 30));
        assert_eq!(home.off_presses().len(), 1, "only the outage pause; the thermostat cut-out gets no press: {:?}", home.presses);
        assert!(home.memory.elements.hot);
    }

    #[test]
    fn a_run_still_going_at_nine_in_the_evening_is_stopped_by_the_backstop_and_stays_off() {
        let mut home = Home::rainy();
        home.sunset = Some(at(17, 1));
        home.run((9, 0), (20, 58));
        assert_eq!(home.on_presses().len(), 1, "{:?}", home.presses);
        assert!(home.on.0, "carried on past sunset");
        home.run((21, 0), (21, 12));
        assert!(!home.on.0, "off at 9 PM when the house moves to the battery");
        assert_eq!(home.off_presses().len(), 1);
        assert!(home.off_presses()[0] >= at(21, 0) && home.off_presses()[0] < at(21, 6), "{:?}", home.presses);
        home.run((21, 14), (22, 30));
        assert_eq!(home.presses.len(), 2, "nothing more is pressed: {:?}", home.presses);
        assert!(home.memory.geyser.burst_run.is_none());
    }

    #[test]
    fn the_noon_run_still_going_at_sunset_carries_on_under_the_same_limit() {
        let mut home = Home::rainy().cut((19, 20), (20, 30));
        home.sunset = Some(at(17, 1));
        home.run((9, 0), (19, 18));
        assert!(home.on.0 && home.on_presses().len() == 1, "{:?}", home.presses);
        home.run((19, 20), (19, 40));
        assert!(home.off_presses().is_empty(), "no tidy-up press: {:?}", home.presses);
        home.run((19, 42), (20, 10));
        assert_eq!(home.off_presses().len(), 1, "switched off half an hour after the thermostat cut it out: {:?}", home.presses);
    }

    #[test]
    fn a_manual_press_that_fails_after_its_retries_leaves_the_days_next_run_going() {
        let mut home = Home::rainy().cut((13, 30), (14, 0)).cut((15, 30), (16, 0));
        home.run((9, 0), (10, 58));
        let load = home.load(at(11, 0));
        let mut input = day_at(at(11, 0), home.soc, 150.0, load, home.sky, home.config);
        input.grid_on = Some(true);
        input.geyser_request = Some(GeyserRequest::Switch(GeyserIntent::On(800.0)));
        let result = step(&mut home.memory, &input);
        let command = result.geyser_command.expect("the panel press goes out");
        home.memory.geyser_sent(&command, at(11, 0), Sent::Failed);
        assert_eq!(home.memory.geyser.failed_on, None, "a failed manual press must not stop the automation");
        let mut now = at(11, 2);
        while now <= at(17, 2) {
            home.tick(now, None);
            now += Duration::minutes(2);
        }
        let last_on = home.on_presses().into_iter().last().expect("a run still starts");
        assert_eq!((last_on.hour(), last_on.minute() / 5), (12, 0), "{:?}", home.presses);
        assert_eq!(home.memory.geyser.burst_run, Some(2), "the later starts still own it");
    }

    #[test]
    fn runs_ask_nothing_raise_no_system_notification_and_a_cut_out_is_not_an_error() {
        let mut home = Home::rainy().cut((12, 50), (14, 0));
        let mut now = at(9, 0);
        while now <= at(13, 30) {
            let result = home.tick(now, None);
            assert!(result.asks.is_empty());
            assert!(result.notify.iter().all(|notice| notice.importance == Importance::Info), "{:?}", result.notify);
            assert!(result.status.geyser.check.as_ref().is_none_or(|check| check.state != CheckState::NotConfirmed), "{:?}", result.status.geyser.check);
            now += Duration::minutes(2);
        }
        assert_eq!(home.memory.geyser.failed_on, None);
        assert!(home.off_presses().is_empty(), "no tidy-up press after the cut-out");
        assert!(home.memory.elements.hot);
    }

    #[test]
    fn the_row_says_the_plan_and_the_next_start_then_that_it_runs_until_the_thermostat() {
        let mut home = Home::rainy().cut((12, 40), (14, 0));
        dull(&mut home.memory, at(10, 0));
        home.memory.geyser_delivered_wh = 3000.0;
        let early = home.tick(at(10, 0), None);
        assert_eq!(
            early.status.geyser.row.note.as_deref(),
            Some("Rainy day: heating on the grid from 12, 3 and 5 PM until the thermostat cuts out. Next: 12:00 PM.")
        );
        home.run((10, 2), (12, 10));
        let heating = home.tick(at(12, 12), None);
        assert_eq!(heating.status.geyser.row.phase, LoadPhase::Running);
        assert_eq!(heating.status.geyser.row.note.as_deref(), Some("Rainy day: heating on the grid until the thermostat cuts out."));
        home.run((12, 14), (12, 50));
        let between = home.tick(at(12, 52), None);
        assert_eq!(
            between.status.geyser.row.note.as_deref(),
            Some("Rainy day: heating on the grid from 12, 3 and 5 PM until the thermostat cuts out. Next: 3:00 PM.")
        );
    }

    #[test]
    fn no_burst_starts_with_the_grid_off_and_one_that_missed_its_window_is_dropped() {
        let mut home = Home::rainy();
        home.grid = false;
        home.run((11, 0), (12, 30));
        assert!(home.on_presses().is_empty());
        home.grid = true;
        home.run((12, 32), (13, 30));
        assert_eq!(home.on_presses().len(), 1, "the grid is back inside the window");

        let mut late = Home::rainy();
        late.grid = false;
        late.run((11, 0), (13, 10));
        late.grid = true;
        late.run((13, 12), (14, 50));
        assert!(late.on_presses().is_empty(), "the noon burst's window closed at 1 PM: {:?}", late.presses);
        late.run((14, 52), (15, 10));
        assert_eq!(late.on_presses().len(), 1, "the 3 PM burst still goes");
    }

    #[test]
    fn not_today_and_hot_enough_cancel_the_rest_of_the_days_bursts() {
        let mut skipped = Home::rainy();
        skipped.run((9, 0), (12, 10));
        assert!(skipped.on.0);
        skipped.skip = true;
        skipped.run((12, 12), (18, 0));
        assert_eq!(skipped.on_presses().len(), 1, "only the burst already running: {:?}", skipped.presses);
        assert!(!skipped.on.0, "Not today switches the running burst off");

        let mut early = Home::rainy();
        early.skip = true;
        early.run((9, 0), (18, 0));
        assert!(early.presses.is_empty());

        let mut hot = Home::rainy();
        hot.run((9, 0), (12, 40));
        assert_eq!(hot.on_presses().len(), 1);
        hot.done = true;
        hot.run((12, 42), (18, 0));
        assert_eq!(hot.on_presses().len(), 1, "Hot enough cancels the later bursts: {:?}", hot.presses);
    }

    #[test]
    fn a_sunny_afternoon_hands_the_geyser_to_the_sun_rule() {
        let mut home = Home::rainy();
        home.run((9, 0), (14, 0));
        assert_eq!(home.on_presses().len(), 1);
        home.sky = leak(sunny(900.0));
        let mut now = at(14, 2);
        let mut sunny_starts = Vec::new();
        while now <= at(14, 40) {
            let mut input = day_at(now, 100.0, 1800.0, home.load(now), home.sky, home.config);
            input.grid_on = Some(true);
            let result = step(&mut home.memory, &input);
            if let Some(command) = result.geyser_command {
                for button in &command.buttons {
                    if *button == Button::W800 {
                        home.on.0 = !home.on.0;
                    }
                }
                home.memory.geyser_sent(&command, now, Sent::Pressed);
                sunny_starts.push((now, command.intent));
            }
            now += Duration::minutes(2);
        }
        assert!(sunny_starts.iter().any(|(_, intent)| *intent == GeyserIntent::On(1200.0)), "{sunny_starts:?}");
        assert!(home.memory.geyser.burst_run.is_none(), "the run belongs to the sun rule now");
    }

    fn press_800(home: &mut Home, now: NaiveDateTime) {
        let request = Some(GeyserRequest::Toggle(Button::W800));
        let result = home.tick(now, request);
        assert!(result.geyser_command.is_some(), "{:?}", result.notify);
    }

    #[test]
    fn a_hand_switched_element_by_day_keeps_heating_past_30_minutes_until_the_thermostat_cuts_out() {
        let mut home = Home::rainy().cut((11, 50), (12, 20));
        home.soc = 85.0;
        home.battery_w = Some(-900.0);
        home.run((10, 0), (10, 58));
        press_800(&mut home, at(11, 0));
        let mut now = at(11, 2);
        while now <= at(11, 48) {
            let result = home.tick(now, None);
            assert!(result.geyser_command.is_none(), "{now}: {:?}", result.status.geyser.row.note);
            assert_eq!(result.status.geyser.row.note.as_deref(), Some("On by hand until the water is hot."), "{now}");
            now += Duration::minutes(2);
        }
        assert!(home.off_presses().is_empty() && home.on.0, "{:?}", home.presses);
        home.run((11, 50), (12, 20));
        assert!(home.off_presses().is_empty(), "no tidy-up press after the thermostat: {:?}", home.presses);
        assert!(home.memory.elements.selected == Some((true, false)), "{:?}", home.memory.elements.selected);
        assert_eq!(home.presses.len(), 1, "{:?}", home.presses);
    }

    #[test]
    fn a_hand_switched_element_survives_a_grid_cut_above_the_day_floor_but_not_below_it() {
        let mut above = Home::rainy();
        above.soc = 90.0;
        press_800(&mut above, at(11, 0));
        above.run((11, 2), (11, 8));
        above.grid = false;
        above.run((11, 10), (11, 20));
        assert!(above.on.0, "the battery is above the day floor: left on");

        let mut below = Home::rainy();
        below.soc = 70.0;
        press_800(&mut below, at(11, 0));
        below.run((11, 2), (11, 8));
        below.grid = false;
        below.run((11, 10), (11, 16));
        assert!(!below.on.0, "grid off with the battery below the day floor: switched off");
    }

    #[test]
    fn a_hand_run_that_is_still_heating_at_a_start_time_absorbs_it_and_one_that_was_cut_before_it_does_not() {
        let mut through = Home::rainy().cut((12, 40), (14, 0));
        press_800(&mut through, at(11, 10));
        through.run((11, 12), (12, 38));
        assert_eq!(through.on_presses().len(), 1, "no press at noon: the hand run is still heating: {:?}", through.presses);
        through.run((12, 40), (15, 10));
        assert!(through.off_presses().is_empty(), "{:?}", through.presses);
        assert_eq!(through.on_presses().len(), 1, "still switched on, so 3 PM presses nothing: {:?}", through.presses);
        assert_eq!(through.memory.geyser.burst_run, Some(1), "3 PM owns the reheat");

        let mut cut = Home::rainy().cut((11, 40), (13, 0));
        press_800(&mut cut, at(11, 10));
        cut.run((11, 12), (12, 20));
        assert_eq!(cut.on_presses().len(), 1, "it is still switched on after the cut-out: {:?}", cut.presses);
        assert!(!cut.memory.geyser.bursts[0].closed, "the noon start isn't taken by the hand run");
    }

    #[test]
    fn a_remote_press_heard_by_the_esp32_by_day_runs_until_the_thermostat_too() {
        let mut home = Home::rainy();
        home.run((10, 0), (10, 58));
        home.on.0 = true;
        let mut now = at(11, 0);
        while now <= at(11, 58) {
            let mut input = day_at(now, 70.0, 150.0, home.load(now), home.sky, home.config);
            input.geyser_heard_at = Some(at(10, 59));
            input.geyser_heard_button = Some(Button::W800);
            input.battery_w = Some(-900.0);
            let result = step(&mut home.memory, &input);
            assert!(result.geyser_command.is_none(), "{now}: {:?}", result.status.geyser.row.note);
            now += Duration::minutes(2);
        }
        assert!(home.memory.holds.iter().all(|hold| hold.day), "{:?}", home.memory.holds);
        assert!(home.on.0);
    }

    fn restart(home: &mut Home, saved_at: NaiveDateTime, back_at: NaiveDateTime) {
        let day = serde_json::to_string(&home.memory.saved_day(saved_at).unwrap()).unwrap();
        let mut memory = running_app();
        memory.restore(home.memory.saved(saved_at), back_at);
        assert!(memory.restore_day(serde_json::from_str(&day).unwrap(), back_at));
        home.memory = memory;
    }

    fn next_note(home: &mut Home, now: NaiveDateTime) -> String {
        home.tick(now, None).status.geyser.row.note.unwrap_or_default()
    }

    #[test]
    fn a_restart_during_a_hand_run_keeps_it_running_to_the_thermostat() {
        let mut home = Home::rainy().cut((15, 20), (16, 0));
        home.run((13, 0), (14, 2));
        press_800(&mut home, at(14, 4));
        home.run((14, 6), (14, 50));
        assert_eq!(next_note(&mut home, at(14, 52)), "On by hand until the water is hot.");
        restart(&mut home, at(14, 52), at(14, 58));
        assert_eq!(next_note(&mut home, at(14, 58)), "On by hand until the water is hot.");
        home.run((15, 0), (15, 18));
        assert_eq!(home.on_presses().len(), 1, "only the hand run; nothing at 3 PM: {:?}", home.presses);
        assert!(home.off_presses().is_empty() && home.on.0);
    }

    #[test]
    fn a_restart_mid_run_keeps_the_heated_minutes_and_the_run_goes_on_with_no_second_start() {
        let mut home = Home::rainy().cut((13, 30), (14, 30));
        home.run((9, 0), (12, 20));
        assert!(home.on.0);
        let before = heated_minutes(&home.memory.geyser.bursts[0]);
        assert!(before >= 15, "{before}");
        restart(&mut home, at(12, 20), at(12, 22));
        assert_eq!(heated_minutes(&home.memory.geyser.bursts[0]), before);
        assert_eq!(home.memory.geyser.burst_run, Some(0));
        home.run((12, 22), (13, 28));
        assert_eq!(home.on_presses().len(), 1, "no second start, no stop at 30 minutes: {:?}", home.presses);
        assert!(home.off_presses().is_empty());
        home.run((13, 30), (13, 50));
        assert!(home.off_presses().is_empty());
        assert!(home.memory.elements.hot && home.memory.geyser.burst_run.is_none());
    }

    #[test]
    fn a_saved_day_with_half_done_30_minute_bursts_and_holds_without_the_day_flag_loads_and_finishes_as_a_run() {
        let mut home = Home::rainy();
        home.run((9, 0), (12, 20));
        let mut value = serde_json::to_value(home.memory.saved_day(at(12, 20)).unwrap()).unwrap();
        let geyser = value.get_mut("geyser").unwrap().as_object_mut().unwrap();
        geyser.insert("bursts".into(), serde_json::json!([{ "heated_s": 900.0, "closed": false }, { "heated_s": 0.0, "closed": false }, { "heated_s": 0.0, "closed": false }]));
        geyser.insert("burst_run".into(), serde_json::json!(0));
        value.as_object_mut().unwrap().insert(
            "holds".into(),
            serde_json::json!([{ "button": "800", "since": "2026-11-03T12:00:00", "heated_s": 1000.0 }]),
        );
        let saved: SavedDay = serde_json::from_value(value).unwrap();
        let mut memory = running_app();
        assert!(memory.restore_day(saved, at(12, 22)));
        assert!(memory.holds.iter().all(|hold| !hold.day), "an old hold keeps the rule it was made under");
        home.memory = memory;
        home.memory.holds.clear();
        home.run((12, 22), (14, 0));
        assert_eq!(home.off_presses().len(), 0, "{:?}", home.presses);
        assert!(home.on.0, "the half-done burst is a run now and heats on");
    }

    #[test]
    fn a_day_hold_survives_a_restart_and_still_runs_until_the_thermostat() {
        let mut home = Home::rainy().cut((11, 40), (11, 55));
        home.run((10, 0), (10, 58));
        press_800(&mut home, at(11, 0));
        home.run((11, 2), (11, 14));
        let held = home.memory.holds.clone();
        assert_eq!(held.len(), 1);
        assert!(held[0].day);
        restart(&mut home, at(11, 14), at(11, 16));
        assert_eq!(home.memory.holds, held);
        home.run((11, 16), (11, 38));
        assert!(home.off_presses().is_empty());
        home.run((11, 40), (11, 56));
        assert!(home.off_presses().is_empty(), "no tidy-up press after the cut-out: {:?}", home.presses);
        assert!(home.memory.holds.is_empty() && home.memory.elements.hot);
    }

    #[test]
    fn a_saved_day_without_the_burst_fields_still_loads() {
        let mut home = Home::rainy();
        home.memory.new_day(at(12, 0).date());
        let mut value = serde_json::to_value(home.memory.saved_day(at(12, 0)).unwrap()).unwrap();
        value.as_object_mut().unwrap().remove("holds");
        let geyser = value.get_mut("geyser").unwrap().as_object_mut().unwrap();
        for key in ["bursts", "burst_run", "burst_day"] {
            geyser.remove(key);
        }
        let saved: SavedDay = serde_json::from_value(value).unwrap();
        let mut memory = running_app();
        assert!(memory.restore_day(saved, at(12, 5)));
        assert!(memory.holds.is_empty());
        assert!(memory.geyser.bursts.iter().all(|slot| !slot.closed && slot.heated_s == 0.0));
    }

    #[test]
    fn the_next_day_starts_with_every_burst_open() {
        let mut home = Home::rainy();
        home.run((13, 0), (14, 2));
        press_800(&mut home, at(14, 4));
        home.run((14, 6), (14, 50));
        let day = serde_json::to_string(&home.memory.saved_day(at(14, 52)).unwrap()).unwrap();
        let tomorrow = at(9, 0) + Duration::days(1);
        let mut memory = running_app();
        memory.restore_day(serde_json::from_str(&day).unwrap(), tomorrow);
        memory.new_day(tomorrow.date());
        assert!(memory.geyser.bursts.iter().all(|slot| !slot.closed && slot.heated_s == 0.0));
        assert!(memory.holds.is_empty() && memory.geyser.burst_run.is_none() && !memory.geyser.burst_day);
    }

    #[test]
    fn a_run_starts_after_sunset_when_the_grid_returns_inside_its_window_and_stops_at_the_cut_out() {
        let mut home = Home::rainy().cut((12, 40), (17, 5)).cut((17, 40), (19, 0));
        home.sunset = Some(at(17, 1));
        home.run((9, 0), (14, 48));
        assert!(!home.memory.geyser.bursts[2].closed);
        home.grid = false;
        home.run((14, 50), (17, 4));
        assert_eq!(home.on_presses().len(), 1, "the noon run was cut out and the 3 PM start found the grid off: {:?}", home.presses);
        assert!(next_note(&mut home, at(17, 4)).contains("load-shedding"));
        home.grid = true;
        home.run((17, 6), (17, 36));
        let on = home.on_presses();
        assert_eq!(on.len(), 2, "{:?}", home.presses);
        assert!(on[1] >= at(17, 6) && on[1] < at(17, 10), "{}", on[1]);
        assert!(home.on.0, "heating past the old 30 minutes");
        home.run((17, 38), (17, 56));
        assert!(home.on.0 && home.memory.elements.hot, "no tidy-up press after the cut-out: {:?}", home.presses);
        home.run((17, 58), (18, 16));
        assert!(!home.on.0, "off half an hour after the thermostat cut out: {:?}", home.presses);
    }

    fn clock(hour: u32, minute: u32, second: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 11, 3).unwrap().and_hms_opt(hour, minute, second).unwrap()
    }

    struct Replay {
        memory: LoadsMemory,
        config: &'static AutomationConfig,
        sky: &'static Forecast,
        commands: Vec<(NaiveDateTime, GeyserCommand)>,
        pressing: bool,
    }

    impl Replay {
        fn at_800(since: NaiveDateTime) -> Replay {
            let mut memory = sunny_app(since);
            memory.detector.running.insert(LoadKind::Geyser, Running { watts: 800.0, since });
            memory.elements.set((true, false), since, "the load shows it drawing 800 W".into());
            Replay { memory, config: leak(rules_config()), sky: leak(sunny(800.0)), commands: Vec::new(), pressing: true }
        }

        fn tick(&mut self, now: NaiveDateTime, load: f64, request: Option<GeyserRequest>) -> LoadsStep {
            self.tick_with(now, load, request, |_| {})
        }

        fn tick_with(&mut self, now: NaiveDateTime, load: f64, request: Option<GeyserRequest>, adjust: impl Fn(&mut LoadsInput)) -> LoadsStep {
            let mut input = day_at(now, 100.0, 3000.0, load, self.sky, self.config);
            input.battery_w = Some(0.0);
            input.geyser_request = request;
            adjust(&mut input);
            let result = step(&mut self.memory, &input);
            if let Some(command) = &result.geyser_command {
                self.commands.push((now, command.clone()));
                if self.pressing {
                    self.memory.geyser_sent(command, now, Sent::Pressed);
                }
            }
            result
        }

        fn run(&mut self, readings: &[(u32, u32, u32, f64)]) {
            for (hour, minute, second, load) in readings {
                self.tick(clock(*hour, *minute, *second), *load, None);
            }
        }

        fn running(&self) -> Option<f64> {
            self.memory.detector.running(LoadKind::Geyser).map(|running| running.watts)
        }

        fn check(&self) -> Option<CheckState> {
            self.memory.geyser.check.as_ref().map(|check| check.state)
        }

        fn presses_after(&self, from: NaiveDateTime) -> Vec<&(NaiveDateTime, GeyserCommand)> {
            self.commands.iter().filter(|(at, _)| *at > from).collect()
        }
    }

    const DEC16_A_AFTER_PRESS: [(u32, u32, u32, f64); 17] = [
        (13, 13, 48, 3312.0),
        (13, 16, 6, 3311.0),
        (13, 18, 11, 3272.0),
        (13, 20, 16, 1625.0),
        (13, 22, 19, 3186.0),
        (13, 24, 19, 3133.0),
        (13, 25, 24, 3103.0),
        (13, 27, 26, 3168.0),
        (13, 29, 30, 1609.0),
        (13, 31, 33, 1629.0),
        (13, 33, 39, 1622.0),
        (13, 35, 28, 1442.0),
        (13, 37, 33, 1444.0),
        (13, 39, 37, 1615.0),
        (13, 41, 42, 1613.0),
        (13, 43, 46, 1675.0),
        (13, 45, 17, 1661.0),
    ];

    fn replay_a_until_the_press() -> Replay {
        let mut replay = Replay::at_800(clock(12, 2, 0));
        replay.pressing = false;
        replay.run(&[(13, 5, 28, 1150.0), (13, 7, 32, 2816.0), (13, 9, 37, 2795.0)]);
        replay.pressing = true;
        let at_press = replay.tick(clock(13, 11, 41), 1216.0, None);
        assert_eq!(
            at_press.geyser_command,
            Some(GeyserCommand { intent: GeyserIntent::On(1200.0), buttons: vec![Button::W1200, Button::W800] }),
            "the app goes from 800 W to 1200 W by pressing both buttons"
        );
        replay
    }

    #[test]
    fn a_hotplate_beside_the_press_no_longer_leaves_the_check_open_or_the_level_wrong() {
        let mut replay = replay_a_until_the_press();
        let pressed_at = clock(13, 11, 41);
        replay.tick(clock(13, 13, 48), 3312.0, None);
        assert!(replay.memory.geyser.pending.is_none());
        assert_eq!(replay.check(), Some(CheckState::NotConfirmed), "the urgent path may not drop the press and leave the check open");
        assert!(replay.memory.elements.unsure);
        assert!(replay.memory.geyser.unknown);
        for (hour, minute, second, load) in &DEC16_A_AFTER_PRESS[1..] {
            let result = replay.tick(clock(*hour, *minute, *second), *load, None);
            if (*hour, *minute) < (13, 29) {
                assert_ne!(replay.check(), Some(CheckState::Checking));
                assert_eq!(replay.running(), Some(800.0), "{hour}:{minute} the swings don't move the belief");
            }
            assert!(result.geyser_command.is_none(), "{hour}:{minute} no press on a guess");
        }
        assert!(replay.presses_after(pressed_at).is_empty(), "{:?}", replay.presses_after(pressed_at));
        assert_eq!(replay.running(), Some(1200.0), "the hotplate cycling off shows the 400 W step");
        assert_eq!(replay.memory.elements.selected, Some((false, true)));
        assert!(!replay.memory.elements.unsure && !replay.memory.geyser.unknown);
        assert_eq!(replay.check(), Some(CheckState::Confirmed));

        let tap = replay.tick(clock(13, 45, 31), 1661.0, Some(GeyserRequest::Toggle(Button::W800)));
        assert_eq!(tap.geyser_command, Some(GeyserCommand { intent: GeyserIntent::On(2000.0), buttons: vec![Button::W800] }), "800 W goes on beside the 1200 W");
        assert!(tap.notify.iter().any(|notice| notice.body.contains("switching that element on")), "{:?}", tap.notify);
        replay.run(&[(13, 45, 39, 1680.0), (13, 46, 45, 2619.0), (13, 48, 56, 2574.0), (13, 51, 0, 2500.0)]);
        assert_eq!(replay.running(), Some(2000.0));
        assert_eq!(replay.check(), Some(CheckState::Confirmed));
    }

    #[test]
    fn another_load_coming_on_is_not_taken_as_the_geyser_changing_level() {
        let mut replay = Replay::at_800(clock(12, 2, 0));
        replay.run(&[(14, 31, 57, 1008.0)]);
        let press = replay.tick(clock(14, 33, 11), 1012.0, Some(GeyserRequest::Toggle(Button::W1200))).geyser_command.unwrap();
        assert_eq!(press.buttons, vec![Button::W1200]);
        let back = replay.tick(clock(14, 33, 42), 2399.0, Some(GeyserRequest::Switch(GeyserIntent::On(800.0)))).geyser_command.unwrap();
        assert_eq!(back, GeyserCommand { intent: GeyserIntent::On(800.0), buttons: vec![Button::W1200] });
        replay.run(&[(14, 36, 8, 1173.0), (14, 38, 12, 1170.0), (14, 40, 15, 1178.0), (14, 41, 44, 1171.0)]);
        assert_eq!(replay.running(), Some(800.0));
        assert_eq!(replay.check(), Some(CheckState::Confirmed));
        let before = replay.commands.len();
        for (hour, minute, second, load) in [(14, 43, 37, 1592.0), (14, 43, 47, 1592.0), (14, 45, 50, 1600.0)] {
            let result = replay.tick(clock(hour, minute, second), load, None);
            assert_eq!(replay.running(), Some(800.0), "{minute}:{second} +421 W is some other load");
            assert_eq!(replay.memory.elements.selected, Some((true, false)));
            assert!(result.geyser_command.is_none());
        }
        assert_eq!(replay.commands.len(), before, "no press on a step nobody asked for");
    }

    #[test]
    fn an_unexplained_step_after_a_confirmed_press_is_left_alone_but_the_remote_and_the_thermostat_still_count() {
        let mut quiet = Replay::at_800(clock(11, 0, 0));
        quiet.run(&[(11, 2, 0, 1100.0), (11, 4, 0, 1100.0), (11, 6, 0, 1520.0)]);
        assert_eq!(quiet.running(), Some(800.0));
        quiet.run(&[(11, 8, 0, 1110.0), (11, 10, 0, 1090.0), (11, 12, 0, 300.0)]);
        assert_eq!(quiet.running(), None, "the load falling by the running level is its thermostat");

        let mut heard = Replay::at_800(clock(11, 0, 0));
        heard.run(&[(11, 2, 0, 1100.0)]);
        heard.tick_with(clock(11, 4, 0), 1500.0, None, |input| {
            input.geyser_heard_at = Some(clock(11, 3, 0));
            input.geyser_heard_button = Some(Button::W1200);
        });
        assert_eq!(heard.running(), Some(1200.0), "the family's remote was heard: the step is read as before");
    }

    #[test]
    fn a_press_judged_on_the_change_confirms_on_the_first_clean_reading_as_before() {
        let mut replay = Replay::at_800(clock(11, 0, 0));
        replay.run(&[(11, 1, 0, 1100.0), (11, 2, 0, 1100.0)]);
        let press = GeyserCommand { intent: GeyserIntent::On(1200.0), buttons: vec![Button::W1200, Button::W800] };
        replay.memory.geyser_sent(&press, clock(11, 2, 0), Sent::Pressed);
        replay.tick(clock(11, 3, 0), 1100.0, None);
        assert_eq!(replay.check(), Some(CheckState::Checking), "inside the settling time");
        let first = replay.tick(clock(11, 4, 0), 1500.0, None);
        assert_eq!(replay.check(), Some(CheckState::Confirmed));
        assert_eq!(replay.running(), Some(1200.0));
        assert!(first.notify.iter().any(|notice| notice.body.starts_with("Confirmed: the geyser is on at 1200 W")), "{:?}", first.notify);
        assert!(first.geyser_command.is_none());

        let mut off = Replay::at_800(clock(11, 0, 0));
        off.run(&[(11, 1, 0, 1100.0), (11, 2, 0, 1100.0)]);
        off.memory.geyser_sent(&GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] }, clock(11, 2, 0), Sent::Pressed);
        off.tick(clock(11, 4, 0), 300.0, None);
        assert_eq!(off.check(), Some(CheckState::Confirmed));
        assert_eq!(off.running(), None);
    }

    #[test]
    fn a_belief_that_was_wrong_is_corrected_from_the_sign_of_the_change() {
        let config = rules_config();
        let base = PressJudge {
            sent_at: clock(11, 0, 0),
            before_w: 1100.0,
            believed_w: Some(800.0),
            pressed: (true, false),
            intent: GeyserIntent::Off,
            blind: false,
            calm: true,
            readings: Vec::new(),
            late: false,
            moved: false,
        };
        let with = |before_w: f64, readings: &[f64], calm: bool| PressJudge { before_w, calm, readings: readings.to_vec(), ..base.clone() };

        let right = judge_outcome(&with(1100.0, &[300.0], true), &config).expect("the load fell by the 800 W element: it was on");
        assert_eq!((right.prior, right.after), ((true, false), (false, false)));

        assert!(judge_outcome(&with(1100.0, &[1900.0], true), &config).is_none(), "a lone rise could be another load: the belief stands for now");
        let wrong = judge_outcome(&with(1100.0, &[1900.0, 1905.0], true), &config).expect("two clean rises: it was off and is on now");
        assert_eq!((wrong.prior, wrong.after), ((false, false), (true, false)));
        assert!(judge_outcome(&with(1100.0, &[1900.0, 1905.0], false), &config).is_none(), "a load that was moving before the press doesn't overturn the belief");
        assert!(judge_outcome(&with(1100.0, &[1900.0, 1905.0, 1100.0], true), &config).is_none(), "a reading that doesn't agree stops it");

        let impossible = judge_outcome(&with(300.0, &[1100.0], false), &config).expect("nothing could have been drawing 800 W at 300 W");
        assert_eq!((impossible.prior, impossible.after), ((false, false), (true, false)));

        let both = PressJudge { pressed: (true, true), believed_w: Some(800.0), ..with(1216.0, &[3300.0], true) };
        assert!(judge_outcome(&both, &config).is_none(), "+2084 W would mean both elements came on from off, which the belief and the first reading can't tell from a 1650 W hotplate");
        let both = PressJudge { pressed: (true, true), believed_w: Some(800.0), ..with(1216.0, &[1625.0], true) };
        let up = judge_outcome(&both, &config).expect("+409 W is 800 W off and 1200 W on");
        assert_eq!((up.prior, up.after), ((true, false), (false, true)));
    }

    #[test]
    fn a_press_the_load_never_explains_ends_unconfirmed_and_the_level_is_unknown() {
        let mut replay = Replay::at_800(clock(11, 0, 0));
        replay.run(&[(11, 1, 0, 1100.0), (11, 2, 0, 1100.0)]);
        replay.memory.geyser_sent(&GeyserCommand { intent: GeyserIntent::Off, buttons: vec![Button::W800] }, clock(11, 2, 0), Sent::Pressed);
        let mut last = None;
        for (minute, load) in [(4, 1450.0), (6, 1500.0), (8, 1400.0), (10, 1480.0)] {
            last = Some(replay.tick(clock(11, minute, 0), load, None));
            assert_eq!(replay.check(), Some(CheckState::Checking), "11:{minute:02} still inside the ten minutes");
            assert!(last.as_ref().unwrap().geyser_command.is_none(), "a press that went in another direction isn't repeated on a guess");
        }
        assert!(replay.memory.geyser.pending.is_some());
        let ended = replay.tick(clock(11, 12, 30), 1460.0, None);
        assert_eq!(replay.check(), Some(CheckState::NotConfirmed));
        assert!(replay.memory.geyser.pending.is_none());
        assert!(replay.memory.elements.unsure && replay.memory.geyser.unknown);
        assert!(ended.notify.iter().any(|notice| notice.body.contains("doesn't know which of the geyser's elements are on")), "{:?}", ended.notify);
        assert!(ended.status.geyser.elements.as_ref().is_some_and(|elements| elements.unsure));
        drop(last);
    }

    #[test]
    fn while_the_level_is_unknown_nothing_is_pressed_automatically() {
        let (config, sky) = (leak(rules_config()), leak(sunny(800.0)));
        let ready = |unknown: bool| {
            let mut memory = sunny_app(at(11, 0));
            memory.geyser.unknown = unknown;
            let mut last = None;
            for minute in [0, 2, 4, 6] {
                last = Some(step(&mut memory, &day_at(at(11, minute), 100.0, 400.0, 300.0 + f64::from(minute), sky, config)));
            }
            (last.unwrap(), memory)
        };
        let (known, _) = ready(false);
        assert!(known.geyser_command.is_some(), "this is a morning the app switches the geyser on");
        let (unsure, memory) = ready(true);
        assert!(unsure.geyser_command.is_none());
        assert!(memory.geyser.unknown);
    }

    #[test]
    fn an_overloaded_house_with_the_level_unknown_alerts_the_family_instead_of_toggling() {
        let mut replay = Replay::at_800(clock(11, 0, 0));
        replay.run(&[(11, 1, 0, 1100.0)]);
        replay.memory.geyser.unknown = true;
        let first = replay.tick(clock(11, 3, 0), 3400.0, None);
        assert!(first.geyser_command.is_none());
        assert!(first.notify.iter().any(|notice| notice.importance == Importance::Alert && notice.body.contains("presses nothing")), "{:?}", first.notify);
        let again = replay.tick(clock(11, 5, 0), 3410.0, None);
        assert!(again.geyser_command.is_none());
        assert!(again.notify.iter().all(|notice| notice.importance != Importance::Alert), "the same alert isn't raised twice");
    }

    #[test]
    fn a_manual_press_while_the_level_is_unknown_says_nothing_about_on_or_off_and_the_load_settles_it() {
        for (before, after, state) in [(1100.0, 300.0, "off"), (300.0, 1100.0, "on at 800 W")] {
            let mut replay = Replay::at_800(clock(11, 0, 0));
            replay.run(&[(11, 1, 0, before), (11, 2, 0, before)]);
            replay.memory.geyser.unknown = true;
            replay.memory.elements.unsure = true;
            let tap = replay.tick(clock(11, 3, 0), before, Some(GeyserRequest::Toggle(Button::W800)));
            assert_eq!(tap.geyser_command.as_ref().map(|command| command.buttons.clone()), Some(vec![Button::W800]), "manual presses always go through");
            assert!(tap.notify.iter().any(|notice| notice.body == "Pressed 800 W; checking whether it went on or off."), "{:?}", tap.notify);
            assert!(tap.notify.iter().all(|notice| !notice.body.contains("switching that element")));
            let check = replay.memory.geyser.check.clone().unwrap();
            assert_eq!(check.action, "Pressed 800 W");
            assert_eq!(check.note, "Pressed 800 W; checking whether it went on or off.");
            assert!(replay.memory.geyser.pending.is_none());

            let settled = replay.tick(clock(11, 5, 30), after, None);
            assert_eq!(replay.check(), Some(CheckState::Confirmed));
            assert!(!replay.memory.geyser.unknown && !replay.memory.elements.unsure);
            assert_eq!(replay.memory.elements.selected, Some((after > before, false)));
            assert!(settled.notify.iter().any(|notice| notice.body.contains(state)), "{state}: {:?}", settled.notify);
            assert!(settled.geyser_command.is_none());
        }
    }

    mod auto_off_tests;
    mod belief_day_tests;
    mod day_run_tests;
    mod evidence_tests;
    mod flow_tests;
    mod press_check_tests;
    mod night_run_tests;
    mod topup_tests;
}
