use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use serde::{Deserialize, Serialize};

pub const DEFAULT_NOMINAL_V: f64 = 25.6;
pub const CAPACITY_AH_RANGE: (f64, f64) = (1.0, 10_000.0);
pub const NOMINAL_V_RANGE: (f64, f64) = (5.0, 120.0);

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BatterySource {
    #[default]
    Unset,
    Ble,
    Inverter,
    None,
}

impl BatterySource {
    pub fn reads_battery(self) -> bool {
        matches!(self, BatterySource::Ble | BatterySource::Inverter)
    }
}

pub fn clamp_capacity_ah(value: f64) -> f64 {
    if value.is_finite() { value.clamp(CAPACITY_AH_RANGE.0, CAPACITY_AH_RANGE.1) } else { 100.0 }
}

pub fn clamp_nominal_v(value: f64) -> f64 {
    if value.is_finite() { value.clamp(NOMINAL_V_RANGE.0, NOMINAL_V_RANGE.1) } else { DEFAULT_NOMINAL_V }
}

fn saved_before_sources() -> BatterySource {
    BatterySource::Ble
}

fn owners_scooter_name() -> String {
    "YD64071540".into()
}

fn default_nominal_v() -> f64 {
    DEFAULT_NOMINAL_V
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default = "AutomationConfig::default")]
pub struct AutomationConfig {
    pub enabled: bool,
    pub dry_run: bool,
    pub check_interval_minutes: u64,
    pub min_soc_percent: f64,
    pub capacity_ah: f64,
    #[serde(default = "saved_before_sources")]
    pub battery_source: BatterySource,
    #[serde(default = "default_nominal_v")]
    pub battery_nominal_v: f64,
    pub sunrise_buffer_hours: f64,
    pub night_start_hour: u32,
    pub pv_array_watts: f64,
    /// Night-time load (as battery-side amps) that triggers a short oven
    /// boost from the battery. 0 turns it off.
    pub oven_boost_amps: f64,
    /// Night-time battery drain (amps) that, held for
    /// `smart_load_drain_minutes`, enables smart load. 0 turns it off.
    pub smart_load_drain_amps: f64,
    pub smart_load_drain_minutes: u32,
    pub notifications_enabled: bool,
    pub water_reminder_enabled: bool,
    pub water_motor_watts: f64,
    pub water_start_hour: u32,
    pub water_end_hour: u32,
    pub water_full_soc: f64,
    pub water_cloudy_hour: u32,
    pub water_cloudy_soc: f64,
    pub water_repeat_minutes: u32,
    pub water_run_minutes: u32,
    /// The lowest the daytime loads may draw the battery when the afternoon
    /// sun can still fill it again.
    pub day_low_soc: f64,
    pub geyser_enabled: bool,
    pub geyser_low_watts: f64,
    pub geyser_high_watts: f64,
    pub geyser_daily_kwh: f64,
    pub geyser_tank_litres: f64,
    /// The geyser is planned only November to February, then every day, sun or grid.
    pub geyser_winter_only: bool,
    /// The most the inverter can supply; the app keeps the geyser well under it.
    pub inverter_max_w: f64,
    pub geyser_start_hour: u32,
    pub geyser_end_hour: u32,
    /// Every day from this hour until sunset the geyser runs on its small
    /// element, sun or not; the grid tops up what the sun can't.
    pub geyser_daily_on: bool,
    pub geyser_daily_on_hour: u32,
    /// The ESP32 IR blaster's host name or IP; empty means reminders only.
    pub geyser_esp32_host: String,
    pub geyser_auto_control: bool,
    /// Days (0 = Monday) the geyser heats ahead of the hotplate.
    pub geyser_first_weekdays: Vec<u32>,
    /// A night colder than this puts the geyser ahead of the hotplate too.
    pub geyser_first_below_c: f64,
    pub hotplate_enabled: bool,
    /// The level a cooking session is planned at; the hotplate runs 100–2200 W.
    pub hotplate_watts: f64,
    pub hotplate_hours: f64,
    pub hotplate_start_hour: u32,
    pub hotplate_end_hour: u32,
    pub hotplate_every_days: u32,
    pub ev_enabled: bool,
    pub ev_battery_kwh: f64,
    pub ev_charger_watts: f64,
    pub ev_daily_use_pct: f64,
    #[serde(default = "owners_scooter_name")]
    pub ev_ble_name: String,
    pub ev_ble_mac: String,
    /// Allows switching the scooter on to read a live %, then off again.
    pub ev_power_cycle_reads: bool,
    /// One live read a day at `ev_check_minute` (minutes after midnight).
    pub ev_daily_check: bool,
    pub ev_check_minute: u32,
    /// Above this % no charge is needed, unless tomorrow can't charge it.
    pub ev_no_charge_above_pct: f64,
    pub ev_remind_minutes: u32,
    /// Lets the app switch the inverter to charge the battery from the grid
    /// when the night or a dark day would leave it short. Off until opted in.
    pub grid_charge_enabled: bool,
    pub avoid_grid_charge_peak: bool,
    pub grid_charge_max_soc: f64,
    pub peak_start_hour: u32,
    pub peak_end_hour: u32,
}

