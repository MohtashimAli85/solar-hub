import type { EtaInput } from "./batteryEta";
import type { BatteryReading, BatterySource } from "./types";

export interface BatteryFeed {
  source: BatterySource | null;
  reading: BatteryReading | null;
  deviceName: string | null;
}

export function feedHasBattery(feed: BatteryFeed): boolean {
  return feed.source === "ble" || feed.source === "inverter";
}

export function staleText(reading: BatteryReading | null, now: number): string | null {
  if (!reading || reading.freshness !== "stale") return null;
  const captured = reading.captured_at ? new Date(reading.captured_at).getTime() : NaN;
  if (!Number.isFinite(captured)) return "Not updated for a while";
  return `Not updated for ${Math.max(1, Math.round((now - captured) / 60_000))} min`;
}

export function etaInput(reading: BatteryReading | null): EtaInput | null {
  if (!reading || !reading.has_current) return null;
  const { soc, current_a: current, remaining_ah: remaining, rated_ah: rated } = reading;
  if (soc == null || current == null || remaining == null || rated == null) return null;
  return { soc, current, remaining_capacity: remaining, rated_capacity: rated };
}

export const NOMINAL_VOLTAGES = [
  { label: "12 V", value: 12.8 },
  { label: "24 V", value: 25.6 },
  { label: "48 V", value: 51.2 },
] as const;

export function nearestNominal(volts: number): number {
  return NOMINAL_VOLTAGES.reduce((best, entry) => (Math.abs(entry.value - volts) < Math.abs(best.value - volts) ? entry : best)).value;
}
