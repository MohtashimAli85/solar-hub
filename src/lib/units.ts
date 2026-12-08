import { fmtNumber } from "@/lib/format";
import { meterKwh } from "@/lib/meters";
import type { BillPeriod, EnergySummary, GridSplit, MeterNumber, MetersNow } from "@/lib/types";

export function fmtUnits(kwh: number): string {
  if (kwh >= 100) return fmtNumber(kwh, 0);
  return fmtNumber(kwh, kwh >= 10 ? 1 : 2);
}

export function unitsLabel(kwh: number): string {
  return `${fmtUnits(kwh)} ${Math.abs(kwh - 1) < 0.005 ? "unit" : "units"}`;
}

export function parseDay(date: string): Date {
  const [year, month, day] = date.split("-").map(Number);
  return new Date(year, month - 1, day);
}

export function dayMonth(date: string): string {
  return parseDay(date.slice(0, 10)).toLocaleDateString("en-GB", { day: "numeric", month: "short" });
}

export function ordinal(day: number): string {
  if (day % 10 === 1 && day !== 11) return `${day}st`;
  if (day % 10 === 2 && day !== 12) return `${day}nd`;
  if (day % 10 === 3 && day !== 13) return `${day}rd`;
  return `${day}th`;
}

export interface MeterCheck {
  meters: MetersNow;
  forecastTotal: number | null;
  /** A meter whose reading rose although the log has next to nothing on it — usually a pro-rata (estimated) bill reading. */
  suspect: { meter: MeterNumber; used: number } | null;
  extraKwh: number;
  hours: number;
  suggestedWatts: number | null;
}

export function meterCheck(summary: EnergySummary): MeterCheck | null {
  const { meters, bill, configured_meters: configured } = summary;
  if (!meters || !bill) return null;
  const { projected, so_far } = bill;
  const single = configured.length === 1;
  const remaining = (kwh: (split: GridSplit) => number) => (projected ? Math.max(0, kwh(projected) - kwh(so_far)) * meters.factor : null);
  const forecasts = configured.map((meter) => {
    const rest = remaining((split) => meterKwh(split, configured, meter.id));
    return rest == null ? null : (meters.per_meter[String(meter.id)] ?? 0) + rest;
  });
  const unassignedRest = single ? 0 : remaining((split) => split.unassigned_kwh);
  const forecastTotal = forecasts.every((forecast) => forecast != null)
    ? (forecasts as number[]).reduce((total, forecast) => total + forecast, 0) + (unassignedRest ?? 0)
    : null;

  const used = (id: number) => (meters.latest.values[String(id)] ?? 0) - (meters.start.values[String(id)] ?? 0);
  const suspectMeter = single
    ? undefined
    : configured.find((meter) => (so_far.per_meter[String(meter.id)] ?? 0) < 0.05 && used(meter.id) >= so_far.unassigned_kwh + 1);
  const suspect = suspectMeter ? { meter: suspectMeter.id, used: used(suspectMeter.id) } : null;

  const hours = (Date.parse(meters.latest.at) - Date.parse(meters.start.at)) / 3_600_000;
  const extraKwh = configured.reduce((total, meter) => total + used(meter.id), 0) - meters.counted_kwh;
  const watts = Math.round(Math.min(100, Math.max(0, summary.standby_w + (extraKwh * 1000) / hours)));
  const suggestedWatts =
    suspect == null && hours >= 72 && Math.abs(meters.factor - 1) >= 0.03 && watts !== summary.standby_w ? watts : null;

  return { meters, forecastTotal, suspect, extraKwh, hours, suggestedWatts };
}

export interface LateStart {
  empty: boolean;
  preHours: number;
}

export function lateStart(period: BillPeriod, firstDataDate: string | null): LateStart | null {
  if (!firstDataDate) return null;
  const first = parseDay(firstDataDate);
  const start = new Date(period.start);
  const end = new Date(period.end);
  if (first <= parseDay(period.start.slice(0, 10))) return null;
  const covered = new Date(first.getFullYear(), first.getMonth(), first.getDate() + 1);
  const until = Math.min(covered.getTime(), end.getTime());
  return { empty: first >= parseDay(period.end.slice(0, 10)), preHours: Math.max(0, (until - start.getTime()) / 3_600_000) };
}
