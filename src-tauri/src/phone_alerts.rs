//! Alerts for the Android app. The phone's watch service asks for a check every
//! few minutes; each check reads the WatchPower inverters and returns the
//! events that just happened (solar starting, grid dropping, ...).

use std::collections::HashMap;
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::energy::watchpower::WatchPowerEnergy;
use crate::energy::EnergySummary;
use crate::inverter::local::LocalLink;
use crate::inverter::sources::{load_saved_login, without_hidden};
use crate::inverter::watchpower::{WatchPowerClient, WatchPowerDevice, WatchPowerReading};
use crate::notifications::step_rule;
use crate::storage::load_hidden_watchpower;

const SOLAR_ON_W: f64 = 50.0;
const SOLAR_OFF_W: f64 = 5.0;
const BATTERY_LOW_PERCENT: f64 = 20.0;
const BATTERY_LOW_CLEAR_PERCENT: f64 = 25.0;
const BATTERY_FULL_PERCENT: f64 = 100.0;
const BATTERY_FULL_CLEAR_PERCENT: f64 = 95.0;
const DISCHARGING_A: f64 = 0.5;
const OVERLOAD_PERCENT: f64 = 90.0;
const OVERLOAD_CLEAR_PERCENT: f64 = 80.0;
/// How far the load has to be above solar before it counts as draining.
const DRAIN_MARGIN_W: f64 = 150.0;

const STATUS_FAULT: i64 = 2;
const STATUS_WARNING: i64 = 4;

/// What one check knows about one inverter. `None` means "no data this time",
/// which leaves that rule as it was.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    /// False when WatchPower lists the inverter offline or its data is stale.
    pub online: Option<bool>,
    pub status: Option<i64>,
    /// What the inverter says is wrong, when the live link could tell.
    pub alert: Option<String>,
    pub pv_w: Option<f64>,
    pub load_w: Option<f64>,
    pub load_percent: Option<f64>,
    pub rated_power_w: Option<f64>,
    pub grid_on: Option<bool>,
    pub soc: Option<f64>,
    pub discharge_a: Option<f64>,
}

impl Facts {
    fn from_device(device: &WatchPowerDevice) -> Self {
        Facts { online: Some(device.online()), status: Some(device.status), ..Facts::default() }
    }

    fn from_reading(reading: &WatchPowerReading) -> Self {
        let status = Some(reading.device.status);
        if reading.stale || !reading.device.online() {
            return Facts { online: Some(false), status, ..Facts::default() };
        }
        Facts {
            online: Some(true),
            status,
            alert: reading.live_alert.clone(),
            pv_w: reading.pv_w,
            load_w: reading.load_w,
            load_percent: reading.load_percent,
            rated_power_w: reading.rated_power_w,
            grid_on: reading.grid_on,
            soc: reading.battery_soc.filter(|_| reading.battery_detected),
            discharge_a: reading.battery_discharge_a,
        }
    }

    fn load_share(&self) -> Option<f64> {
        self.load_percent.or_else(|| match (self.load_w, self.rated_power_w) {
            (Some(load), Some(rated)) if rated > 0.0 => Some(load / rated * 100.0),
            _ => None,
        })
    }

    fn running_on(&self) -> String {
        match (self.grid_on, self.soc) {
            (Some(true), _) => "Running on the grid.".into(),
            (_, Some(soc)) => format!("Running on battery ({soc:.0}%)."),
            _ => "Running on battery.".into(),
        }
    }
}

struct Rule {
    key: &'static str,
    /// Alerts in the same group replace each other on the phone ("Grid back"
    /// replaces "Grid off").
    group: &'static str,
    title: &'static str,
    fires: fn(&Facts) -> Option<bool>,
    clears: fn(&Facts) -> Option<bool>,
    body: fn(&Facts) -> String,
}

