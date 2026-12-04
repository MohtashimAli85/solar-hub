import type { MeterInfo } from "@/lib/types";

export const METER_FILL: Record<string, string> = {
  "1": "var(--viz-meter-1)",
  "2": "var(--viz-meter-2)",
  "3": "var(--chart-3)",
  "4": "var(--chart-5)",
  none: "var(--viz-unassigned)",
};

export function meterLabel(meters: MeterInfo[], id: number): string {
  const name = meters.find((meter) => meter.id === id)?.name?.trim();
  if (name) return name;
  return meters.length === 1 ? "Meter" : `Meter ${id}`;
}

export function meterKwh(split: { per_meter: Record<string, number>; unassigned_kwh: number }, meters: MeterInfo[], id: number): number {
  const kwh = split.per_meter[String(id)] ?? 0;
  return meters.length === 1 ? kwh + split.unassigned_kwh : kwh;
}
