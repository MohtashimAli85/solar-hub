import type { UsualOutage } from "@/lib/types";

const DAY = 24 * 60 * 60_000;

function nextSpan(outage: UsualOutage, now: number) {
  const at = (time: string, days: number) => {
    const [hours, minutes] = time.split(":").map(Number);
    const date = new Date(now);
    date.setDate(date.getDate() + days);
    date.setHours(hours, minutes, 0, 0);
    return date.getTime();
  };
  for (const days of [-1, 0, 1]) {
    const start = at(outage.from, days);
    let end = at(outage.until, days);
    if (end <= start) end += DAY;
    if (end > now) return { outage, start, end };
  }
  return null;
}

function upcoming(outages: UsualOutage[] | undefined, now: number) {
  return (outages ?? [])
    .map((outage) => nextSpan(outage, now))
    .filter((span) => span != null)
    .sort((a, b) => a.start - b.start);
}

function runsInto(outages: UsualOutage[] | undefined, now: number, minutes: number) {
  return upcoming(outages, now).find((span) => span.start < now + minutes * 60_000)?.outage;
}

function timeText(time: string): string {
  return new Date(`2000-01-01T${time}:00`).toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
}

const seen = (outage: UsualOutage) => `The power went out around ${timeText(outage.from)} on ${outage.days} of the last ${outage.of_days} days.`;
const usually = (outage: UsualOutage) => `The power usually goes out around ${timeText(outage.from)}.`;

export function chargeWarning(outages: UsualOutage[] | undefined, now: number, minutes: number | null): string | null {
  const outage = minutes != null ? runsInto(outages, now, minutes) : undefined;
  return outage ? `${usually(outage)} Charging will pause until it's back.` : null;
}

export function geyserWarning(outages: UsualOutage[] | undefined, now: number, minutes: number | null): string | null {
  const outage = minutes != null && minutes > 0 ? runsInto(outages, now, minutes) : undefined;
  return outage ? `${usually(outage)} The geyser would then run on the battery.` : null;
}

export function sbgWarning(outages: UsualOutage[] | undefined, now: number, picked: { soc: number | null; minutes: number | null }): string | null {
  if (picked.soc != null) {
    const needing = upcoming(outages, now).find((span) => span.outage.keep_soc != null)?.outage;
    if (needing?.keep_soc != null && picked.soc < needing.keep_soc) {
      return `${seen(needing)} The app would keep ${Math.round(needing.keep_soc)}% for that; you've picked ${Math.round(picked.soc)}%.`;
    }
  }
  const outage = picked.minutes != null ? runsInto(outages, now, picked.minutes) : undefined;
  if (!outage) return null;
  return outage.keep_soc != null ? `${seen(outage)} The app would keep ${Math.round(outage.keep_soc)}% for that.` : seen(outage);
}

export function lowBatteryWarning(outages: UsualOutage[] | undefined, now: number, soc: number | null, drainPerHour: number): string | null {
  const span = upcoming(outages, now).find((next) => next.outage.keep_soc != null);
  if (soc == null || span?.outage.keep_soc == null) return null;
  const hours = Math.max(0, span.start - now) / 3_600_000;
  if (soc - drainPerHour * hours >= span.outage.keep_soc) return null;
  return `${seen(span.outage)} The app would keep ${Math.round(span.outage.keep_soc)}% for that.`;
}
