import type { ReactNode } from "react";
import { fmtDuration } from "@/lib/format";
import type { AutomationPhase, GridChargeState, GridChargeStatus, SmartLoadInsight } from "@/lib/types";
import { cn } from "@/lib/utils";

const PHASE_LABELS: Record<AutomationPhase, string> = {
  idle: "Off",
  day: "Day check",
  night_deciding: "Night · planning",
  night_verifying: "Night · measuring draw",
  night_on_battery: "Night · on battery",
  night_reserve: "Night · reserve kept",
  no_battery: "No battery",
  user_hold: "Your choice",
  paused: "Paused",
  blocked: "Needs setup",
};

export const PHASE_HINTS: Partial<Record<AutomationPhase, string>> = {
  day: "By day the house stays on SBG, the battery-first mode, unless the sun is really gone.",
  night_deciding: "Deciding tonight's plan: stay in Solar mode or run the house on the battery.",
  night_verifying: "Running on the battery and measuring the real draw before trusting the plan.",
  night_on_battery: "The house runs on the battery until it reaches the reserve level.",
  night_reserve: "The reserve is kept. Solar mode carries the rest of the night.",
  user_hold: "You changed the mode by hand, so automation waits for the next window.",
};

export const PHASE_VARIANTS: Record<AutomationPhase, "secondary" | "info" | "success" | "warning" | "destructive"> = {
  idle: "secondary",
  day: "info",
  night_deciding: "info",
  night_verifying: "info",
  night_on_battery: "success",
  night_reserve: "success",
  no_battery: "secondary",
  user_hold: "secondary",
  paused: "warning",
  blocked: "destructive",
};

/** "gemini-3.5-flash-lite" → "Gemini 3.5 Flash Lite", "gemma-4-26b-a4b-it" → "Gemma 4 26B". */
export function modelLabel(id: string | null | undefined): string | null {
  if (!id) return null;
  const gemma = /^gemma-(\d+)-(\d+)b/i.exec(id);
  if (gemma) return `Gemma ${gemma[1]} ${gemma[2]}B`;
  const gptOss = /gpt-oss-(\d+)b/i.exec(id);
  if (gptOss) return `GPT-OSS ${gptOss[1]}B (Groq)`;
  return id
    .split("-")
    .filter((part) => part !== "preview")
    .map((part) => (/^\d/.test(part) ? part : part.charAt(0).toUpperCase() + part.slice(1)))
    .join(" ");
}

export const GRID_CHARGE_LABELS: Record<GridChargeState, string> = {
  off: "Off",
  charging: "Charging",
  waiting_for_grid: "Waiting for grid",
  paused_peak: "Paused · peak hours",
  not_seen: "Not seen",
  failed: "Failed",
};

export const GRID_CHARGE_VARIANTS: Record<GridChargeState, "secondary" | "info" | "success" | "warning" | "destructive"> = {
  off: "secondary",
  charging: "success",
  waiting_for_grid: "warning",
  paused_peak: "warning",
  not_seen: "destructive",
  failed: "destructive",
};

export function gridChargeLine(status: { grid_charge?: GridChargeStatus | null }): string | null {
  const grid = status.grid_charge;
  if (!grid || grid.state === "off" || !grid.text) return null;
  return grid.simulated ? `Dry run: ${grid.text}` : grid.text;
}

export function automationPhaseLabel(phase: AutomationPhase): string {
  return PHASE_LABELS[phase] ?? phase;
}

export const CHART_FONT = 11;

/** A round tick step for an axis that tops out at `peak`. */
export function chartStep(peak: number): number {
  if (peak <= 1) return 0.5;
  if (peak <= 3) return 1;
  if (peak <= 6) return 2;
  return 5;
}

export const VIZ = {
  accent: "var(--viz-accent)",
  context: "var(--viz-context)",
  contextStrong: "var(--viz-context-strong)",
  grid: "var(--viz-grid)",
  ink: "var(--muted-foreground)",
};

