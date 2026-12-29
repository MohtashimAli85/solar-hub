export interface DiscoveredDevice {
  id: string;
  name: string;
  rssi: number | null;
}

export interface SavedBleDevice {
  id: string;
  name: string;
}

export interface ConnectionStatus {
  connected: boolean;
  device_id: string | null;
  device_name: string | null;
  reconnecting: boolean;
}

export interface BatterySnapshot {
  device_id: string;
  device_name: string;
  voltage: number;
  current: number;
  remaining_capacity: number;
  rated_capacity: number;
  cycles: number;
  production_date: string;
  balance_status: number;
  protection_status: number;
  soc: number;
  fet_status: number;
  temperatures: number[];
  cell_voltages: number[];
  time_to_15_hours: number | null;
}

export type BatterySource = "unset" | "ble" | "inverter" | "none";

export type BatteryFreshness = "live" | "stale" | "connecting" | "unavailable";

export interface BatterySetup {
  source: BatterySource;
  capacity_ah: number | null;
  nominal_v: number;
  ble_device: SavedBleDevice | null;
}

export interface BatterySetupInput {
  source: BatterySource;
  capacity_ah: number | null;
  nominal_v: number;
}

export interface BatteryReading {
  kind: "ble" | "inverter" | "none";
  soc: number | null;
  volts: number | null;
  current_a: number | null;
  remaining_ah: number | null;
  rated_ah: number | null;
  captured_at: string | null;
  freshness: BatteryFreshness;
  has_current: boolean;
  fast_sampling: boolean;
}

export interface BatteryTestResult {
  ok: boolean;
  soc: number | null;
  volts: number | null;
  current_a: number | null;
  has_current: boolean;
  message: string;
}

export interface InverterSettings {
  output_source_priority: string;
  output_source_priority_value: number | null;
  charger_source_priority: string;
  charger_source_priority_value: number | null;
  ac_input_range: number | null;
  battery_power_limiting: number | null;
  low_battery_cutoff_voltage: number | null;
  high_cutoff_voltage: number | null;
  low_dc_cutoff_soc: number | null;
  max_total_charge_current: number | null;
  max_utility_charge_current: number | null;
  smart_load: number | null;
}

export type InverterFields = Record<string, unknown>;

export interface InverterSnapshot {
  device_id: string;
  fields: InverterFields;
  groups: unknown[];
  firing_alarms: unknown[];
  settings: InverterSettings | null;
  pv_panel_flow?: unknown;
  grid_flow?: unknown;
  load_flow?: unknown;
  energy_flow_stale?: boolean;
  grid?: GridStatus | null;
}

export type GridBasis = "battery_draw_in_solar_mode" | "ac_input" | "load_without_battery" | "unknown";

export interface GridStatus {
  on: boolean | null;
  basis: GridBasis;
  voltage: number | null;
  power_w: number | null;
}

export interface GeyserTopups {
  sun: boolean;
  evening: boolean;
}

export interface AutomationConfig {
  enabled: boolean;
  dry_run: boolean;
  check_interval_minutes: number;
  min_soc_percent: number;
  capacity_ah: number;
  sunrise_buffer_hours: number;
  night_start_hour: number;
  pv_array_watts: number;
  oven_boost_amps: number;
  smart_load_drain_amps: number;
  smart_load_drain_minutes: number;
  notifications_enabled: boolean;
  water_reminder_enabled: boolean;
  water_motor_watts: number;
  water_start_hour: number;
  water_end_hour: number;
  water_full_soc: number;
  water_cloudy_hour: number;
  water_cloudy_soc: number;
  water_repeat_minutes: number;
  water_run_minutes: number;
  day_low_soc: number;
  geyser_enabled: boolean;
  geyser_low_watts: number;
  geyser_high_watts: number;
  geyser_daily_kwh: number;
  geyser_winter_only: boolean;
  geyser_tank_litres: number;
  inverter_max_w: number;
  geyser_start_hour: number;
  geyser_end_hour: number;
  geyser_daily_on: boolean;
  geyser_daily_on_hour: number;
  geyser_esp32_host: string;
  geyser_auto_control: boolean;
  geyser_first_weekdays: number[];
  geyser_first_below_c: number;
  hotplate_enabled: boolean;
  hotplate_watts: number;
  hotplate_hours: number;
  hotplate_start_hour: number;
  hotplate_end_hour: number;
  hotplate_every_days: number;
  ev_enabled: boolean;
  ev_battery_kwh: number;
  ev_charger_watts: number;
  ev_daily_use_pct: number;
  ev_ble_name: string;
  ev_ble_mac: string;
  ev_power_cycle_reads: boolean;
  ev_daily_check: boolean;
  ev_check_minute: number;
  ev_no_charge_above_pct: number;
  ev_remind_minutes: number;
  grid_charge_enabled: boolean;
  grid_charge_max_soc: number;
  avoid_grid_charge_peak: boolean;
  peak_start_hour: number;
  peak_end_hour: number;
}

