//! The devices in the house. The list is the source of truth for every
//! household fact; the automation keeps reading `AutomationConfig`, which is
//! rebuilt from it with `apply` and folded back into it with `absorb`.

use serde::{Deserialize, Serialize};

use crate::automation::config::{clamp_capacity_ah, clamp_nominal_v, AutomationConfig, BatterySource, DEFAULT_NOMINAL_V};
use crate::automation::loads::Appliance;

pub mod commands;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Household {
    pub devices: Vec<Device>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    #[serde(default = "on")]
    pub enabled: bool,
    pub spec: DeviceSpec,
}

fn on() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeviceSpec {
    Inverter(InverterSpec),
    Battery(BatterySpec),
    Geyser(GeyserSpec),
    WaterMotor(WaterMotorSpec),
    Scooter(ScooterSpec),
    Hotplate(HotplateSpec),
    Appliance(ApplianceSpec),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Inverter,
    Battery,
    Geyser,
    WaterMotor,
    Scooter,
    Hotplate,
    Appliance,
}

impl DeviceKind {
    const SINGLE: [DeviceKind; 6] = [
        DeviceKind::Inverter,
        DeviceKind::Battery,
        DeviceKind::Geyser,
        DeviceKind::WaterMotor,
        DeviceKind::Scooter,
        DeviceKind::Hotplate,
    ];

    fn id(self) -> &'static str {
        match self {
            DeviceKind::Inverter => "inverter",
            DeviceKind::Battery => "battery",
            DeviceKind::Geyser => "geyser",
            DeviceKind::WaterMotor => "water_motor",
            DeviceKind::Scooter => "scooter",
            DeviceKind::Hotplate => "hotplate",
            DeviceKind::Appliance => "appliance",
        }
    }

    fn name(self) -> &'static str {
        match self {
            DeviceKind::Inverter => "Home inverter",
            DeviceKind::Battery => "Battery",
            DeviceKind::Geyser => "Geyser",
            DeviceKind::WaterMotor => "Water motor",
            DeviceKind::Scooter => "Scooter",
            DeviceKind::Hotplate => "Hotplate",
            DeviceKind::Appliance => "Appliance",
        }
    }

    /// The inverter and battery are part of the system, not loads.
    pub fn removable(self) -> bool {
        !matches!(self, DeviceKind::Inverter | DeviceKind::Battery)
    }

    fn spec_from(self, config: &AutomationConfig) -> DeviceSpec {
        match self {
            DeviceKind::Inverter => DeviceSpec::Inverter(InverterSpec::from_config(config)),
            DeviceKind::Battery => DeviceSpec::Battery(BatterySpec::from_config(config)),
            DeviceKind::Geyser => DeviceSpec::Geyser(GeyserSpec::from_config(config)),
            DeviceKind::WaterMotor => DeviceSpec::WaterMotor(WaterMotorSpec::from_config(config)),
            DeviceKind::Scooter => DeviceSpec::Scooter(ScooterSpec::from_config(config)),
            DeviceKind::Hotplate => DeviceSpec::Hotplate(HotplateSpec::from_config(config)),
            DeviceKind::Appliance => DeviceSpec::Appliance(ApplianceSpec::default()),
        }
    }

    fn planned(self, config: &AutomationConfig) -> bool {
        match self {
            DeviceKind::Geyser => config.geyser_enabled,
            DeviceKind::WaterMotor => config.water_reminder_enabled,
            DeviceKind::Scooter => config.ev_enabled,
            DeviceKind::Hotplate => config.hotplate_enabled,
            DeviceKind::Inverter | DeviceKind::Battery | DeviceKind::Appliance => true,
        }
    }

    fn set_planned(self, config: &mut AutomationConfig, on: bool) {
        match self {
            DeviceKind::Geyser => config.geyser_enabled = on,
            DeviceKind::WaterMotor => config.water_reminder_enabled = on,
            DeviceKind::Scooter => config.ev_enabled = on,
            DeviceKind::Hotplate => config.hotplate_enabled = on,
            DeviceKind::Inverter | DeviceKind::Battery | DeviceKind::Appliance => {}
        }
    }
}