export function toMs(local: string | null | undefined): number | null {
  if (!local) return null;
  const ms = new Date(local).getTime();
  return Number.isNaN(ms) ? null : ms;
}

export function clock(local: string | number | null | undefined): string {
  if (local == null) return "–";
  const date = new Date(local);
  if (Number.isNaN(date.getTime())) return "–";
  return date.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
}

export function hourLabel(hour: number): string {
  const suffix = hour < 12 ? "AM" : "PM";
  const twelve = hour % 12 === 0 ? 12 : hour % 12;
  return `${twelve} ${suffix}`;
}

export function dayLabel(date: string): string {
  const parsed = new Date(`${date}T12:00:00`);
  if (Number.isNaN(parsed.getTime())) return date;
  return parsed.toLocaleDateString("en-US", { weekday: "short" });
}

export function minutesText(minutes: number): string {
  return fmtDuration(minutes);
}

export function relativeUntil(local: string | null | undefined, now = Date.now()): string | null {
  const target = toMs(local);
  if (target == null) return null;
  const minutes = Math.round((target - now) / 60_000);
  if (minutes <= 0) return "now";
  return `in ${minutesText(minutes)}`;
}

export function SectionTitle({ eyebrow, title, aside }: { eyebrow?: string; title: string; aside?: ReactNode }) {
  return (
    <div className="flex flex-wrap items-end justify-between gap-2">
      <div className="space-y-0.5">
        {eyebrow ? (
          <p className="text-micro font-semibold uppercase tracking-[0.14em] text-muted-foreground">{eyebrow}</p>
        ) : null}
        <h3 className="text-base font-semibold tracking-tight">{title}</h3>
      </div>
      {aside}
    </div>
  );
}

export function Stat({ label, value, hint, className }: { label: string; value: ReactNode; hint?: ReactNode; className?: string }) {
  return (
    <div className={cn("min-w-0 space-y-0.5", className)}>
      <p className="text-micro uppercase tracking-wide text-muted-foreground">{label}</p>
      <p className="text-lg font-semibold leading-tight tabular-nums">{value}</p>
      {hint ? <p className="text-micro leading-snug text-muted-foreground">{hint}</p> : null}
    </div>
  );
}

export function Chip({ children, tone = "neutral" }: { children: ReactNode; tone?: "neutral" | "accent" }) {
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs tabular-nums",
        tone === "accent" ? "border-primary/30 bg-primary/10 text-foreground" : "border-border bg-muted/40 text-muted-foreground",
      )}
    >
      {children}
    </span>
  );
}

export function EmptyNote({ children }: { children: ReactNode }) {
  return (
    <div className="rounded-lg border border-dashed border-border px-4 py-6 text-center text-sm text-muted-foreground">
      {children}
    </div>
  );
}

export function ChartTooltipBox({ children }: { children: ReactNode }) {
  return (
    <div className="rounded-md border border-border bg-popover px-2.5 py-1.5 text-xs text-popover-foreground shadow-md tabular-nums">
      {children}
    </div>
  );
}

export function smartLoadText(smart: SmartLoadInsight | null | undefined, window: "day" | "night" | null): string | null {
  if (!smart) return null;
  if (window === "night") {
    if (smart.released) return "Smart load off — the battery lasts until sunrise, so everything can run";
    if (smart.applied === true) return "Smart load on — the battery drain stayed high, so heavy loads are cut";
    if (smart.trigger_amps <= 0) return "Smart load stays off tonight";
    const now = smart.drain_a != null ? ` (now ${Math.round(smart.drain_a)} A)` : "";
    return `Smart load stays off unless the battery drains ${smart.trigger_amps} A+ for ${smart.trigger_minutes} min${now}`;
  }
  if (smart.trigger_amps <= 0) return "Smart load off for the day — everything runs.";
  return `Smart load off for the day — everything runs. Tonight it goes on only if the battery drains ${smart.trigger_amps} A+ for ${smart.trigger_minutes} min.`;
}