export type WaterPhase = "off" | "waiting" | "ready" | "done" | "missed";

export interface WaterStatus {
  phase: WaterPhase;
  note: string | null;
  spare_w: number | null;
  last_reminded_at: LocalDateTime | null;
}

export type LoadKind = "water" | "geyser" | "ev" | "hotplate";

export type LoadPhase = "off" | "waiting" | "ready" | "running" | "stop" | "done" | "skipped" | "ask";

export interface LoadRow {
  phase: LoadPhase;
  note: string | null;
  watts: number | null;
  from: LocalDateTime | null;
  until: LocalDateTime | null;
  running_w: number | null;
  running_since: LocalDateTime | null;
  last_reminded_at: LocalDateTime | null;
}

export interface GeyserStatus extends LoadRow {
  delivered_kwh: number;
  need_kwh: number;
  heated_at: LocalDateTime | null;
  auto: boolean;
  check: GeyserCheck | null;
  watch_until: LocalDateTime | null;
  elements: GeyserElements | null;
  asking_since: LocalDateTime | null;
  rainy_plan: boolean;
  now?: GeyserNow;
  held_off_until?: LocalDateTime | null;
  needs_answer?: boolean;
  run_until?: LocalDateTime | null;
  last_refusal?: { text: string; at: LocalDateTime } | null;
}

export interface GeyserNow {
  kind: "on" | "off" | "unsure";
  watts: number | null;
  hot: boolean;
  by: "app" | "family" | "remote" | "timer" | null;
  since: LocalDateTime | null;
}

export interface GeyserBoost {
  enabled: boolean;
  below_c: number;
}

export type ElementState = "heating" | "keep_warm" | "off";

export interface GeyserElements {
  low: ElementState;
  high: ElementState;
  unsure: boolean;
  why: string;
  at: LocalDateTime | null;
}

export interface GeyserCheck {
  action: string;
  sent_at: LocalDateTime;
  state: "checking" | "confirmed" | "not_confirmed";
  checked_at: LocalDateTime | null;
  note: string;
}

export type SocBasis = "read" | "live" | "estimated" | "full" | "set";

export type EditState = "on" | "off" | "done" | "hot";

export interface LoadEdit {
  load: LoadKind;
  state: EditState;
  watts: number | null;
  kwh: number | null;
  soc: number | null;
}

export type EvCharge = "yes" | "if_spare";

export interface EvStatus extends LoadRow {
  soc: number | null;
  soc_at: LocalDateTime | null;
  soc_basis: SocBasis | null;
  hours_to_full: number | null;
  decision: EvCharge | null;
  decision_reason: string | null;
  decision_model: string | null;
  reading: boolean;
  read_error: string | null;
  charge_check: string | null;
  charge_today: boolean | null;
  charge_rule: string | null;
  checked_at: LocalDateTime | null;
  check_failed: boolean;
}

export interface SunHour {
  at: LocalDateTime;
  sun_w: number;
  house_w: number;
  loads_w: number;
}

export interface HotplateStatus extends LoadRow {
  cooking_day: boolean;
  asking_w: number | null;
  asking_since: LocalDateTime | null;
}

export interface LoadSlot {
  kind: LoadKind;
  start: LocalDateTime;
  end: LocalDateTime;
  watts: number;
  partial: boolean;
  topped_up: boolean;
}

export type LoadsAiMode = "off" | "ai" | "fallback";