impl DeviceSpec {
    pub fn kind(&self) -> DeviceKind {
        match self {
            DeviceSpec::Inverter(_) => DeviceKind::Inverter,
            DeviceSpec::Battery(_) => DeviceKind::Battery,
            DeviceSpec::Geyser(_) => DeviceKind::Geyser,
            DeviceSpec::WaterMotor(_) => DeviceKind::WaterMotor,
            DeviceSpec::Scooter(_) => DeviceKind::Scooter,
            DeviceSpec::Hotplate(_) => DeviceKind::Hotplate,
            DeviceSpec::Appliance(_) => DeviceKind::Appliance,
        }
    }

    fn write(&self, config: &mut AutomationConfig) {
        match self {
            DeviceSpec::Inverter(spec) => spec.write(config),
            DeviceSpec::Battery(spec) => spec.write(config),
            DeviceSpec::Geyser(spec) => spec.write(config),
            DeviceSpec::WaterMotor(spec) => spec.write(config),
            DeviceSpec::Scooter(spec) => spec.write(config),
            DeviceSpec::Hotplate(spec) => spec.write(config),
            DeviceSpec::Appliance(_) => {}
        }
    }
}

macro_rules! spec {
    ($name:ident { $($field:ident : $ty:ty = $config_field:ident),* $(,)? }) => {
        #[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
        #[serde(default)]
        pub struct $name {
            $(pub $field: $ty,)*
        }

        impl $name {
            fn from_config(config: &AutomationConfig) -> Self {
                Self { $($field: config.$config_field.clone(),)* }
            }

            fn write(&self, config: &mut AutomationConfig) {
                $(config.$config_field = self.$field.clone();)*
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::from_config(&AutomationConfig::fresh())
            }
        }
    };
}

spec!(InverterSpec {
    max_watts: f64 = inverter_max_w,
    pv_array_watts: f64 = pv_array_watts,
});

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BatterySpec {
    pub capacity_ah: f64,
    #[serde(default = "saved_before_sources")]
    pub source: BatterySource,
    pub nominal_v: f64,
}

fn saved_before_sources() -> BatterySource {
    BatterySource::Ble
}

impl BatterySpec {
    fn from_config(config: &AutomationConfig) -> Self {
        Self {
            capacity_ah: config.capacity_ah,
            source: config.battery_source,
            nominal_v: config.battery_nominal_v,
        }
    }

    fn write(&self, config: &mut AutomationConfig) {
        config.capacity_ah = self.capacity_ah;
        config.battery_source = self.source;
        config.battery_nominal_v = self.nominal_v;
    }

    pub fn clamp(&mut self) {
        self.capacity_ah = clamp_capacity_ah(self.capacity_ah);
        self.nominal_v = clamp_nominal_v(self.nominal_v);
    }
}

impl Default for BatterySpec {
    fn default() -> Self {
        Self { capacity_ah: 100.0, source: BatterySource::Unset, nominal_v: DEFAULT_NOMINAL_V }
    }
}

spec!(GeyserSpec {
    low_watts: f64 = geyser_low_watts,
    high_watts: f64 = geyser_high_watts,
    daily_kwh: f64 = geyser_daily_kwh,
    tank_litres: f64 = geyser_tank_litres,
    winter_only: bool = geyser_winter_only,
    start_hour: u32 = geyser_start_hour,
    end_hour: u32 = geyser_end_hour,
    daily_on: bool = geyser_daily_on,
    daily_on_hour: u32 = geyser_daily_on_hour,
    esp32_host: String = geyser_esp32_host,
    auto_control: bool = geyser_auto_control,
    first_weekdays: Vec<u32> = geyser_first_weekdays,
    first_below_c: f64 = geyser_first_below_c,
});

