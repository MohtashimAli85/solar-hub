import { invoke, mirrorTimerToPhone } from "./transport";
import type {
  AiAutomationStatus,
  AiProviderEntry,
  AiProviderInput,
  AiProviderModelsResult,
  AiProviderTestResult,
  ApplianceSpec,
  AppSettings,
  AutomationConfig,
  AutomationDecision,
  AutomationInsights,
  AutomationStatus,
  GeyserTopups,
  BatteryReading,
  LivePoint,
  LocalStatus,
  BatterySetup,
  BatterySetupInput,
  BatterySnapshot,
  BatterySource,
  BatteryTestResult,
  ConnectionStatus,
  DeviceDetails,
  SolarDevice,
  DeviceKind,
  ApplianceList,
  Household,
  HouseholdDevice,
  DiscoveredDevice,
  EnergySummary,
  GeyserBoost,
  GeyserButton,
  GeyserJob,
  GeyserRemoteStatus,
  MeterInfo,
  MeterNumber,
  RemoteStatus,
  InverterSettings,
  InverterSnapshot,
  LoadEdit,
  SavedBleDevice,
  ScooterReading,
  SolarSettingsInput,
  Source,
  SolarOutlook,
  WatchPowerAccount,
  WatchPowerSunLoads,
  WatchLoad,
  WatchLoadMark,
  LoadKind,
  WatchPowerDevice,
  WatchPowerReading,
  TuyaCloudDevice,
  TuyaCloudScene,
  TuyaDeviceEnergy,
  TuyaDeviceState,
  TuyaLogEntry,
  TuyaSchedule,
  TuyaView,
  TimedControl,
  QuitPrompt,
  TimedKind,
  TimedRequest,
} from "./types";

// — Battery (BLE) —

export const scanBmsDevices = () => invoke<DiscoveredDevice[]>("scan_bms_devices");

export const getBatteryState = () => invoke<BatterySnapshot | null>("get_battery_state");

export const getBatteryConnection = () => invoke<ConnectionStatus>("get_battery_connection");

export const connectBmsDevice = (deviceId: string) =>
  invoke<void>("connect_bms_device", { deviceId });

export const disconnectBmsDevice = () => invoke<void>("disconnect_bms_device");

export const forgetSavedBms = () => invoke<void>("forget_saved_bms");

export const reconnectSavedBms = () => invoke<void>("reconnect_saved_bms");

export const getSavedBmsDevice = () => invoke<SavedBleDevice | null>("get_saved_bms_device");

export const setSavedBmsDevice = (deviceId: string, deviceName: string) =>
  invoke<void>("set_saved_bms_device", { deviceId, deviceName });

export const getBatteryReading = () => invoke<BatteryReading | null>("get_battery_reading");

export const getBatterySetup = () => invoke<BatterySetup>("get_battery_setup");

export const setBatterySetup = (setup: BatterySetupInput) => invoke<BatterySetup>("set_battery_setup", { setup });

export const testBatterySource = (source: BatterySource) => invoke<BatteryTestResult>("test_battery_source", { source });

// — Inverter (Solar) —

export const getInverterSnapshot = () => invoke<InverterSnapshot>("get_inverter_snapshot");

export const getInverterSettings = () =>
  invoke<InverterSettings>("get_inverter_settings", { deviceId: null });

export const setOutputPriority = (mode: string) =>
  invoke<InverterSettings>("set_output_priority", { mode, deviceId: null });

export const setChargerPriority = (mode: string) =>
  invoke<InverterSettings>("set_charger_priority", { mode, deviceId: null });

export const setAcInputRange = (enabled: boolean) =>
  invoke<InverterSettings>("set_ac_input_range", { enabled, deviceId: null });

export const setGridFeedIn = (enabled: boolean) =>
  invoke<InverterSettings>("set_grid_feed_in", { enabled, deviceId: null });

export const setSmartLoad = (enabled: boolean) =>
  invoke<InverterSettings>("set_smart_load", { enabled, deviceId: null });

export const setLowBatteryCutoffVoltage = (value: number) =>
  invoke<InverterSettings>("set_low_battery_cutoff_voltage", { value, deviceId: null });

export const setHighCutoffVoltage = (value: number) =>
  invoke<InverterSettings>("set_high_cutoff_voltage", { value, deviceId: null });

export const setLowDcCutoffSoc = (value: number) =>
  invoke<InverterSettings>("set_low_dc_cutoff_soc", { value, deviceId: null });

export const setMaxTotalChargeCurrent = (value: number) =>
  invoke<InverterSettings>("set_max_total_charge_current", { value, deviceId: null });