export interface LoadsAiStatus {
  mode: LoadsAiMode;
  at: LocalDateTime | null;
  reason: string | null;
  model: string | null;
  problems: string[];
}

export interface LoadsQuestion {
  text: string;
  at: LocalDateTime;
}

export interface Appliance {
  name: string;
  watts: number;
  minutes: number | null;
}

export interface OtherRun {
  name: string;
  watts: number;
  since: string;
}

export interface LoadsStatus {
  geyser: GeyserStatus;
  others: OtherRun[];
  unknown_w: number;
  appliances: Appliance[];
  ev: EvStatus;
  hotplate: HotplateStatus;
  water: LoadRow;
  geyser_first: string | null;
  question: LoadsQuestion | null;
  ai: LoadsAiStatus;
  sun_hours: SunHour[];
  tank_question: LocalDateTime | null;
  water_running_since: LocalDateTime | null;
  spare_kwh: number | null;
  sunset_target_soc: number | null;
  projected_sunset_soc: number | null;
  full_by: LocalDateTime | null;
  pv_ratio: number | null;
  plan: LoadSlot[];
  grid_now: boolean;
  grid_kwh: number | null;
  geyser_required: string | null;
}

export interface ScooterReading {
  soc: number | null;
  read_at: LocalDateTime;
  power_cycled: boolean;
  off_sent: boolean;
  state_before: string | null;
  state_on: string | null;
  state_after: string | null;
}

export type GeyserButton = "power" | "800" | "1200" | "up" | "down";

export interface GeyserRemoteStatus {
  ip: string | null;
  rssi: number | null;
  uptime_s: number | null;
  last_button: string | null;
  last_pressed_s_ago: number | null;
  last_heard: string | null;
  last_heard_s_ago: number | null;
}

export type GeyserJobKey = "800" | "1200" | "up" | "down" | "on" | "off";

export interface GeyserJob {
  key: GeyserJobKey;
  phase: "queued" | "working" | "done" | "note" | "failed";
  message: string;
}

export interface AutomationLastEvent {
  timestamp: string;
  message: string;
}

export type AutomationPhase =
  | "idle"
  | "day"
  | "night_deciding"
  | "night_verifying"
  | "night_on_battery"
  | "night_reserve"
  | "no_battery"
  | "user_hold"
  | "paused"
  | "blocked";

export type GridChargeState = "off" | "charging" | "waiting_for_grid" | "paused_peak" | "not_seen" | "failed";

export interface GridChargeStatus {
  state: GridChargeState;
  target_soc: number | null;
  since: LocalDateTime | null;
  until: LocalDateTime | null;
  rate_pct_per_hour: number | null;
  reason: string | null;
  text: string | null;
  charger_priority: number | null;
  simulated: boolean;
}

export type TimedKind = "grid_charge" | "output_mode" | "smart_load";

export interface TimedControl {
  control: TimedKind;
  value: string;
  started_at: LocalDateTime;
  minutes: number | null;
  minutes_left: number | null;
  ends_at: LocalDateTime | null;
  soc: number | null;
  estimate_at: LocalDateTime | null;
  paused: "grid_off" | null;
  restartable: boolean;
  state: "starting" | "running" | "ending" | "failed";
  message: string | null;
}

export interface QuitStep {
  label: string;
  state: "waiting" | "working" | "done" | "failed";
  note: string | null;
}

export interface QuitPrompt {
  id: number;
  items: string[];
  steps: QuitStep[];
  working: boolean;
}

export interface TimedRequest {
  control: TimedKind;
  value: string;
  minutes: number | null;
  soc: number | null;
}

export interface TimedDefaults {
  grid_soc: number;
  grid_minutes: number;
}

export interface AutomationStatus {
  ready?: boolean;
  enabled: boolean;
  ai_configured: boolean;
  dry_run: boolean;
  phase: AutomationPhase;
  mode_name: string | null;
  effective_mode: string | null;
  last_event: AutomationLastEvent | null;
  sunrise: string | null;
  sunset: string | null;
  blocked_reason: string | null;
  other_controller?: string | null;
  ai_reason: string | null;
  ai_model: string | null;
  reserve_soc: number | null;
  next_check_at: string | null;
  boost_until: string | null;
  boosts_tonight: number;
  history_nights: number;
  history_dir: string;
  water: WaterStatus;
  loads: LoadsStatus;
  grid_charge: GridChargeStatus;
  timed?: TimedControl[];
  timed_defaults?: TimedDefaults;
  usual_outages?: UsualOutage[];
  family_hold_until?: LocalDateTime | null;
}