spec!(WaterMotorSpec {
    watts: f64 = water_motor_watts,
    start_hour: u32 = water_start_hour,
    end_hour: u32 = water_end_hour,
    full_soc: f64 = water_full_soc,
    cloudy_hour: u32 = water_cloudy_hour,
    cloudy_soc: f64 = water_cloudy_soc,
    repeat_minutes: u32 = water_repeat_minutes,
    run_minutes: u32 = water_run_minutes,
});

spec!(ScooterSpec {
    battery_kwh: f64 = ev_battery_kwh,
    charger_watts: f64 = ev_charger_watts,
    daily_use_pct: f64 = ev_daily_use_pct,
    ble_name: String = ev_ble_name,
    ble_mac: String = ev_ble_mac,
    power_cycle_reads: bool = ev_power_cycle_reads,
    daily_check: bool = ev_daily_check,
    check_minute: u32 = ev_check_minute,
    no_charge_above_pct: f64 = ev_no_charge_above_pct,
    remind_minutes: u32 = ev_remind_minutes,
});

spec!(HotplateSpec {
    watts: f64 = hotplate_watts,
    hours: f64 = hotplate_hours,
    start_hour: u32 = hotplate_start_hour,
    end_hour: u32 = hotplate_end_hour,
    every_days: u32 = hotplate_every_days,
});

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ApplianceSpec {
    pub watts: f64,
    pub minutes: Option<f64>,
}

/// Names the planner already uses for its own loads; an appliance can't take one.
const LOAD_NAMES: [&str; 6] = ["water", "motor", "geyser", "hotplate", "scooter", "charger"];

pub fn check_appliance_name(name: &str) -> Result<String, String> {
    appliance_name(name, true)
}

fn appliance_name(name: &str, reserve_loads: bool) -> Result<String, String> {
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("Give it a short name, like kettle or iron.".into());
    }
    let lower = name.to_lowercase();
    if reserve_loads && LOAD_NAMES.iter().any(|load| lower.contains(load)) {
        return Err("That's one of the loads the app plans: add it as that device instead.".into());
    }
    Ok(name)
}

impl Household {
    /// The first list for an install: what its saved settings already
    /// describe. A fresh install (`existing` false) starts with no loads.
    pub fn seed(config: &AutomationConfig, appliances: &[Appliance], existing: bool) -> Self {
        let mut household = Household::default();
        for kind in DeviceKind::SINGLE {
            if existing || !kind.removable() {
                household.devices.push(Device {
                    id: kind.id().into(),
                    name: kind.name().into(),
                    enabled: kind.planned(config),
                    spec: kind.spec_from(config),
                });
            }
        }
        household.set_appliances(appliances);
        household
    }

    pub fn from_saved(
        saved: Option<serde_json::Value>,
        saved_config: Option<serde_json::Value>,
        saved_appliances: Option<serde_json::Value>,
        saved_ble_device: Option<serde_json::Value>,
    ) -> (Self, bool) {
        if let Some(household) = saved.and_then(|value| serde_json::from_value(value).ok()) {
            return (household, false);
        }
        let existing = saved_config.is_some();
        let config = AutomationConfig::from_saved(saved_config);
        let appliances: Vec<Appliance> = saved_appliances.and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default();
        let has_saved_ble_device = saved_ble_device
            .and_then(|value| serde_json::from_value::<crate::storage::SavedBleDevice>(value).ok())
            .is_some_and(|device| device.is_set());
        (Self::seed_with_saved_battery(config, &appliances, existing, has_saved_ble_device), true)
    }

    pub fn seed_with_saved_battery(mut config: AutomationConfig, appliances: &[Appliance], existing: bool, has_saved_ble_device: bool) -> Self {
        if has_saved_ble_device && config.battery_source == BatterySource::Unset {
            config.battery_source = BatterySource::Ble;
        }
        Self::seed(&config, appliances, existing)
    }