export const setMaxUtilityChargeCurrent = (value: number) =>
  invoke<InverterSettings>("set_max_utility_charge_current", { value, deviceId: null });

export const getDeviceDetails = () =>
  invoke<DeviceDetails>("get_device_details", { deviceId: null });

export const getSolarSettings = () => invoke<AppSettings>("get_solar_settings");

export const updateSolarSettings = (input: SolarSettingsInput) =>
  invoke<AppSettings>("update_solar_settings", { input });

export const findSolarDevices = (userId: string, password?: string, timeZone?: string) =>
  invoke<SolarDevice[]>("find_solar_devices", { userId, password: password || null, timeZone: timeZone || null });

export const fillSiteFromStation = (stationId: string) =>
  invoke<AppSettings>("fill_site_from_station", { stationId });

// — Sources —

export const getSources = () => invoke<Source[]>("get_sources");

export const getLocalStatus = () => invoke<LocalStatus>("get_local_status");

export const getLocalHistory = () => invoke<LivePoint[]>("get_local_history");

export const saveLocalSettings = (enabled: boolean, dongleIp: string, shareKey?: string) =>
  invoke<LocalStatus>("save_local_settings", { enabled, dongleIp, shareKey });

export const getWatchpowerReading = (sn: string, fresh = false) =>
  invoke<WatchPowerReading>("get_watchpower_reading", { sn, fresh });

export const getWatchpowerOutlook = (sn: string, refresh = false) =>
  invoke<SolarOutlook>("get_watchpower_outlook", { sn, refresh });

export const getWatchpowerSunLoads = (sn: string) => invoke<WatchPowerSunLoads>("get_watchpower_sun_loads", { sn });

export const getWatchpowerLoads = (sn: string) => invoke<WatchLoad[]>("get_watchpower_loads", { sn });

export const saveWatchpowerLoad = (sn: string, load: WatchLoad) => invoke<WatchLoad[]>("save_watchpower_load", { sn, load });

export const removeWatchpowerLoad = (sn: string, kind: LoadKind) => invoke<WatchLoad[]>("remove_watchpower_load", { sn, kind });

export const markWatchpowerLoad = (sn: string, kind: LoadKind, mark: WatchLoadMark | null) =>
  invoke<void>("mark_watchpower_load", { sn, kind, mark });

export const getWatchpowerAppliances = () => invoke<ApplianceList>("get_watchpower_appliances");

export const addWatchpowerAppliance = (name: string, appliance: ApplianceSpec) =>
  invoke<ApplianceList>("add_watchpower_appliance", { name, appliance });

export const updateWatchpowerAppliance = (device: HouseholdDevice) =>
  invoke<ApplianceList>("update_watchpower_appliance", { device });

export const removeWatchpowerAppliance = (id: string) => invoke<ApplianceList>("remove_watchpower_appliance", { id });

export const setWatchpowerPanelWatts = (sn: string, watts: number | null) =>
  invoke<void>("set_watchpower_panel_watts", { sn, watts });

export const getHousehold = () => invoke<Household>("get_household");

export const addDevice = (kind: DeviceKind, name: string, appliance: ApplianceSpec | null = null) =>
  invoke<Household>("add_device", { kind, name, appliance });

export const updateDevice = (device: HouseholdDevice) => invoke<Household>("update_device", { device });

export const removeDevice = (id: string) => invoke<Household>("remove_device", { id });

export const copyProductionDevices = () => invoke<Household>("copy_production_devices");

export const hideWatchpowerDevice = (sn: string) => invoke<void>("hide_watchpower_device", { sn });

export const showWatchpowerDevice = (sn: string) => invoke<void>("show_watchpower_device", { sn });

export const removeWatchpowerAccount = () => invoke<WatchPowerAccount>("remove_watchpower_account");

export const removeSolarAccount = () => invoke<AppSettings>("remove_solar_account");

export const getWatchpowerAccount = () => invoke<WatchPowerAccount>("get_watchpower_account");

export const saveWatchpowerAccount = (user: string, password: string | null) =>
  invoke<WatchPowerAccount>("save_watchpower_account", { user, password });

export const findWatchpowerDevices = (user: string, password: string | null) =>
  invoke<WatchPowerDevice[]>("find_watchpower_devices", { user, password });

// — Automation —

export const getAutomationStatus = () => invoke<AutomationStatus>("get_automation_status");

export const getAutomationConfig = () =>
  invoke<AutomationConfig>("get_automation_config");

export const updateAutomationConfig = (config: AutomationConfig) =>
  invoke<AutomationConfig>("update_automation_config", { config });