impl AutomationConfig {
    pub fn fresh() -> Self {
        Self {
            geyser_enabled: false,
            water_reminder_enabled: false,
            hotplate_enabled: false,
            ev_enabled: false,
            ev_ble_name: String::new(),
            ..Self::default()
        }
    }

    pub fn from_saved(saved: Option<serde_json::Value>) -> Self {
        match saved {
            Some(value) => serde_json::from_value(value).unwrap_or_default(),
            None => Self::fresh(),
        }
    }

    pub fn any_load_planned(&self) -> bool {
        self.water_reminder_enabled || self.geyser_enabled || self.ev_enabled || self.hotplate_enabled
    }

    pub fn geyser_planned_on(&self, date: NaiveDate) -> bool {
        self.geyser_enabled && (!self.geyser_winter_only || matches!(date.month(), 11 | 12 | 1 | 2))
    }
}

impl Default for AutomationConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            dry_run: true,
            check_interval_minutes: 15,
            min_soc_percent: 20.0,
            capacity_ah: 100.0,
            battery_source: BatterySource::Unset,
            battery_nominal_v: DEFAULT_NOMINAL_V,
            sunrise_buffer_hours: 1.0,
            night_start_hour: 21,
            pv_array_watts: 0.0,
            oven_boost_amps: 50.0,
            smart_load_drain_amps: 25.0,
            smart_load_drain_minutes: 10,
            notifications_enabled: true,
            water_reminder_enabled: true,
            water_motor_watts: 1000.0,
            water_start_hour: 11,
            water_end_hour: 15,
            water_full_soc: 100.0,
            water_cloudy_hour: 14,
            water_cloudy_soc: 80.0,
            water_repeat_minutes: 15,
            water_run_minutes: 30,
            day_low_soc: 80.0,
            geyser_enabled: true,
            geyser_low_watts: 800.0,
            geyser_high_watts: 1200.0,
            geyser_daily_kwh: 3.0,
            geyser_tank_litres: 50.0,
            geyser_winter_only: true,
            inverter_max_w: 3600.0,
            geyser_start_hour: 10,
            geyser_end_hour: 16,
            geyser_daily_on: true,
            geyser_daily_on_hour: 15,
            geyser_esp32_host: String::new(),
            geyser_auto_control: false,
            geyser_first_weekdays: vec![4],
            geyser_first_below_c: 10.0,
            hotplate_enabled: true,
            hotplate_watts: 1800.0,
            hotplate_hours: 2.5,
            hotplate_start_hour: 10,
            hotplate_end_hour: 15,
            hotplate_every_days: 2,
            ev_enabled: true,
            ev_battery_kwh: 2.16,
            ev_charger_watts: 600.0,
            ev_daily_use_pct: 25.0,
            ev_ble_name: String::new(),
            ev_ble_mac: String::new(),
            ev_power_cycle_reads: false,
            ev_daily_check: true,
            ev_check_minute: 630,
            ev_no_charge_above_pct: 80.0,
            ev_remind_minutes: 30,
            grid_charge_enabled: false,
            avoid_grid_charge_peak: true,
            grid_charge_max_soc: 50.0,
            peak_start_hour: 18,
            peak_end_hour: 22,
        }
    }
}