    pub fn find(&self, kind: DeviceKind) -> Option<&Device> {
        self.devices.iter().find(|device| device.spec.kind() == kind)
    }

    pub fn battery(&self) -> BatterySpec {
        match self.find(DeviceKind::Battery).map(|device| &device.spec) {
            Some(DeviceSpec::Battery(spec)) => spec.clone(),
            _ => BatterySpec::default(),
        }
    }

    pub fn battery_source(&self) -> BatterySource {
        self.battery().source
    }

    pub fn set_battery(&mut self, spec: BatterySpec) {
        match self.devices.iter_mut().find(|device| device.spec.kind() == DeviceKind::Battery) {
            Some(device) => device.spec = DeviceSpec::Battery(spec),
            None => self.devices.push(Device {
                id: DeviceKind::Battery.id().into(),
                name: DeviceKind::Battery.name().into(),
                enabled: true,
                spec: DeviceSpec::Battery(spec),
            }),
        }
    }

    /// The automation settings with every household fact taken from the list.
    /// A load with no device isn't planned.
    pub fn apply(&self, mut config: AutomationConfig) -> AutomationConfig {
        for kind in DeviceKind::SINGLE {
            match self.find(kind) {
                Some(device) => {
                    device.spec.write(&mut config);
                    kind.set_planned(&mut config, device.enabled);
                }
                None => kind.set_planned(&mut config, false),
            }
        }
        config
    }

    /// Takes edits made through the settings forms back into the devices
    /// that exist. It never adds or removes a device.
    pub fn absorb(&mut self, config: &AutomationConfig) {
        for device in &mut self.devices {
            let kind = device.spec.kind();
            if kind == DeviceKind::Appliance {
                continue;
            }
            let kept_battery = match &device.spec {
                DeviceSpec::Battery(spec) => Some((spec.source, spec.nominal_v)),
                _ => None,
            };
            device.spec = kind.spec_from(config);
            if let (DeviceSpec::Battery(spec), Some((source, nominal_v))) = (&mut device.spec, kept_battery) {
                spec.source = source;
                spec.nominal_v = nominal_v;
            }
            device.enabled = kind.planned(config);
        }
    }

    pub fn appliances(&self) -> Vec<Appliance> {
        self.devices
            .iter()
            .filter(|device| device.enabled)
            .filter_map(|device| match &device.spec {
                DeviceSpec::Appliance(spec) => Some(Appliance {
                    name: device.name.clone(),
                    watts: spec.watts,
                    minutes: spec.minutes,
                }),
                _ => None,
            })
            .collect()
    }

    /// Replaces the active appliances with `list`, keeping each one's id and
    /// any that are switched off.
    pub fn set_appliances(&mut self, list: &[Appliance]) {
        let mut kept: Vec<Device> = Vec::new();
        for appliance in list {
            let existing = self.devices.iter().find(|device| {
                device.spec.kind() == DeviceKind::Appliance && device.name.trim().eq_ignore_ascii_case(appliance.name.trim())
            });
            let id = existing.map_or_else(|| self.next_appliance_id(&kept), |device| device.id.clone());
            kept.push(Device {
                id,
                name: appliance.name.trim().to_string(),
                enabled: true,
                spec: DeviceSpec::Appliance(ApplianceSpec { watts: appliance.watts, minutes: appliance.minutes }),
            });
        }
        self.devices
            .retain(|device| device.spec.kind() != DeviceKind::Appliance || !device.enabled);
        self.devices.retain(|device| !kept.iter().any(|new| new.id == device.id));
        self.devices.extend(kept);
    }

    fn next_appliance_id(&self, pending: &[Device]) -> String {
        let next = self
            .devices
            .iter()
            .chain(pending)
            .filter_map(|device| device.id.strip_prefix("appliance-")?.parse::<u32>().ok())
            .max()
            .map_or(1, |highest| highest + 1);
        format!("appliance-{next}")
    }