export const getGeyserTopups = () => invoke<GeyserTopups>("get_geyser_topups");

export const setGeyserTopups = (topups: GeyserTopups) =>
  invoke<GeyserTopups>("set_geyser_topups", { topups });

export const getGeyserBoost = () => invoke<GeyserBoost>("get_geyser_boost");

export const saveGeyserBoost = (settings: GeyserBoost) => invoke<unknown>("save_geyser_boost", { settings });

export const resumeGeyser = () => invoke<unknown>("resume_geyser");

export const forceAutomationCheck = () => invoke<void>("force_automation_check");
export const releaseModeHold = () => invoke<void>("release_mode_hold");

export const refreshForecast = () => invoke<void>("refresh_forecast");

export const getAutomationInsights = () => invoke<AutomationInsights>("get_automation_insights");

export const getAutomationDecisions = (limit: number) =>
  invoke<AutomationDecision[]>("get_automation_decisions", { limit });

export const openRecordsFolder = () => invoke<void>("open_records_folder");

export const sendTestNotification = () => invoke<void>("send_test_notification");

export const markWaterDone = () => invoke<AutomationStatus>("mark_water_done");

export const markGeyserDone = () => invoke<AutomationStatus>("mark_geyser_done");

export const answerGeyserCloudy = (onNow: boolean) => invoke<AutomationStatus>("answer_geyser_cloudy", { onNow });

export const skipScooterToday = () => invoke<AutomationStatus>("skip_scooter_today");

export const editLoad = (edit: LoadEdit) => invoke<AutomationStatus>("edit_load", { edit });

export const answerLoadsQuestion = (yes: boolean) => invoke<AutomationStatus>("answer_loads_question", { yes });
export const nameLoad = (name: string) => invoke<AutomationStatus>("name_load", { name });

export const hotplateDone = () => invoke<AutomationStatus>("hotplate_done");

export const skipHotplateToday = () => invoke<AutomationStatus>("skip_hotplate_today");

export const readScooterNow = (powerCycle: boolean) => invoke<ScooterReading>("read_scooter_now", { powerCycle });

export const getGeyserRemote = () => invoke<GeyserRemoteStatus>("get_geyser_remote");
export const getGeyserJobs = () => invoke<GeyserJob[]>("get_geyser_jobs");

export const pressGeyserButton = (name: GeyserButton) => invoke<void>("press_geyser_button", { name });
const keptAwake = <T>(started: Promise<T>) =>
  started.then((value) => {
    mirrorTimerToPhone();
    return value;
  });
export const switchGeyser = (watts: number | null, minutes: number | null = null) => {
  const pressed = invoke<void>("switch_geyser", { watts, minutes });
  return minutes === null ? pressed : keptAwake(pressed);
};
export const startTimed = (request: TimedRequest) => keptAwake(invoke<TimedControl>("start_timed", { request }));
export const stopTimed = (control: TimedKind) => invoke<void>("stop_timed", { control });
export const toggleGeyserElement = (name: "800" | "1200") => invoke<void>("toggle_geyser_element", { name });
const withSn = (args: Record<string, unknown>, sn?: string) => (sn === undefined ? args : { ...args, sn });

export const getEnergySummary = (sn?: string) => invoke<EnergySummary>("get_energy_summary", withSn({}, sn));

export const setBillReading = (day: number, time: string, sn?: string) =>
  invoke<EnergySummary>("set_bill_reading", withSn({ day, time }, sn));

export const setActiveMeter = (meter: MeterNumber, at: string | null, sn?: string) =>
  invoke<EnergySummary>("set_active_meter", withSn({ meter, at }, sn));

export const assignMeterRange = (from: string, to: string, meter: MeterNumber, sn?: string) =>
  invoke<EnergySummary>("assign_meter_range", withSn({ from, to, meter }, sn));

export const removeMeterAssignment = (from: string, sn?: string) =>
  invoke<EnergySummary>("remove_meter_assignment", withSn({ from }, sn));

export const setMeters = (meters: MeterInfo[], sn?: string) => invoke<EnergySummary>("set_meters", withSn({ meters }, sn));

export const saveMeterReadings = (
  baseAt: string | null,
  base: Record<number, number>,
  at: string | null,
  values: Record<number, number>,
  sn?: string,
) => invoke<EnergySummary>("save_meter_readings", withSn({ baseAt, base, at, values }, sn));

export const saveLastBillUnits = (start: string | null, values: Record<number, number>, sn?: string) =>
  invoke<EnergySummary>("save_last_bill_units", withSn({ start, values }, sn));

