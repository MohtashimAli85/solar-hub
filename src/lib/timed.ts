import { fmtDuration } from "@/lib/format";
import type { AutomationStatus, TimedControl } from "@/lib/types";

export function clockTime(local: string): string {
  return new Date(local).toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
}

export function minutesLeft(run: TimedControl, updatedAt: number, now: number): number | null {
  if (!run.paused && run.ends_at) return (new Date(run.ends_at).getTime() - now) / 60_000;
  if (run.minutes_left == null) return null;
  return run.paused ? run.minutes_left : run.minutes_left - Math.max(0, now - updatedAt) / 60_000;
}

export function leftText(minutes: number): string {
  if (minutes <= 0) return "finishing";
  return `${fmtDuration(minutes < 1 ? minutes : Math.ceil(minutes))} left`;
}

export function untilText(run: TimedControl): string {
  const parts = [
    run.ends_at ? clockTime(run.ends_at) : null,
    run.soc != null ? `the battery is at ${Math.round(run.soc)}%` : null,
  ].filter(Boolean);
  return parts.length ? `until ${parts.join(" or ")}` : "";
}

export function isNight(status: AutomationStatus | undefined, now: number): boolean {
  if (!status) return false;
  if (status.phase.startsWith("night_")) return true;
  const sunrise = status.sunrise ? new Date(status.sunrise).getTime() : NaN;
  const sunset = status.sunset ? new Date(status.sunset).getTime() : NaN;
  if (!Number.isFinite(sunrise) || !Number.isFinite(sunset)) return false;
  if (new Date(sunrise).toDateString() !== new Date(now).toDateString()) return false;
  return now < sunrise || now >= sunset;
}