export interface UsualOutage {
  from: string;
  until: string;
  days: number;
  of_days: number;
  keep_soc: number | null;
}

/** Local wall-clock time without a zone, e.g. "2026-09-26T21:05:00". */
export type LocalDateTime = string;

export interface SocPoint {
  at: LocalDateTime;
  soc: number;
}

export interface HourLoad {
  hour: number;
  load_w: number;
  nights: number;
}

export interface Outage {
  start: LocalDateTime;
  minutes: number;
  ongoing: boolean;
}

export interface DayOutlook {
  date: string;
  radiation_kwh_m2: number | null;
  sunshine_h: number | null;
  cloud_pct: number | null;
  rain_prob_pct: number | null;
}

export interface RecentDay {
  date: string;
  radiation_kwh_m2: number | null;
  max_soc: number | null;
  full_at: string | null;
}

export interface HourOutlook {
  at: LocalDateTime;
  cloud_pct: number | null;
  radiation_w_m2: number | null;
}

export interface PvPoint {
  at: LocalDateTime;
  watts: number;
}

export interface MeasuredPv {
  at: LocalDateTime;
  watts: number;
  held_back: boolean;
  house_w?: number;
  battery_w?: number;
  grid_w?: number;
}

export interface ForecastCheck {
  today_note: string | null;
  today_factor_pct: number | null;
  raw_today_pv: PvPoint[];
  next_day_scale_pct: number | null;
  confidence: "normal" | "reduced" | "low";
  reason: string | null;
}

export interface WeatherSummary {
  next_day: DayOutlook | null;
  recent_avg_radiation_kwh_m2: number | null;
  recent_days: RecentDay[];
  tonight_min_temp_c: number | null;
  recent_nights_min_temp_c: number | null;
  expected_pv_kwh_next_day: number | null;
  hours_until_sunset: HourOutlook[];
  today_pv: PvPoint[];
  today_measured: MeasuredPv[];
  forecast_check?: ForecastCheck | null;
  fetched_at: LocalDateTime | null;
}

export type ProjectionMethod = "pv_array" | "pv_headroom" | "charge_scaling" | "constant_charge" | "after_sunset";

export interface DayProjection {
  soc_now: number;
  soc_at_sunset: number;
  full_at: LocalDateTime | null;
  hours_of_sun_left: number;
  ah_to_full: number;
  charge_a: number;
  max_charge_a: number | null;
  method: ProjectionMethod;
}

export interface AutomationInsights {
  ready?: boolean;
  updated_at: LocalDateTime | null;
  window: "day" | "night" | null;
  sunrise: LocalDateTime | null;
  sunset: LocalDateTime | null;
  night_start: LocalDateTime | null;
  next_sunrise: LocalDateTime | null;
  soc: number | null;
  simulated_soc: number | null;
  floor_soc: number;
  reserve_soc: number | null;
  trajectory: SocPoint[];
  trajectory_is_preview: boolean;
  trajectory_basis: "history" | "current_load" | null;
  actual_soc: SocPoint[];
  reserve_eta: LocalDateTime | null;
  backup_hours: number | null;
  routine: {
    nights_with_data: number;
    typical: HourLoad[];
    tonight: HourLoad[];
    quiet_by: number | null;
  };
  weather: WeatherSummary | null;
  outages: Outage[];
  day: DayProjection | null;
  records: {
    dir: string;
    samples_this_month: number;
    decisions_this_month: number;
  };
  grid: GridStatus | null;
  smart_load: SmartLoadInsight | null;
}

export interface SmartLoadInsight {
  on: boolean | null;
  /** At night it goes on once the battery drain holds at or above this for trigger_minutes. 0 = never. */
  trigger_amps: number;
  trigger_minutes: number;
  /** The latest battery drain tonight. */
  drain_a: number | null;
  /** What the engine last set this window: true = on (heavy loads cut). */
  applied: boolean | null;
  /** Near morning with enough battery: off for the rest of the night. */
  released: boolean;
}