export const setBillRates = (fpa: number, qtr: number, adjustment: number, sn?: string) =>
  invoke<EnergySummary>("set_bill_rates", withSn({ fpa, qtr, adjustment }, sn));

export const removeMeterReading = (at: string, sn?: string) =>
  invoke<EnergySummary>("remove_meter_reading", withSn({ at }, sn));

export const setStandbyWatts = (watts: number, sn?: string) =>
  invoke<EnergySummary>("set_standby_watts", withSn({ watts }, sn));

export const setMeterAlert = (units: number | null, sn?: string) =>
  invoke<EnergySummary>("set_meter_alert", withSn({ units }, sn));

// — Phone access —

export const getRemoteStatus = () => invoke<RemoteStatus>("get_remote_status");

export const setRemoteEnabled = (enabled: boolean) => invoke<RemoteStatus>("set_remote_enabled", { enabled });

export const regenerateRemotePin = () => invoke<RemoteStatus>("regenerate_remote_pin");

export const removeRemotePhone = (id: string) => invoke<RemoteStatus>("remove_remote_phone", { id });

export const getAiProviders = () => invoke<AiProviderEntry[]>("ai_providers_get");

export const saveAiProviders = (entries: AiProviderInput[]) => invoke<AiProviderEntry[]>("ai_providers_save", { entries });

export const reorderAiProviders = (ids: string[]) => invoke<AiProviderEntry[]>("ai_providers_reorder", { ids });

export const testAiProvider = (entry: AiProviderInput) => invoke<AiProviderTestResult>("ai_provider_test", { entry });

export const listAiProviderModels = (entry: AiProviderInput) => invoke<AiProviderModelsResult>("ai_provider_models", { entry });

export const getAiAutomationStatus = () => invoke<AiAutomationStatus>("ai_automation_status");

// — Tuya smart switches —

export const getTuya = () => invoke<TuyaView>("get_tuya");

export const saveTuyaAccount = (region: string, accessId: string, accessSecret: string | null, uid: string) =>
  invoke<TuyaView>("save_tuya_account", { region, accessId, accessSecret, uid });

export const removeTuyaAccount = () => invoke<TuyaView>("remove_tuya_account");

export const findTuyaDevices = () => invoke<TuyaCloudDevice[]>("find_tuya_devices");

export const addTuyaDevice = (id: string, name: string, watts: number | null) =>
  invoke<TuyaView>("add_tuya_device", { id, name, watts });

export const updateTuyaDevice = (id: string, name: string, watts: number | null, cutBelowSoc: number | null, cutOnOutage: boolean) =>
  invoke<TuyaView>("update_tuya_device", { id, name, watts, cutBelowSoc, cutOnOutage });

export const removeTuyaDevice = (id: string) => invoke<TuyaView>("remove_tuya_device", { id });

export const getTuyaStates = () => invoke<TuyaDeviceState[]>("get_tuya_states");

export const setTuyaSwitch = (id: string, on: boolean, minutes: number | null = null) =>
  invoke<void>("set_tuya_switch", { id, on, minutes });

export const cancelTuyaCountdown = (id: string) => invoke<void>("cancel_tuya_countdown", { id });

export const saveTuyaSchedule = (schedule: TuyaSchedule) => invoke<TuyaView>("save_tuya_schedule", { schedule });

export const removeTuyaSchedule = (id: string) => invoke<TuyaView>("remove_tuya_schedule", { id });

export const getTuyaNotes = () => invoke<Record<string, string>>("get_tuya_notes");

export const setTuyaPrice = (price: number | null) => invoke<TuyaView>("set_tuya_price", { price });

export const getTuyaEnergy = () => invoke<TuyaDeviceEnergy[]>("get_tuya_energy");

export const importTuyaEnergy = () => invoke<number>("import_tuya_energy");

export const findTuyaScenes = () => invoke<TuyaCloudScene[]>("find_tuya_scenes");

export const runTuyaScene = (homeId: string, sceneId: string, name: string) =>
  invoke<void>("run_tuya_scene", { homeId, sceneId, name });

export const getTuyaLog = () => invoke<TuyaLogEntry[]>("get_tuya_log");

export const getQuitPrompt = () => invoke<QuitPrompt | null>("get_quit_prompt");
export const quitDialogShown = (id: number) => invoke<void>("quit_dialog_shown", { id });
export const stayOpen = () => invoke<void>("stay_open");
export const quitAnyway = () => invoke<void>("quit_anyway");
export const makeSafeAndQuit = () => invoke<QuitPrompt | null>("make_safe_and_quit");