    pub fn add(&mut self, kind: DeviceKind, name: &str, appliance: Option<ApplianceSpec>) -> Result<Device, String> {
        self.add_with(kind, name, appliance, true)
    }

    pub fn add_plain_appliance(&mut self, name: &str, spec: ApplianceSpec) -> Result<Device, String> {
        self.add_with(DeviceKind::Appliance, name, Some(spec), false)
    }

    fn add_with(&mut self, kind: DeviceKind, name: &str, appliance: Option<ApplianceSpec>, reserve_loads: bool) -> Result<Device, String> {
        let device = if kind == DeviceKind::Appliance {
            let name = appliance_name(name, reserve_loads)?;
            if self.devices.iter().any(|device| device.name.trim().eq_ignore_ascii_case(&name)) {
                return Err(format!("{name} is already in the list."));
            }
            let spec = appliance.unwrap_or_default();
            if !(10.0..=10_000.0).contains(&spec.watts) {
                return Err("Its power should be between 10 and 10,000 W.".into());
            }
            Device { id: self.next_appliance_id(&[]), name, enabled: true, spec: DeviceSpec::Appliance(spec) }
        } else {
            if self.find(kind).is_some() {
                return Err(format!("There is already a {} in the list.", kind.name().to_lowercase()));
            }
            let name = name.trim();
            Device {
                id: kind.id().into(),
                name: if name.is_empty() { kind.name().into() } else { name.into() },
                enabled: true,
                spec: kind.spec_from(&AutomationConfig::fresh()),
            }
        };
        self.devices.push(device.clone());
        Ok(device)
    }

    /// Renames or switches a device on or off; an appliance's power and
    /// minutes change here too. Other settings go through the forms.
    pub fn update(&mut self, changed: &Device) -> Result<(), String> {
        self.update_with(changed, true)
    }

    pub fn update_plain_appliance(&mut self, changed: &Device) -> Result<(), String> {
        self.update_with(changed, false)
    }