export interface AutomationDecision {
  at: LocalDateTime;
  window: "day" | "night";
  mode: string;
  reserve_soc: number | null;
  recheck_minutes: number | null;
  confidence: number | null;
  dry_run: boolean;
  applied: boolean;
  reason: string;
  model: string | null;
}

export interface AppSettings {
  user_id: string;
  station_id: string;
  device_id: string;
  device_name: string;
  time_zone: string;
  saved_ble_device_id: string;
  saved_ble_device_name: string;
  latitude: number | null;
  longitude: number | null;
  node_path: string;
}

export interface RemoteStatus {
  enabled: boolean;
  running: boolean;
  port: number;
  pin: string;
  urls: string[];
  paired_devices: number;
  phones: PairedPhone[];
  error: string | null;
}

export interface PairedPhone {
  id: string;
  name: string;
  paired_at: number | null;
  last_seen: number | null;
}

export interface SolarSettingsInput {
  user_id: string;
  station_id: string;
  device_id: string;
  device_name?: string;
  time_zone: string;
  password?: string;
  latitude?: number | null;
  longitude?: number | null;
  node_path?: string;
}

export interface SolarDevice {
  id: string;
  name: string;
  station_id: string;
  station_name: string;
  time_zone: string;
  rated_kw: number | null;
  online: boolean;
}

export interface DeviceDetails {
  is_online: boolean;
  rated_power: number | null;
  daily_produced_quantity: number | null;
  total_produced_quantity: number | null;
  state_dict: string | null;
  station_name: string | null;
  co2_emission_reduction: number | null;
  so2_emission_reduction: number | null;
  nox_emission_reduction: number | null;
}

export const OUTPUT_MODES: { value: string; label: string }[] = [
  { value: "0", label: "Solar" },
  { value: "1", label: "SBG" },
  { value: "2", label: "Utility" },
];

export const CHARGER_MODES: { value: string; label: string }[] = [
  { value: "0", label: "Solar" },
  { value: "1", label: "Solar or Utility" },
  { value: "2", label: "Solar only" },
];

export const TZ_PRESETS = [
  "Asia/Karachi",
  "UTC",
  "Asia/Calcutta",
  "Asia/Dubai",
  "Asia/Riyadh",
  "Asia/Kolkata",
];
export interface GridSplit {
  grid_kwh: number;
  meter1_kwh: number;
  meter2_kwh: number;
  unassigned_kwh: number;
  per_meter: Record<string, number>;
}

export interface DayUnits extends GridSplit {
  date: string;
  house_kwh: number;
  solar_kwh: number;
  battery_kwh: number;
  grid_off_minutes: number;
  data_hours: number;
  standby_kwh: number;
}

export interface HourUnits {
  hour: number;
  grid_kwh: number;
  house_kwh: number;
  solar_kwh: number;
  battery_kwh: number;
}

export interface BillPeriod {
  start: string;
  end: string;
  days_total: number;
  days_with_data: number;
  so_far: GridSplit;
  standby_kwh: number;
  log_hours: number;
  elapsed_hours: number;
  projected: GridSplit | null;
}

export type MeterNumber = number;

export interface MeterInfo {
  id: number;
  name: string | null;
}

export interface MeterAssignment {
  from: string;
  to: string;
  meter: MeterNumber;
}

export interface MeterBalance {
  target_kwh: number;
  switch_to: MeterNumber | null;
  switch_at: string | null;
  meter1_kwh: number;
  meter2_kwh: number;
  per_meter: Record<string, number>;
}

export interface MeterReading {
  at: string;
  meter1: number;
  meter2: number;
  values: Record<string, number>;
}

export interface BillRates {
  fpa_per_unit: number;
  qtr_per_unit: number;
  adjustment_per_unit: number;
}

export interface MeterBill {
  units: number;
  fpa_units: number;
  protected: boolean;
  energy: number;
  fixed: number;
  surcharges: number;
  taxes: number;
  fpa: number;
  total: number;
}