impl AutomationConfig {
    pub fn clamp_for_ui(&mut self) {
        self.check_interval_minutes = self.check_interval_minutes.clamp(1, 240);
        self.min_soc_percent = self.min_soc_percent.clamp(0.0, 100.0);
        self.capacity_ah = clamp_capacity_ah(self.capacity_ah);
        self.battery_nominal_v = clamp_nominal_v(self.battery_nominal_v);
        self.sunrise_buffer_hours = self.sunrise_buffer_hours.clamp(0.0, 6.0);
        self.night_start_hour = self.night_start_hour.clamp(17, 23);
        self.pv_array_watts = self.pv_array_watts.clamp(0.0, 100_000.0);
        self.oven_boost_amps = self.oven_boost_amps.clamp(0.0, 300.0);
        self.smart_load_drain_amps = self.smart_load_drain_amps.clamp(0.0, 300.0);
        self.smart_load_drain_minutes = self.smart_load_drain_minutes.clamp(1, 60);
        self.water_motor_watts = self.water_motor_watts.clamp(100.0, 10_000.0);
        self.water_start_hour = self.water_start_hour.clamp(6, 17);
        self.water_end_hour = self.water_end_hour.clamp(self.water_start_hour + 1, 18);
        self.water_cloudy_hour = self.water_cloudy_hour.clamp(self.water_start_hour, self.water_end_hour - 1);
        self.water_full_soc = self.water_full_soc.clamp(0.0, 100.0);
        self.water_cloudy_soc = self.water_cloudy_soc.clamp(0.0, 100.0);
        self.water_repeat_minutes = self.water_repeat_minutes.clamp(5, 120);
        self.water_run_minutes = self.water_run_minutes.clamp(5, 240);
        self.day_low_soc = self.day_low_soc.clamp(self.min_soc_percent, 100.0);
        self.geyser_low_watts = self.geyser_low_watts.clamp(100.0, 5_000.0);
        self.geyser_high_watts = self.geyser_high_watts.clamp(100.0, 5_000.0);
        self.geyser_daily_kwh = self.geyser_daily_kwh.clamp(0.5, 20.0);
        self.geyser_tank_litres = self.geyser_tank_litres.clamp(10.0, 500.0);
        self.inverter_max_w = self.inverter_max_w.clamp(1000.0, 20_000.0);
        self.geyser_start_hour = self.geyser_start_hour.clamp(6, 17);
        self.geyser_end_hour = self.geyser_end_hour.clamp(self.geyser_start_hour + 1, 18);
        self.geyser_daily_on_hour = self.geyser_daily_on_hour.clamp(10, 17);
        self.geyser_esp32_host = self.geyser_esp32_host.trim().to_string();
        self.geyser_auto_control &= !self.geyser_esp32_host.is_empty();
        self.geyser_first_weekdays.retain(|day| *day < 7);
        self.geyser_first_weekdays.sort_unstable();
        self.geyser_first_weekdays.dedup();
        self.geyser_first_below_c = self.geyser_first_below_c.clamp(-20.0, 40.0);
        self.hotplate_watts = self.hotplate_watts.clamp(100.0, 5_000.0);
        self.hotplate_hours = self.hotplate_hours.clamp(0.5, 6.0);
        self.hotplate_start_hour = self.hotplate_start_hour.clamp(6, 17);
        self.hotplate_end_hour = self.hotplate_end_hour.clamp(self.hotplate_start_hour + 1, 18);
        self.hotplate_every_days = self.hotplate_every_days.clamp(1, 7);
        self.ev_battery_kwh = self.ev_battery_kwh.clamp(0.2, 100.0);
        self.ev_charger_watts = self.ev_charger_watts.clamp(100.0, 10_000.0);
        self.ev_daily_use_pct = self.ev_daily_use_pct.clamp(1.0, 100.0);
        self.ev_ble_name = self.ev_ble_name.trim().to_string();
        self.ev_ble_mac = self.ev_ble_mac.trim().to_uppercase();
        self.ev_check_minute = self.ev_check_minute.clamp(360, 960);
        self.ev_no_charge_above_pct = self.ev_no_charge_above_pct.clamp(0.0, 100.0);
        self.ev_remind_minutes = self.ev_remind_minutes.clamp(5, 120);
        self.grid_charge_max_soc = if self.grid_charge_max_soc.is_finite() { self.grid_charge_max_soc } else { 50.0 }
            .clamp(20.0, 95.0)
            .max(self.min_soc_percent + 5.0)
            .min(95.0);
        self.peak_start_hour = self.peak_start_hour.min(23);
        self.peak_end_hour = self.peak_end_hour.min(23);
    }