    fn update_with(&mut self, changed: &Device, reserve_loads: bool) -> Result<(), String> {
        let others_have_name = self.devices.iter().any(|device| {
            device.id != changed.id && device.name.trim().eq_ignore_ascii_case(changed.name.trim())
        });
        let device = self
            .devices
            .iter_mut()
            .find(|device| device.id == changed.id)
            .ok_or("That device is no longer in the list.")?;
        let kind = device.spec.kind();
        if changed.spec.kind() != kind {
            return Err("A device can't change its kind.".into());
        }
        if kind == DeviceKind::Appliance {
            let name = appliance_name(&changed.name, reserve_loads)?;
            if others_have_name {
                return Err(format!("{name} is already in the list."));
            }
            if let DeviceSpec::Appliance(spec) = &changed.spec {
                if !(10.0..=10_000.0).contains(&spec.watts) {
                    return Err("Its power should be between 10 and 10,000 W.".into());
                }
            }
            device.name = name;
            device.spec = changed.spec.clone();
        } else if !changed.name.trim().is_empty() {
            device.name = changed.name.trim().chars().take(40).collect();
        }
        if kind.removable() {
            device.enabled = changed.enabled;
        }
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Result<Device, String> {
        let index = self
            .devices
            .iter()
            .position(|device| device.id == id)
            .ok_or("That device is no longer in the list.")?;
        if !self.devices[index].spec.kind().removable() {
            return Err("The inverter and battery can't be removed.".into());
        }
        Ok(self.devices.remove(index))
    }

    pub fn has_loads(&self) -> bool {
        self.devices.iter().any(|device| device.spec.kind().removable())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn house_config() -> AutomationConfig {
        AutomationConfig {
            enabled: true,
            dry_run: false,
            pv_array_watts: 3000.0,
            capacity_ah: 99.0,
            geyser_esp32_host: "geyser.local".into(),
            geyser_auto_control: true,
            geyser_daily_on: false,
            hotplate_enabled: false,
            ev_ble_mac: "AA:BB:CC:DD:EE:FF".into(),
            ev_check_minute: 645,
            water_run_minutes: 40,
            ..AutomationConfig::default()
        }
    }

    #[test]
    fn a_seeded_list_gives_back_the_same_automation_settings() {
        let config = house_config();
        let household = Household::seed(&config, &[], true);
        assert_eq!(household.apply(AutomationConfig::default()), AutomationConfig { enabled: false, dry_run: true, ..config.clone() });
        assert_eq!(household.apply(config.clone()), config);
        assert_eq!(household.devices.len(), 6);
        assert!(!household.find(DeviceKind::Hotplate).unwrap().enabled);
    }

    #[test]
    fn a_fresh_install_starts_with_only_the_inverter_and_battery() {
        let household = Household::seed(&AutomationConfig::default(), &[], false);
        let kinds: Vec<DeviceKind> = household.devices.iter().map(|device| device.spec.kind()).collect();
        assert_eq!(kinds, [DeviceKind::Inverter, DeviceKind::Battery]);
        let config = household.apply(AutomationConfig::default());
        assert!(!config.geyser_enabled && !config.water_reminder_enabled && !config.ev_enabled && !config.hotplate_enabled);
    }

    fn planned(config: &AutomationConfig) -> [bool; 4] {
        [config.geyser_enabled, config.water_reminder_enabled, config.ev_enabled, config.hotplate_enabled]
    }

    #[test]
    fn a_fresh_install_plans_nothing_until_each_device_is_added() {
        let fresh = AutomationConfig::from_saved(None);
        let mut household = Household::seed_with_saved_battery(fresh.clone(), &[], false, false);
        assert_eq!(planned(&household.apply(fresh.clone())), [false; 4]);
        assert!(!household.has_loads());

        household.add(DeviceKind::Geyser, "", None).unwrap();
        let config = household.apply(fresh.clone());
        assert_eq!(planned(&config), [true, false, false, false]);
        assert!(config.geyser_esp32_host.is_empty() && !config.geyser_auto_control);

        household.add(DeviceKind::Scooter, "", None).unwrap();
        household.add(DeviceKind::Hotplate, "", None).unwrap();
        household.add(DeviceKind::WaterMotor, "", None).unwrap();
        let config = household.apply(fresh);
        assert_eq!(planned(&config), [true; 4]);
        assert!(config.ev_ble_name.is_empty(), "a new scooter has no Bluetooth name until it is set up");
    }

    #[test]
    fn switching_a_new_device_off_keeps_it_unplanned() {
        let fresh = AutomationConfig::from_saved(None);
        let mut household = Household::seed(&fresh, &[], false);
        let mut hotplate = household.add(DeviceKind::Hotplate, "", None).unwrap();
        hotplate.enabled = false;
        household.update(&hotplate).unwrap();
        assert!(!household.apply(fresh).hotplate_enabled);
    }

    #[test]
    fn an_existing_install_keeps_its_devices_and_their_settings() {
        let saved = serde_json::json!({
            "enabled": true,
            "dry_run": false,
            "geyser_enabled": true,
            "geyser_esp32_host": "192.168.1.100",
            "geyser_auto_control": true,
            "hotplate_enabled": true,
            "water_reminder_enabled": true,
            "ev_enabled": true,
            "ev_ble_name": "SCOOTER-1",
        });
        let config = AutomationConfig::from_saved(Some(saved));
        let household = Household::seed_with_saved_battery(config.clone(), &[], true, true);
        assert_eq!(household.devices.len(), 6);
        assert!(household.devices.iter().all(|device| device.enabled));
        assert_eq!(household.apply(config.clone()), config);
        let applied = household.apply(AutomationConfig::from_saved(None));
        assert_eq!((applied.ev_ble_name.as_str(), applied.geyser_esp32_host.as_str()), ("SCOOTER-1", "192.168.1.100"));
        assert_eq!(planned(&applied), [true; 4]);
    }

    #[test]
    fn an_existing_install_whose_file_predates_the_flags_still_plans_everything() {
        let config = AutomationConfig::from_saved(Some(serde_json::json!({ "enabled": true, "capacity_ah": 100.0 })));
        let household = Household::seed(&config, &[], true);
        assert_eq!(planned(&household.apply(config)), [true; 4]);
    }

    #[test]
    fn form_edits_are_absorbed_into_existing_devices_only() {
        let mut household = Household::seed(&house_config(), &[], true);
        household.remove("scooter").unwrap();
        let edited = AutomationConfig { geyser_tank_litres: 80.0, ev_enabled: true, ev_charger_watts: 900.0, ..household.apply(house_config()) };
        household.absorb(&edited);
        let config = household.apply(edited);
        assert_eq!(config.geyser_tank_litres, 80.0);
        assert!(!config.ev_enabled, "a removed scooter stays unplanned");
        assert!(household.find(DeviceKind::Scooter).is_none());
    }

    #[test]
    fn appliances_keep_their_ids_and_learned_minutes() {
        let kettle = Appliance { name: "Kettle".into(), watts: 1500.0, minutes: None };
        let iron = Appliance { name: "Iron".into(), watts: 1000.0, minutes: Some(20.0) };
        let mut household = Household::seed(&AutomationConfig::default(), &[kettle.clone(), iron.clone()], false);
        let kettle_id = household.devices.iter().find(|device| device.name == "Kettle").unwrap().id.clone();
        household.set_appliances(&[Appliance { minutes: Some(6.0), ..kettle }, iron]);
        let kettle_device = household.devices.iter().find(|device| device.name == "Kettle").unwrap();
        assert_eq!(kettle_device.id, kettle_id);
        assert_eq!(household.appliances().len(), 2);
        assert_eq!(household.appliances()[0].minutes, Some(6.0));
        household.set_appliances(&[]);
        assert!(household.appliances().is_empty());
    }

    #[test]
    fn adding_checks_kinds_names_and_power() {
        let mut household = Household::seed(&AutomationConfig::default(), &[], false);
        let geyser = household.add(DeviceKind::Geyser, "", None).unwrap();
        assert_eq!((geyser.id.as_str(), geyser.name.as_str()), ("geyser", "Geyser"));
        assert!(household.add(DeviceKind::Geyser, "", None).is_err());
        assert!(household.add(DeviceKind::Appliance, "Motor pump", Some(ApplianceSpec { watts: 700.0, minutes: None })).is_err());
        assert!(household.add(DeviceKind::Appliance, "Kettle", Some(ApplianceSpec { watts: 2.0, minutes: None })).is_err());
        let kettle = household.add(DeviceKind::Appliance, "Kettle", Some(ApplianceSpec { watts: 1500.0, minutes: None })).unwrap();
        assert_eq!(kettle.id, "appliance-1");
        assert!(household.add(DeviceKind::Appliance, "kettle", Some(ApplianceSpec { watts: 1500.0, minutes: None })).is_err());
        assert!(household.remove("inverter").is_err());
        assert!(household.apply(AutomationConfig::default()).geyser_enabled);
    }

    /// `SOLARHUB_AUTOMATION_JSON=<path to automation.json> cargo test -- --ignored`
    #[test]
    #[ignore]
    fn a_real_saved_setup_survives_the_copy() {
        let path = std::env::var("SOLARHUB_AUTOMATION_JSON").expect("set SOLARHUB_AUTOMATION_JSON");
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let config: AutomationConfig = serde_json::from_value(saved["config"].clone()).unwrap();
        let appliances: Vec<Appliance> = serde_json::from_value(saved["appliances"].clone()).unwrap_or_default();
        let household = Household::seed(&config, &appliances, true);
        assert_eq!(household.apply(config.clone()), config);
        assert_eq!(household.appliances(), appliances);
        let written = serde_json::to_value(&config).unwrap();
        for (key, value) in saved["config"].as_object().unwrap() {
            assert_eq!(&written[key], value, "{key} changed when read and written back");
        }
    }

    #[test]
    fn a_saved_household_without_a_battery_source_reads_as_bluetooth() {
        let legacy = serde_json::json!({
            "devices": [
                { "id": "inverter", "name": "Home inverter", "enabled": true, "spec": { "kind": "inverter" } },
                { "id": "battery", "name": "Battery", "enabled": true, "spec": { "kind": "battery", "capacity_ah": 120.0 } },
            ]
        });
        let household: Household = serde_json::from_value(legacy).unwrap();
        let battery = household.battery();
        assert_eq!(battery.source, BatterySource::Ble);
        assert_eq!(battery.capacity_ah, 120.0);
        assert_eq!(battery.nominal_v, 25.6);
        assert_eq!(household.apply(AutomationConfig::default()).battery_source, BatterySource::Ble);
    }

    #[test]
    fn seeding_from_a_saved_automation_setup_gives_bluetooth() {
        let saved = serde_json::json!({ "enabled": true, "capacity_ah": 100.0, "geyser_enabled": true });
        let config: AutomationConfig = serde_json::from_value(saved).unwrap();
        let household = Household::seed(&config, &[], true);
        assert_eq!(household.battery_source(), BatterySource::Ble);
    }

    #[test]
    fn seeding_from_a_saved_bluetooth_device_gives_bluetooth() {
        let household = Household::seed_with_saved_battery(AutomationConfig::default(), &[], false, true);
        assert_eq!(household.battery_source(), BatterySource::Ble);
        let chosen = AutomationConfig { battery_source: BatterySource::Inverter, ..AutomationConfig::default() };
        assert_eq!(Household::seed_with_saved_battery(chosen, &[], false, true).battery_source(), BatterySource::Inverter);
    }

    #[test]
    fn a_fresh_install_has_no_battery_source() {
        let household = Household::seed_with_saved_battery(AutomationConfig::default(), &[], false, false);
        assert_eq!(household.battery_source(), BatterySource::Unset);
        assert_eq!(household.battery().nominal_v, 25.6);
        assert_eq!(household.apply(AutomationConfig::default()).battery_source, BatterySource::Unset);
    }

    #[test]
    fn form_saves_keep_the_chosen_battery_source() {
        let mut household = Household::seed(&house_config(), &[], true);
        household.set_battery(BatterySpec { capacity_ah: 150.0, source: BatterySource::Inverter, nominal_v: 51.2 });
        let form = AutomationConfig { capacity_ah: 140.0, battery_source: BatterySource::Ble, battery_nominal_v: 25.6, ..house_config() };
        household.absorb(&form);
        let battery = household.battery();
        assert_eq!((battery.source, battery.nominal_v, battery.capacity_ah), (BatterySource::Inverter, 51.2, 140.0));
        let config = household.apply(form);
        assert_eq!((config.battery_source, config.battery_nominal_v), (BatterySource::Inverter, 51.2));
    }

    #[test]
    fn battery_values_are_clamped() {
        let mut spec = BatterySpec { capacity_ah: -5.0, source: BatterySource::Ble, nominal_v: 1000.0 };
        spec.clamp();
        assert_eq!((spec.capacity_ah, spec.nominal_v), (1.0, 120.0));
    }

    #[test]
    fn the_list_round_trips_through_json() {
        let household = Household::seed(&house_config(), &[Appliance { name: "Kettle".into(), watts: 1500.0, minutes: Some(6.0) }], true);
        let json = serde_json::to_value(&household).unwrap();
        assert_eq!(json["devices"][2]["spec"]["kind"], "geyser");
        assert_eq!(serde_json::from_value::<Household>(json).unwrap(), household);
    }
}