export interface BillEstimate {
  start: string;
  end: string;
  basis: "plan" | "pace";
  meter1: MeterBill;
  meter2: MeterBill;
  meters: { id: number; bill: MeterBill }[];
  total: number;
}

export interface PeriodSavings {
  start: string;
  end: string;
  partial: boolean;
  billed: boolean;
  coverage: number;
  units: number;
  units_without: number;
  bill: number;
  bill_without: number;
  saved: number;
}

export interface BilledUnits {
  start: string;
  meter1: number;
  meter2: number;
  values: Record<string, number>;
}

export interface MetersNow {
  start: MeterReading;
  latest: MeterReading;
  counted_kwh: number;
  factor: number;
  meter1_kwh: number;
  meter2_kwh: number;
  per_meter: Record<string, number>;
}

export interface EnergySummary {
  configured: boolean;
  today: DayUnits | null;
  today_hourly: HourUnits[];
  yesterday: DayUnits | null;
  recent_days: DayUnits[];
  first_data_date: string | null;
  bill: BillPeriod | null;
  previous_bill: BillPeriod | null;
  balance: MeterBalance | null;
  meters: MetersNow | null;
  readings: MeterReading[];
  opening_reading: MeterReading | null;
  latest_reading: MeterReading | null;
  previous_billed: BilledUnits | null;
  bill_rates: BillRates;
  expected_bill: BillEstimate | null;
  savings: PeriodSavings[];
  bill_reading_day: number;
  bill_reading_time: string;
  standby_w: number;
  configured_meters: MeterInfo[];
  meter_alert_units: number | null;
  active_meter: MeterNumber | null;
  active_since: string | null;
  assignments: MeterAssignment[];
  updated_at: string | null;
  error: string | null;
  backfill: { done: number; total: number } | null;
  records_dir: string;
}

export type SourceKind = "solar_of_things" | "watchpower";

export interface SourceDevice {
  id: string;
  name: string;
  online: boolean | null;
  status: string | null;
}

export interface Source {
  kind: SourceKind;
  name: string;
  configured: boolean;
  read_only: boolean;
  devices: SourceDevice[];
  hidden_devices: SourceDevice[];
  error: string | null;
}

export interface WatchPowerAccount {
  user: string;
  has_password: boolean;
}

export interface WatchPowerDevice {
  pn: string;
  sn: string;
  devcode: number;
  devaddr: number;
  alias: string;
  status: number;
  status_name: string;
  energy_today_kwh: number | null;
  energy_total_kwh: number | null;
}

export interface WatchPowerParam {
  id: string;
  name: string;
  value: string;
  unit: string;
}

export interface WatchPowerParamGroup {
  title: string;
  params: WatchPowerParam[];
}

export interface PvString {
  name: string;
  watts: number | null;
  volts: number | null;
}

export interface WatchPowerReading {
  device: WatchPowerDevice;
  read_at: string;
  data_time: string | null;
  data_age_minutes: number | null;
  stale: boolean;
  live: boolean;
  live_age_secs: number | null;
  live_alert: string | null;
  working_mode: string | null;
  output_priority: string | null;
  output_mode: number | null;
  charger_priority: string | null;
  pv_w: number | null;
  pv_strings: PvString[];
  load_w: number | null;
  load_percent: number | null;
  output_v: number | null;
  output_hz: number | null;
  grid_v: number | null;
  grid_hz: number | null;
  grid_on: boolean | null;
  battery_detected: boolean;
  battery_soc: number | null;
  battery_v: number | null;
  battery_charge_a: number | null;
  battery_discharge_a: number | null;
  rated_power_w: number | null;
  battery_rated_v: number | null;
  groups: WatchPowerParamGroup[];
}

export type DeviceKind = "inverter" | "battery" | "geyser" | "water_motor" | "scooter" | "hotplate" | "appliance";

export interface ApplianceSpec {
  watts: number;
  minutes: number | null;
}

export type DeviceSpec =
  | { kind: "inverter"; max_watts: number; pv_array_watts: number }
  | { kind: "battery"; capacity_ah: number }
  | { kind: "geyser"; [field: string]: unknown }
  | { kind: "water_motor"; [field: string]: unknown }
  | { kind: "scooter"; [field: string]: unknown }
  | { kind: "hotplate"; [field: string]: unknown }
  | ({ kind: "appliance" } & ApplianceSpec);