    pub fn in_peak(&self, time: NaiveTime) -> bool {
        if !self.avoid_grid_charge_peak || self.peak_start_hour == self.peak_end_hour {
            return false;
        }
        let hour = time.hour();
        if self.peak_start_hour < self.peak_end_hour {
            hour >= self.peak_start_hour && hour < self.peak_end_hour
        } else {
            hour >= self.peak_start_hour || hour < self.peak_end_hour
        }
    }

    pub fn peak_ends_at(&self, now: NaiveDateTime) -> Option<NaiveDateTime> {
        if !self.in_peak(now.time()) {
            return None;
        }
        let end_time = NaiveTime::from_hms_opt(self.peak_end_hour, 0, 0)?;
        let today_end = now.date().and_time(end_time);
        Some(if today_end > now { today_end } else { today_end + Duration::days(1) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_dry_run_and_disabled() {
        let config = AutomationConfig::default();
        assert!(!config.enabled);
        assert!(config.dry_run);
        assert_eq!(config.check_interval_minutes, 15);
        assert_eq!(config.min_soc_percent, 20.0);
        assert_eq!(config.night_start_hour, 21);
    }

    #[test]
    fn legacy_config_without_new_fields_still_deserializes() {
        let legacy = serde_json::json!({
            "enabled": true,
            "check_interval_minutes": 10,
            "morning_window_hours": 3.0,
            "morning_charge_threshold_a": 15.0
        });
        let config: AutomationConfig = serde_json::from_value(legacy).unwrap();
        assert!(config.enabled);
        assert_eq!(config.check_interval_minutes, 10);
        assert!(config.dry_run, "dry_run defaults true even from a legacy save");
        assert_eq!(config.night_start_hour, 21);
    }

    #[test]
    fn a_fresh_config_has_no_battery_source_but_a_saved_one_without_it_is_bluetooth() {
        assert_eq!(AutomationConfig::default().battery_source, BatterySource::Unset);
        assert_eq!(AutomationConfig::default().battery_nominal_v, 25.6);
        let legacy: AutomationConfig = serde_json::from_value(serde_json::json!({ "enabled": true, "capacity_ah": 120.0 })).unwrap();
        assert_eq!(legacy.battery_source, BatterySource::Ble);
        assert_eq!(legacy.battery_nominal_v, 25.6);
        let empty: AutomationConfig = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(empty.battery_source, BatterySource::Ble);
    }

    const DEVICE_FLAGS: [&str; 4] = ["geyser_enabled", "water_reminder_enabled", "ev_enabled", "hotplate_enabled"];

    fn flags(config: &AutomationConfig) -> [bool; 4] {
        [config.geyser_enabled, config.water_reminder_enabled, config.ev_enabled, config.hotplate_enabled]
    }

    #[test]
    fn a_fresh_install_starts_with_every_household_device_off_and_unnamed() {
        let config = AutomationConfig::from_saved(None);
        assert_eq!(flags(&config), [false; 4]);
        assert!(!config.any_load_planned());
        assert!(config.geyser_esp32_host.is_empty() && !config.geyser_auto_control);
        assert!(config.ev_ble_name.is_empty() && config.ev_ble_mac.is_empty());
        assert!(!config.enabled && config.dry_run);
    }

    #[test]
    fn phone_first_run_starts_with_automation_off() {
        assert!(!AutomationConfig::from_saved(None).enabled);
        assert!(!AutomationConfig::fresh().enabled);
        assert!(!AutomationConfig::default().enabled);
    }

    #[test]
    fn a_saved_file_missing_a_device_flag_keeps_it_on() {
        for missing in DEVICE_FLAGS {
            let mut saved = serde_json::to_value(AutomationConfig::default()).unwrap();
            saved.as_object_mut().unwrap().remove(missing);
            let config = AutomationConfig::from_saved(Some(saved));
            assert_eq!(flags(&config), [true; 4], "{missing} missing from a saved file means on");
        }
        let nearly_empty = AutomationConfig::from_saved(Some(serde_json::json!({ "enabled": true })));
        assert_eq!(flags(&nearly_empty), [true; 4]);
    }

    #[test]
    fn a_saved_file_keeps_every_value_it_has() {
        let owners = AutomationConfig {
            enabled: true,
            dry_run: false,
            geyser_enabled: true,
            geyser_esp32_host: "192.168.1.100".into(),
            geyser_auto_control: true,
            hotplate_enabled: false,
            ev_enabled: true,
            ev_ble_name: "SCOOTER-1".into(),
            water_reminder_enabled: false,
            battery_source: BatterySource::Inverter,
            ..AutomationConfig::default()
        };
        let saved = serde_json::to_value(&owners).unwrap();
        assert_eq!(AutomationConfig::from_saved(Some(saved.clone())), owners);
        let again = serde_json::to_value(AutomationConfig::from_saved(Some(saved.clone()))).unwrap();
        assert_eq!(again, saved);
    }

    #[test]
    fn a_saved_file_without_the_scooter_name_reads_the_owners_scooter() {
        let saved = serde_json::json!({ "enabled": true });
        assert_eq!(AutomationConfig::from_saved(Some(saved)).ev_ble_name, "YD64071540");
        assert_eq!(AutomationConfig::from_saved(None).ev_ble_name, "");
        let named = serde_json::json!({ "ev_ble_name": "SCOOTER-1" });
        assert_eq!(AutomationConfig::from_saved(Some(named)).ev_ble_name, "SCOOTER-1");
    }

    #[test]
    fn an_unreadable_saved_file_is_not_treated_as_a_fresh_install() {
        let config = AutomationConfig::from_saved(Some(serde_json::json!("garbage")));
        assert_eq!(flags(&config), [true; 4]);
    }

    #[test]
    fn battery_source_uses_the_contract_names() {
        for (source, name) in [
            (BatterySource::Unset, "unset"),
            (BatterySource::Ble, "ble"),
            (BatterySource::Inverter, "inverter"),
            (BatterySource::None, "none"),
        ] {
            assert_eq!(serde_json::to_value(source).unwrap(), name);
            assert_eq!(serde_json::from_value::<BatterySource>(serde_json::json!(name)).unwrap(), source);
        }
    }

    #[test]
    fn clamp_bounds_the_battery_values() {
        let mut config = AutomationConfig { capacity_ah: 0.0, battery_nominal_v: 900.0, ..AutomationConfig::default() };
        config.clamp_for_ui();
        assert_eq!((config.capacity_ah, config.battery_nominal_v), (1.0, 120.0));
        config.capacity_ah = 99_999.0;
        config.battery_nominal_v = 0.5;
        config.clamp_for_ui();
        assert_eq!((config.capacity_ah, config.battery_nominal_v), (10_000.0, 5.0));
        config.capacity_ah = f64::NAN;
        config.battery_nominal_v = f64::INFINITY;
        config.clamp_for_ui();
        assert_eq!((config.capacity_ah, config.battery_nominal_v), (100.0, 25.6));
    }

    #[test]
    fn clamp_bounds_night_start() {
        let mut config = AutomationConfig {
            night_start_hour: 2,
            ..AutomationConfig::default()
        };
        config.clamp_for_ui();
        assert_eq!(config.night_start_hour, 17);
    }

    fn at(hour: u32, minute: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(hour, minute, 0).unwrap()
    }

    #[test]
    fn a_saved_file_without_grid_charging_leaves_it_off_with_the_default_peak_window() {
        let saved = serde_json::json!({ "enabled": true, "dry_run": false });
        let config = AutomationConfig::from_saved(Some(saved));
        assert!(!config.grid_charge_enabled);
        assert!(config.avoid_grid_charge_peak);
        assert_eq!((config.peak_start_hour, config.peak_end_hour), (18, 22));
        assert!(!AutomationConfig::from_saved(None).grid_charge_enabled);
        assert!(!AutomationConfig::default().grid_charge_enabled);
    }

    #[test]
    fn clamp_bounds_the_peak_hours() {
        let mut config = AutomationConfig { peak_start_hour: 40, peak_end_hour: 99, ..AutomationConfig::default() };
        config.clamp_for_ui();
        assert_eq!((config.peak_start_hour, config.peak_end_hour), (23, 23));
    }

    #[test]
    fn the_peak_window_holds_its_start_and_excludes_its_end() {
        let config = AutomationConfig::default();
        assert!(!config.in_peak(at(17, 59)));
        assert!(config.in_peak(at(18, 0)));
        assert!(config.in_peak(at(21, 59)));
        assert!(!config.in_peak(at(22, 0)));
    }

    #[test]
    fn a_peak_window_can_wrap_past_midnight() {
        let config = AutomationConfig { peak_start_hour: 22, peak_end_hour: 2, ..AutomationConfig::default() };
        assert!(config.in_peak(at(23, 0)));
        assert!(config.in_peak(at(1, 30)));
        assert!(!config.in_peak(at(2, 0)));
        assert!(!config.in_peak(at(12, 0)));
        let day = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        assert_eq!(config.peak_ends_at(day.and_time(at(23, 0))), Some(day.succ_opt().unwrap().and_time(at(2, 0))));
        assert_eq!(config.peak_ends_at(day.and_time(at(1, 0))), Some(day.and_time(at(2, 0))));
    }

    #[test]
    fn equal_hours_or_switching_it_off_means_no_peak_window() {
        let same = AutomationConfig { peak_start_hour: 18, peak_end_hour: 18, ..AutomationConfig::default() };
        assert!(!same.in_peak(at(18, 0)));
        let off = AutomationConfig { avoid_grid_charge_peak: false, ..AutomationConfig::default() };
        assert!(!off.in_peak(at(19, 0)));
        let day = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        assert_eq!(off.peak_ends_at(day.and_time(at(19, 0))), None);
        assert_eq!(AutomationConfig::default().peak_ends_at(day.and_time(at(19, 0))), Some(day.and_time(at(22, 0))));
        assert_eq!(AutomationConfig::default().peak_ends_at(day.and_time(at(12, 0))), None);
    }

    #[test]
    fn the_grid_charge_cap_defaults_to_fifty_and_is_clamped() {
        assert_eq!(AutomationConfig::default().grid_charge_max_soc, 50.0);
        let legacy: AutomationConfig = serde_json::from_value(serde_json::json!({ "enabled": true })).unwrap();
        assert_eq!(legacy.grid_charge_max_soc, 50.0);
        let clamped = |cap: f64, floor: f64| {
            let mut config = AutomationConfig { grid_charge_max_soc: cap, min_soc_percent: floor, ..AutomationConfig::default() };
            config.clamp_for_ui();
            config.grid_charge_max_soc
        };
        assert_eq!(clamped(5.0, 20.0), 25.0, "never under the floor plus five");
        assert_eq!(clamped(10.0, 10.0), 20.0);
        assert_eq!(clamped(60.0, 20.0), 60.0);
        assert_eq!(clamped(100.0, 20.0), 95.0);
        assert_eq!(clamped(f64::NAN, 20.0), 50.0);
        assert_eq!(clamped(50.0, 60.0), 65.0);
    }
}
