use std::path::Path;

use serde_json::{json, Value};
use solar_hub_lib::automation::config::{AutomationConfig, BatterySource};
use solar_hub_lib::automation::loads::{Appliance, GeyserAsks, SavedDay, SavedLoads};
use solar_hub_lib::automation::runner::SavedModes;
use solar_hub_lib::energy::EnergyConfig;
use solar_hub_lib::household::{DeviceKind, Household};
use solar_hub_lib::remote::RemoteConfig;
use solar_hub_lib::storage::{AppSettings, SavedBleDevice};

fn store(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/prod-install").join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn first_launch() -> (Household, bool) {
    let automation = store("automation.json");
    let settings = store("settings.json");
    Household::from_saved(None, automation.get("config").cloned(), automation.get("appliances").cloned(), settings.get("saved_ble_device").cloned())
}

#[test]
fn the_install_has_no_household_file_so_the_first_launch_builds_one() {
    let (household, first_time) = first_launch();
    assert!(first_time);
    for kind in [DeviceKind::Inverter, DeviceKind::Battery, DeviceKind::Geyser, DeviceKind::WaterMotor, DeviceKind::Scooter, DeviceKind::Hotplate] {
        assert!(household.find(kind).is_some_and(|device| device.enabled), "{kind:?}");
    }
}

#[test]
fn the_battery_stays_on_bluetooth_with_its_capacity() {
    let (household, _) = first_launch();
    let battery = household.battery();
    assert_eq!(battery.source, BatterySource::Ble);
    assert_eq!(battery.capacity_ah, 100.0);
    assert_eq!(battery.nominal_v, 25.6);
}

#[test]
fn the_battery_stays_on_bluetooth_even_if_only_the_saved_device_is_left() {
    let settings = store("settings.json");
    let (household, _) = Household::from_saved(None, Some(json!({ "enabled": true, "dry_run": false })), None, settings.get("saved_ble_device").cloned());
    assert_eq!(household.battery_source(), BatterySource::Ble);
}

#[test]
fn every_saved_automation_value_survives_the_first_launch() {
    let saved = store("automation.json");
    let saved_config = saved["config"].as_object().unwrap().clone();
    let (household, _) = first_launch();
    let effective = serde_json::to_value(household.apply(AutomationConfig::from_saved(saved.get("config").cloned()))).unwrap();
    assert_eq!(effective["enabled"], json!(true));
    assert_eq!(effective["dry_run"], json!(false));
    assert_eq!(effective["geyser_esp32_host"], json!("192.168.1.100"));
    assert_eq!(effective["ev_ble_name"], json!("YD64071540"));
    for (key, value) in &saved_config {
        assert_eq!(&effective[key], value, "{key}");
    }
    for load in ["geyser_enabled", "water_reminder_enabled", "ev_enabled", "hotplate_enabled"] {
        assert_eq!(effective[load], json!(true), "{load}");
    }
}

#[test]
fn the_other_saved_automation_state_still_reads() {
    let saved = store("automation.json");
    let appliances: Vec<Appliance> = serde_json::from_value(saved["appliances"].clone()).unwrap();
    assert_eq!(appliances.len(), 2);
    let (household, _) = first_launch();
    assert_eq!(household.appliances().len(), 2);
    assert!(serde_json::from_value::<SavedLoads>(saved["loads_saved"].clone()).is_ok());
    for key in ["water_done_on", "geyser_done_on", "ev_skip_on", "hotplate_on", "ev_checked_on"] {
        assert!(serde_json::from_value::<chrono::NaiveDate>(saved[key].clone()).is_ok(), "{key}");
    }
    assert!(saved.get("geyser_asks").is_none_or(|asks| serde_json::from_value::<GeyserAsks>(asks.clone()).is_ok()));
}

#[test]
fn an_install_from_before_the_day_state_has_none_and_the_new_records_read_with_only_their_times() {
    let saved = store("automation.json");
    assert!(saved.get("day_state").is_none());
    assert!(saved.get("modes_saved").is_none());
    assert!(serde_json::from_value::<SavedDay>(json!({ "day": "2026-11-12", "at": "2026-11-12T10:00:00" })).is_ok());
    assert!(serde_json::from_value::<SavedModes>(json!({ "at": "2026-11-12T10:00:00" })).is_ok());
}