export interface HouseholdDevice {
  id: string;
  name: string;
  enabled: boolean;
  spec: DeviceSpec;
}

export interface Household {
  devices: HouseholdDevice[];
  can_copy_from_production: boolean;
}

export interface ApplianceList {
  devices: HouseholdDevice[];
}

export interface WatchLoad {
  kind: LoadKind;
  watts: number;
  minutes: number;
  enabled: boolean;
}

export type WatchLoadPhase = "ready" | "waiting" | "done" | "skipped" | "no_sun";

export type WatchLoadMark = "done" | "skipped";

export interface WatchLoadAdvice extends WatchLoad {
  phase: WatchLoadPhase;
  spare_w: number | null;
  from: LocalDateTime | null;
  until: LocalDateTime | null;
  note: string;
}

export interface WatchPowerSunLoads {
  sun_hours: SunHour[];
  appliances: HouseholdDevice[];
  loads: WatchLoadAdvice[];
}

export interface SolarOutlook {
  sunrise: LocalDateTime | null;
  sunset: LocalDateTime | null;
  panel_watts: number | null;
  expected: PvPoint[];
  measured: MeasuredPv[];
  fetched_at: LocalDateTime | null;
  location_set: boolean;
}

export interface AiProviderEntry {
  id: string;
  provider: string;
  model: string | null;
  baseUrl: string | null;
  hasKey: boolean;
}

export interface AiProviderInput {
  id: string | null;
  provider: string;
  model: string | null;
  baseUrl: string | null;
  apiKey: string | null;
}

export interface AiProviderTestResult {
  ok: boolean;
  message: string;
}

export interface AiProviderModelsResult {
  ok: boolean;
  models: string[];
  message: string;
}

export interface AiAutomationStatus {
  enabled: boolean;
  providers: number;
}

// — Tuya smart switches —

export interface TuyaDevice {
  id: string;
  name: string;
  switch_code: string;
  watts: number | null;
  cut_below_soc: number | null;
  cut_on_outage: boolean;
}

export interface TuyaSmartRule {
  min_soc: number;
  require_sun: boolean;
  latest_start: string | null;
}

export interface TuyaSchedule {
  id: string;
  device_id: string;
  enabled: boolean;
  time: string;
  /** 0 = Monday … 6 = Sunday; empty = every day. */
  days: number[];
  action: "on" | "off";
  duration_min: number | null;
  smart: TuyaSmartRule | null;
  last_run?: string | null;
}

export interface TuyaView {
  region: string;
  access_id: string;
  uid: string;
  has_secret: boolean;
  price_per_kwh: number | null;
  devices: TuyaDevice[];
  schedules: TuyaSchedule[];
  regions: { key: string; label: string }[];
}

export interface TuyaDeviceState {
  id: string;
  online: boolean;
  on: boolean | null;
  power_w: number | null;
  voltage_v: number | null;
  current_a: number | null;
  energy_kwh: number | null;
  /** Unix seconds when a timed run ends. */
  off_at: number | null;
  error: string | null;
}

export interface TuyaCloudDevice {
  id: string;
  name: string;
  category: string;
  online: boolean;
  already_added: boolean;
}

export interface TuyaDeviceEnergy {
  id: string;
  today_kwh: number;
  month_kwh: number;
  /** Last 14 days, oldest first: [date, kWh]. */
  days: [string, number][];
}

export interface TuyaCloudScene {
  home_id: string;
  id: string;
  name: string;
}

export interface TuyaLogEntry {
  at: string;
  device: string;
  message: string;
}

export interface LocalStatus {
  enabled: boolean;
  dongle_ip: string;
  keyed: boolean;
  role: "off" | "leader" | "follower";
  phase: "off" | "connecting" | "live" | "retrying";
  found_ip: string | null;
  collector_pn: string | null;
  error: string | null;
  age_secs: number | null;
}

export interface LivePoint {
  t: number;
  pv_w: number;
  load_w: number;
  grid_v: number;
  grid_on: boolean;
}