const RULES: &[Rule] = &[
    Rule {
        key: "solar_on",
        group: "solar",
        title: "Solar started",
        fires: |facts| facts.pv_w.map(|pv| pv >= SOLAR_ON_W),
        clears: |facts| facts.pv_w.map(|pv| pv <= SOLAR_OFF_W),
        body: |facts| format!("The panels are producing {:.0} W.", facts.pv_w.unwrap_or(0.0)),
    },
    Rule {
        key: "solar_off",
        group: "solar",
        title: "Solar stopped",
        fires: |facts| facts.pv_w.map(|pv| pv <= SOLAR_OFF_W),
        clears: |facts| facts.pv_w.map(|pv| pv >= SOLAR_ON_W),
        body: |facts| format!("The panels are producing nothing. {}", facts.running_on()),
    },
    Rule {
        key: "grid_off",
        group: "grid",
        title: "Grid off",
        fires: |facts| facts.grid_on.map(|on| !on),
        clears: |facts| facts.grid_on,
        body: |facts| match facts.soc {
            Some(soc) => format!("Grid power dropped. Running on solar and battery ({soc:.0}%)."),
            None => "Grid power dropped. Running on solar and battery.".into(),
        },
    },
    Rule {
        key: "grid_back",
        group: "grid",
        title: "Grid back",
        fires: |facts| facts.grid_on,
        clears: |facts| facts.grid_on.map(|on| !on),
        body: |_| "Grid power is back.".into(),
    },
    Rule {
        key: "battery_low",
        group: "battery",
        title: "Battery low",
        fires: |facts| match (facts.soc, facts.discharge_a) {
            (Some(soc), Some(amps)) => Some(soc <= BATTERY_LOW_PERCENT && amps >= DISCHARGING_A),
            _ => None,
        },
        clears: |facts| facts.soc.map(|soc| soc >= BATTERY_LOW_CLEAR_PERCENT),
        body: |facts| format!("Battery is down to {:.0}% and still discharging.", facts.soc.unwrap_or(0.0)),
    },
    Rule {
        key: "battery_full",
        group: "battery",
        title: "Battery full",
        fires: |facts| facts.soc.map(|soc| soc >= BATTERY_FULL_PERCENT),
        clears: |facts| facts.soc.map(|soc| soc <= BATTERY_FULL_CLEAR_PERCENT),
        body: |_| "The battery is fully charged.".into(),
    },
    Rule {
        key: "offline",
        group: "inverter",
        title: "Inverter offline",
        fires: |facts| facts.online.map(|online| !online),
        clears: |facts| facts.online,
        body: |_| "WatchPower has no fresh data from the inverter. Check its Wi-Fi datalogger.".into(),
    },
    Rule {
        key: "fault",
        group: "inverter",
        title: "Inverter fault",
        fires: |facts| facts.status.map(|status| status == STATUS_FAULT),
        clears: |facts| facts.status.map(|status| status != STATUS_FAULT),
        body: |facts| match &facts.alert {
            Some(alert) => format!("{alert}. Open Solar Hub for what to do."),
            None => "WatchPower reports a fault on the inverter.".into(),
        },
    },
    Rule {
        key: "warning",
        group: "inverter",
        title: "Inverter warning",
        fires: |facts| facts.status.map(|status| status == STATUS_WARNING),
        clears: |facts| facts.status.map(|status| status != STATUS_WARNING),
        body: |facts| match &facts.alert {
            Some(alert) => format!("{alert}. Open Solar Hub for details."),
            None => "WatchPower reports a warning on the inverter.".into(),
        },
    },
    Rule {
        key: "overload",
        group: "load",
        title: "Inverter overloaded",
        fires: |facts| facts.load_share().map(|share| share >= OVERLOAD_PERCENT),
        clears: |facts| facts.load_share().map(|share| share <= OVERLOAD_CLEAR_PERCENT),
        body: |facts| match facts.load_w {
            Some(load) => format!(
                "The house is drawing {load:.0} W, {:.0}% of what the inverter can give.",
                facts.load_share().unwrap_or(0.0)
            ),
            None => format!("The load is at {:.0}% of the inverter's limit.", facts.load_share().unwrap_or(0.0)),
        },
    },
    Rule {
        key: "daytime_drain",
        group: "drain",
        title: "Battery covering the load",
        fires: |facts| match (facts.grid_on, facts.pv_w, facts.load_w) {
            (Some(grid), Some(pv), Some(load)) => Some(!grid && pv >= SOLAR_ON_W && load > pv + DRAIN_MARGIN_W),
            _ => None,
        },
        clears: |facts| match (facts.grid_on, facts.pv_w, facts.load_w) {
            (Some(grid), Some(pv), Some(load)) => Some(grid || pv <= SOLAR_OFF_W || load <= pv),
            _ => None,
        },
        body: |facts| {
            format!(
                "The grid is off and the house uses {:.0} W but solar gives {:.0} W, so the battery makes up the rest.",
                facts.load_w.unwrap_or(0.0),
                facts.pv_w.unwrap_or(0.0)
            )
        },
    },
];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Alert {
    /// Alerts with the same tag replace each other on the phone.
    pub tag: String,
    pub title: String,
    pub body: String,
}