#[test]
fn the_saved_settings_still_parse() {
    let saved = store("settings.json");
    let settings: AppSettings = serde_json::from_value(saved["settings"].clone()).unwrap();
    assert!(!settings.user_id.is_empty());
    assert_eq!(settings.time_zone, "Asia/Karachi");
    assert!(settings.latitude.is_some() && settings.longitude.is_some());
    assert!(serde_json::from_value::<SavedBleDevice>(saved["saved_ble_device"].clone()).unwrap().is_set());
    let energy: EnergyConfig = serde_json::from_value(saved["energy"].clone()).unwrap();
    assert_eq!(energy.bill_reading_day, 23);
    assert_eq!(energy.standby_w, 8.0);
    assert_eq!(energy.meter_ids(), vec![1, 2]);
    let remote: RemoteConfig = serde_json::from_value(saved["remote"].clone()).unwrap();
    assert!(remote.enabled);
    assert_eq!(remote.port, 8787);
    assert_eq!(remote.token_hashes.len(), 2);
}

fn records() -> solar_hub_lib::automation::history::HistoryStore {
    solar_hub_lib::automation::history::HistoryStore::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/prod-install/records"))
}

#[test]
fn the_history_samples_and_decisions_already_on_disk_are_read() {
    let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
    let samples = records().recent_samples(day);
    assert_eq!(samples.len(), 2);
    assert_eq!(samples[1].soc, Some(87.0));
    assert_eq!(samples[1].source, "ble");
    let decisions = records().recent_decisions(day, 10);
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].mode, "sbg");
}

#[test]
fn the_two_meter_energy_records_already_on_disk_are_read() {
    use solar_hub_lib::energy::records::EnergyRecords;
    let energy = EnergyRecords::new(records());
    let from = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    let days = energy.days_between(from, chrono::NaiveDate::from_ymd_opt(2026, 12, 31).unwrap());
    assert_eq!(days.len(), 2);
    assert_eq!(days[1].grid.meter(2), 0.575);
    let readings = energy.meter_readings();
    assert_eq!(readings.len(), 2);
    assert_eq!(readings[0].registers[..2], [4309.42, 1872.26]);
    assert_eq!(energy.billed_units()[0].units[..2], [13.0, 24.0]);
    assert_eq!(energy.meter_assignments().len(), 1);
    assert_eq!(energy.meter_switches().len(), 1);
}

#[test]
fn a_truly_fresh_install_still_starts_with_no_battery_and_no_loads() {
    let (household, first_time) = Household::from_saved(None, None, None, None);
    assert!(first_time);
    assert_eq!(household.battery_source(), BatterySource::Unset);
    for kind in [DeviceKind::Geyser, DeviceKind::WaterMotor, DeviceKind::Scooter, DeviceKind::Hotplate] {
        assert!(household.find(kind).is_none(), "{kind:?}");
    }
    let config = household.apply(AutomationConfig::from_saved(None));
    assert!(!config.enabled && config.dry_run && !config.any_load_planned());
}

#[test]
fn a_household_already_saved_is_used_as_it_is() {
    let (household, _) = first_launch();
    let (again, first_time) = Household::from_saved(Some(serde_json::to_value(&household).unwrap()), None, None, None);
    assert!(!first_time);
    assert_eq!(again, household);
}

#[test]
fn the_top_ups_stay_off_for_an_existing_install_and_the_sun_one_is_on_for_a_fresh_one() {
    use solar_hub_lib::automation::loads::GeyserTopups;
    let existing = store("automation.json").get("config").is_some();
    assert!(existing);
    assert_eq!(GeyserTopups::first_run(existing), GeyserTopups { sun: false, evening: false });
    assert_eq!(GeyserTopups::first_run(false), GeyserTopups { sun: true, evening: false });
}