/// The rules' latches per inverter. The first check primes them, so starting
/// the watch doesn't announce the current state.
#[derive(Default)]
pub struct Watcher {
    latches: HashMap<(String, &'static str), Option<bool>>,
}

impl Watcher {
    /// `label` names the inverter in the title when there are several.
    pub fn observe(&mut self, sn: &str, label: Option<&str>, facts: &Facts) -> Vec<Alert> {
        let mut alerts = Vec::new();
        for rule in RULES {
            let latch = self.latches.entry((sn.to_string(), rule.key)).or_insert(None);
            if step_rule(latch, (rule.fires)(facts), (rule.clears)(facts)) {
                alerts.push(Alert {
                    tag: format!("{sn}:{}", rule.group),
                    title: match label {
                        Some(label) => format!("{label}: {}", rule.title),
                        None => rule.title.to_string(),
                    },
                    body: (rule.body)(facts),
                });
            }
        }
        alerts
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    /// One line for the "watching" notification.
    pub status: String,
    pub alerts: Vec<Alert>,
    /// True while the inverter is read live, so the phone checks again within seconds.
    pub live: bool,
    /// What the home-screen widget shows; `None` until an inverter has been read.
    pub widget: Option<WidgetSnapshot>,
    /// What the bill widget shows; `None` while the phone has no unit counts.
    pub bill: Option<BillSnapshot>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BillMeterSnapshot {
    pub name: String,
    pub units: f64,
    pub bill: Option<f64>,
    pub active: bool,
}

/// This bill's units and expected amount, for the bill home-screen widget.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BillSnapshot {
    pub total: Option<f64>,
    pub until: Option<String>,
    pub meters: Vec<BillMeterSnapshot>,
    pub today_kwh: Option<f64>,
}

impl BillSnapshot {
    fn new(summary: &EnergySummary) -> Option<Self> {
        if !summary.configured || summary.bill.is_none() {
            return None;
        }
        let many = summary.configured_meters.len() > 1;
        let meters = summary
            .configured_meters
            .iter()
            .map(|meter| BillMeterSnapshot {
                name: match meter.name.as_deref().map(str::trim).filter(|name| !name.is_empty()) {
                    Some(name) => name.to_string(),
                    None if many => format!("Meter {}", meter.id),
                    None => "Meter".to_string(),
                },
                units: summary.meter_units(meter.id),
                bill: summary.expected_bill.as_ref().map(|estimate| estimate.meter(meter.id).total),
                active: many && summary.active_meter == Some(meter.id),
            })
            .collect();
        Some(BillSnapshot {
            total: summary.expected_bill.as_ref().map(|estimate| estimate.total),
            until: summary.expected_bill.as_ref().map(|estimate| estimate.end.format("%-d %b").to_string()),
            meters,
            today_kwh: summary.today.as_ref().map(|today| today.grid.grid_kwh),
        })
    }
}

/// Totals across the inverters, for the home-screen widget.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct WidgetSnapshot {
    pub name: String,
    pub online: bool,
    pub pv_w: Option<f64>,
    pub load_w: Option<f64>,
    pub soc: Option<f64>,
    pub grid_on: Option<bool>,
}

impl WidgetSnapshot {
    fn new(name: String, seen: &[Facts]) -> Option<Self> {
        if seen.is_empty() {
            return None;
        }
        let sum = |value: fn(&Facts) -> Option<f64>| {
            seen.iter().filter_map(value).reduce(|a, b| a + b)
        };
        Some(WidgetSnapshot {
            name,
            online: seen.iter().any(|facts| facts.online == Some(true)),
            pv_w: sum(|facts| facts.pv_w),
            load_w: sum(|facts| facts.load_w),
            soc: seen.iter().find_map(|facts| facts.soc),
            grid_on: seen.iter().filter_map(|facts| facts.grid_on).reduce(|a, b| a || b),
        })
    }
}

impl Check {
    fn quiet(status: &str) -> Self {
        Check { status: status.to_string(), alerts: Vec::new(), live: false, widget: None, bill: None }
    }
}

static WATCHER: Mutex<Option<Watcher>> = Mutex::new(None);

/// Tuya alerts waiting to be posted; the phone drains these every few seconds.
pub fn tuya_alerts(app: &AppHandle) -> Vec<Alert> {
    let Some(tuya) = app.try_state::<crate::tuya::TuyaState>() else { return Vec::new() };
    tuya.take_alerts().into_iter().map(|(title, body)| Alert { tag: format!("tuya:{title}"), title, body }).collect()
}

pub async fn check(app: &AppHandle) -> Check {
    let mut check = check_inverters(app).await;
    check.alerts.extend(tuya_alerts(app));
    for alert in &check.alerts {
        crate::whatsapp::forward(app, &alert.title, &alert.body);
    }
    check
}

/// The evening WhatsApp message: units made today, the day's peak and the battery.
async fn send_solar_summary(app: &AppHandle, devices: &[WatchPowerDevice], seen: &[Facts]) {
    let now = chrono::Local::now().naive_local();
    if !crate::whatsapp::summary_due(app, now) {
        return;
    }
    let energy = devices.iter().filter_map(|device| device.energy_today_kwh).reduce(|total, kwh| total + kwh);
    let history = app.try_state::<crate::inverter::watchpower_history::WatchPowerHistory>();
    let peak = history
        .iter()
        .flat_map(|history| devices.iter().flat_map(|device| history.today(app, &device.sn)))
        .filter_map(|point| point.pv_w.map(|watts| (watts, point.at.time())))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    let soc = seen.iter().find_map(|facts| facts.soc);
    if let Some(body) = crate::whatsapp::summary_body(energy, peak, soc) {
        crate::whatsapp::send_summary(app, now.date(), &body).await;
    }
}

async fn check_inverters(app: &AppHandle) -> Check {
    let Some(watchpower) = app.try_state::<WatchPowerClient>() else {
        return Check::quiet("Starting");
    };
    match load_saved_login(app, &watchpower).await {
        Ok(true) => {}
        Ok(false) => return Check::quiet("Add your WatchPower login in Settings to get alerts"),
        Err(error) => {
            tracing::warn!("phone alerts: {error}");
            return Check::quiet("Couldn't read the WatchPower login");
        }
    }
    let devices = match watchpower.devices().await {
        Ok(devices) => without_hidden(devices, &load_hidden_watchpower(app)),
        Err(error) => {
            tracing::warn!("phone alerts couldn't list inverters: {error}");
            // With the internet down the live link can still carry the alerts for the inverters seen before.
            let live_now = app.try_state::<LocalLink>().is_some_and(|link| link.fresh().is_some());
            match watchpower.last_known_devices().await.filter(|_| live_now) {
                Some(devices) => without_hidden(devices, &load_hidden_watchpower(app)),
                None => return Check::quiet("Can't reach WatchPower right now"),
            }
        }
    };
    let live_link = app.try_state::<LocalLink>();
    let live_link = live_link.as_deref();
    let mut live = false;
    let mut seen = Vec::with_capacity(devices.len());
    for device in &devices {
        let facts = if device.online() {
            let cloud = match watchpower.reading(&device.sn, false).await {
                Ok(reading) => Some(reading),
                Err(error) => {
                    tracing::warn!("phone alerts couldn't read {}: {error}", device.sn);
                    watchpower.last_known(&device.sn).await.filter(|_| live_link.is_some_and(|link| link.fresh().is_some()))
                }
            };
            match cloud {
                Some(mut reading) => {
                    if live_link.is_some_and(|link| link.overlay(&mut reading)) {
                        live = true;
                    }
                    Facts::from_reading(&reading)
                }
                None => Facts::from_device(device),
            }
        } else {
            Facts::from_device(device)
        };
        seen.push(facts);
    }

    send_solar_summary(app, &devices, &seen).await;

    let several = devices.len() > 1;
    let widget_name = match devices.as_slice() {
        [device] => device.display_name(),
        _ => "Solar Hub".to_string(),
    };
    let widget = WidgetSnapshot::new(widget_name, &seen);
    let mut alerts: Vec<Alert> = {
        let mut watcher = WATCHER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let watcher = watcher.get_or_insert_with(Watcher::default);
        devices
            .iter()
            .zip(&seen)
            .flat_map(|(device, facts)| {
                let label = several.then(|| device.display_name());
                watcher.observe(&device.sn, label.as_deref(), facts)
            })
            .collect()
    };
    let mut bill = None;
    if let Some(energy) = app.try_state::<WatchPowerEnergy>() {
        for device in &devices {
            // The units are only counted here when the phone runs on its own;
            // a phone paired with a computer has no summary and stays quiet.
            let Some(state) = energy.existing(&device.sn).await else { continue };
            let Some(summary) = state.summary().await else { continue };
            if bill.is_none() {
                bill = BillSnapshot::new(&summary);
            }
            if let Some(alert) = state.due_meter_alert(&summary).await {
                alerts.push(Alert {
                    tag: format!("{}:meter", device.sn),
                    title: if several { format!("{}: {}", device.display_name(), alert.title) } else { alert.title },
                    body: alert.body,
                });
            }
        }
    }
    let status = match devices.as_slice() {
        [] => "No inverters on the WatchPower account".to_string(),
        [device] => format!("Watching {}", device.display_name()),
        _ => format!("Watching {} inverters", devices.len()),
    };
    Check { status, alerts, live, widget, bill }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(pv: f64, load: f64, grid: bool, soc: f64, discharge: f64) -> Facts {
        Facts {
            online: Some(true),
            status: Some(0),
            alert: None,
            pv_w: Some(pv),
            load_w: Some(load),
            load_percent: None,
            rated_power_w: Some(6000.0),
            grid_on: Some(grid),
            soc: Some(soc),
            discharge_a: Some(discharge),
        }
    }

    fn titles(alerts: &[Alert]) -> Vec<&str> {
        alerts.iter().map(|alert| alert.title.as_str()).collect()
    }

    #[test]
    fn widget_adds_up_inverters() {
        let a = day(1000.0, 400.0, true, 80.0, 0.0);
        let b = Facts { online: Some(false), ..Facts::default() };
        let snapshot = WidgetSnapshot::new("Home".into(), &[a, b]).unwrap();
        assert_eq!(snapshot.pv_w, Some(1000.0));
        assert!(snapshot.online);
        assert_eq!(snapshot.soc, Some(80.0));
        assert!(WidgetSnapshot::new("Home".into(), &[]).is_none());
    }

    #[test]
    fn first_check_only_primes() {
        let mut watcher = Watcher::default();
        assert!(watcher.observe("sn", None, &day(0.0, 6000.0, false, 10.0, 30.0)).is_empty());
    }

    #[test]
    fn solar_starts_and_stops_once() {
        let mut watcher = Watcher::default();
        watcher.observe("sn", None, &day(0.0, 300.0, true, 60.0, 0.0));
        assert_eq!(titles(&watcher.observe("sn", None, &day(20.0, 300.0, true, 60.0, 0.0))), Vec::<&str>::new());
        assert_eq!(titles(&watcher.observe("sn", None, &day(400.0, 300.0, true, 60.0, 0.0))), ["Solar started"]);
        assert!(watcher.observe("sn", None, &day(800.0, 300.0, true, 60.0, 0.0)).is_empty());
        let stopped = watcher.observe("sn", None, &day(0.0, 300.0, true, 60.0, 0.0));
        assert_eq!(titles(&stopped), ["Solar stopped"]);
        assert_eq!(stopped[0].body, "The panels are producing nothing. Running on the grid.");
        assert_eq!(stopped[0].tag, "sn:solar");
    }

    #[test]
    fn grid_drops_and_returns() {
        let mut watcher = Watcher::default();
        watcher.observe("sn", None, &day(0.0, 300.0, true, 80.0, 0.0));
        let off = watcher.observe("sn", None, &day(0.0, 300.0, false, 80.0, 6.0));
        assert_eq!(titles(&off), ["Grid off"]);
        assert_eq!(off[0].body, "Grid power dropped. Running on solar and battery (80%).");
        assert_eq!(titles(&watcher.observe("sn", None, &day(0.0, 300.0, true, 79.0, 0.0))), ["Grid back"]);
    }

    #[test]
    fn battery_low_needs_discharge_and_clears_with_margin() {
        let mut watcher = Watcher::default();
        watcher.observe("sn", None, &day(0.0, 300.0, false, 30.0, 6.0));
        assert!(watcher.observe("sn", None, &day(0.0, 300.0, false, 20.0, 0.0)).is_empty());
        assert_eq!(titles(&watcher.observe("sn", None, &day(0.0, 300.0, false, 19.0, 6.0))), ["Battery low"]);
        assert!(watcher.observe("sn", None, &day(0.0, 300.0, false, 22.0, 0.0)).is_empty());
        assert!(watcher.observe("sn", None, &day(0.0, 300.0, false, 18.0, 6.0)).is_empty(), "no repeat below 25%");
    }

    #[test]
    fn battery_full() {
        let mut watcher = Watcher::default();
        watcher.observe("sn", None, &day(900.0, 300.0, true, 97.0, 0.0));
        assert_eq!(titles(&watcher.observe("sn", None, &day(900.0, 300.0, true, 100.0, 0.0))), ["Battery full"]);
        assert!(watcher.observe("sn", None, &day(900.0, 300.0, true, 99.0, 0.0)).is_empty());
    }

    #[test]
    fn offline_fault_and_warning() {
        let mut watcher = Watcher::default();
        watcher.observe("sn", None, &day(0.0, 300.0, true, 60.0, 0.0));
        let offline = Facts { online: Some(false), status: Some(1), ..Facts::default() };
        assert_eq!(titles(&watcher.observe("sn", None, &offline)), ["Inverter offline"]);
        assert!(watcher.observe("sn", None, &offline).is_empty());
        let mut fault = day(0.0, 300.0, true, 60.0, 0.0);
        fault.status = Some(STATUS_FAULT);
        assert_eq!(titles(&watcher.observe("sn", None, &fault)), ["Inverter fault"]);
        let mut warning = fault.clone();
        warning.status = Some(STATUS_WARNING);
        assert_eq!(titles(&watcher.observe("sn", None, &warning)), ["Inverter warning"]);
    }

    #[test]
    fn overload_uses_rated_power_when_percent_missing() {
        let mut watcher = Watcher::default();
        watcher.observe("sn", None, &day(0.0, 3000.0, true, 60.0, 0.0));
        let alerts = watcher.observe("sn", None, &day(0.0, 5500.0, true, 60.0, 0.0));
        assert_eq!(titles(&alerts), ["Inverter overloaded"]);
        assert_eq!(alerts[0].body, "The house is drawing 5500 W, 92% of what the inverter can give.");
        assert!(watcher.observe("sn", None, &day(0.0, 5100.0, true, 60.0, 0.0)).is_empty());
    }

    #[test]
    fn daytime_drain_only_with_grid_off_and_sun_up() {
        let mut watcher = Watcher::default();
        watcher.observe("sn", None, &day(800.0, 600.0, false, 70.0, 0.0));
        assert!(watcher.observe("sn", None, &day(800.0, 900.0, false, 70.0, 1.0)).is_empty(), "within margin");
        let alerts = watcher.observe("sn", None, &day(800.0, 1500.0, false, 70.0, 10.0));
        assert_eq!(titles(&alerts), ["Battery covering the load"]);
        assert!(watcher.observe("sn", None, &day(900.0, 1500.0, false, 68.0, 10.0)).is_empty());
    }

    #[test]
    fn several_inverters_are_named_and_kept_apart() {
        let mut watcher = Watcher::default();
        watcher.observe("a", Some("Roof"), &day(0.0, 300.0, true, 60.0, 0.0));
        watcher.observe("b", Some("Shed"), &day(500.0, 300.0, true, 60.0, 0.0));
        assert_eq!(titles(&watcher.observe("a", Some("Roof"), &day(500.0, 300.0, true, 60.0, 0.0))), ["Roof: Solar started"]);
        assert!(watcher.observe("b", Some("Shed"), &day(500.0, 300.0, true, 60.0, 0.0)).is_empty());
    }

    #[test]
    fn missing_values_leave_rules_alone() {
        let mut watcher = Watcher::default();
        watcher.observe("sn", None, &day(0.0, 300.0, true, 60.0, 0.0));
        let blank = Facts { online: Some(true), status: Some(0), ..Facts::default() };
        assert!(watcher.observe("sn", None, &blank).is_empty());
        assert_eq!(titles(&watcher.observe("sn", None, &day(400.0, 300.0, true, 60.0, 0.0))), ["Solar started"]);
    }
}
