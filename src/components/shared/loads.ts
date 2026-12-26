import { Bike, CookingPot, Droplets, Flame, type LucideIcon } from "lucide-react";
import { clock } from "@/components/automation/shared";
import { spareNowText, type LoadLine } from "@/components/dashboard/spareSun";
import type {
  AutomationConfig,
  AutomationStatus,
  GeyserCheck,
  GeyserNow,
  GeyserStatus,
  LoadKind,
  LoadPhase,
  LoadsStatus,
  WaterPhase,
  WaterStatus,
} from "@/lib/types";

export interface BadgeSpec {
  label: string;
  variant: "secondary" | "info" | "success" | "warning";
}

export const LOAD_ICONS: Record<LoadKind, LucideIcon> = { water: Droplets, geyser: Flame, ev: Bike, hotplate: CookingPot };

export const LOAD_NAMES: Record<LoadKind, string> = { water: "Water tank", geyser: "Geyser", ev: "Scooter", hotplate: "Hotplate" };

export const LOAD_SECTIONS: Record<LoadKind, string> = {
  water: "devices.water-motor",
  geyser: "devices.geyser",
  ev: "devices.scooter",
  hotplate: "devices.hotplate",
};

export const LOAD_ORDER: LoadKind[] = ["geyser", "water", "ev", "hotplate"];

const WATER_PHASES: Record<WaterPhase, BadgeSpec> = {
  off: { label: "Off", variant: "secondary" },
  waiting: { label: "Waiting", variant: "secondary" },
  ready: { label: "Turn on", variant: "info" },
  done: { label: "Done", variant: "success" },
  missed: { label: "Not filled", variant: "warning" },
};

export const LOAD_PHASES: Record<LoadPhase, BadgeSpec> = {
  off: { label: "Off", variant: "secondary" },
  waiting: { label: "Waiting", variant: "secondary" },
  ready: { label: "Turn on", variant: "info" },
  running: { label: "On", variant: "success" },
  stop: { label: "Turn off", variant: "warning" },
  done: { label: "Done", variant: "success" },
  skipped: { label: "Not today", variant: "secondary" },
  ask: { label: "Cooking?", variant: "info" },
};

const UNKNOWN_SHOWN_W = 300;

export function switchedOn(config: AutomationConfig | undefined): Record<LoadKind, boolean> {
  return {
    water: config?.water_reminder_enabled ?? true,
    geyser: config?.geyser_enabled ?? true,
    hotplate: config?.hotplate_enabled ?? true,
    ev: config?.ev_enabled ?? true,
  };
}

export function geyserLevels(config: AutomationConfig | undefined): number[] {
  if (!config) return [800, 1200, 2000];
  const { geyser_low_watts: low, geyser_high_watts: high } = config;
  return [...new Set([Math.min(low, high), Math.max(low, high), low + high])];
}

export function minutesSince(local: string): number {
  return Math.max(0, (Date.now() - new Date(local).getTime()) / 60_000);
}

export function durationText(minutes: number): string {
  const rounded = Math.round(minutes);
  const hours = Math.floor(rounded / 60);
  if (hours === 0) return `${rounded} min`;
  return rounded % 60 === 0 ? `${hours} h` : `${hours} h ${rounded % 60} min`;
}

export function kw(watts: number): string {
  return `${(watts / 1000).toFixed(1)} kW`;
}

function waterHeadline(water: WaterStatus): string {
  switch (water.phase) {
    case "off":
      return "Reminders are off";
    case "done":
      return "Tank filled today";
    case "missed":
      return "Tank not filled today";
    case "ready":
      return "Good solar: turn on the motor";
    default:
      return "Waiting for good solar";
  }
}

export function waterView(loads: LoadsStatus, water: WaterStatus) {
  const planned = loads.ai.mode === "ai" ? loads.water : null;
  return {
    done: planned ? planned.phase === "done" : water.phase === "done",
    badge: planned ? LOAD_PHASES[planned.phase] : loads.water_running_since ? LOAD_PHASES.running : WATER_PHASES[water.phase],
    line: planned?.note ?? (loads.water_running_since ? `Motor on since ${clock(loads.water_running_since)}` : waterHeadline(water)),
  };
}

function readToday(local: string | null): boolean {
  return local != null && new Date(local).toDateString() === new Date().toDateString();
}

export function scooterLine(ev: LoadsStatus["ev"]): string {
  if (ev.check_failed && !readToday(ev.soc_at)) return "Couldn't reach it for today's check. Tap Read now near it.";
  if (ev.soc == null && ev.read_error) return "Can't reach the scooter. Tap Read now near it.";
  return ev.note ?? "–";
}

export function geyserNow(geyser: GeyserStatus): GeyserNow {
  return (
    geyser.now ?? {
      kind: geyser.running_w != null ? "on" : "off",
      watts: geyser.running_w,
      hot: false,
      by: null,
      since: geyser.running_since,
    }
  );
}

export function geyserHeadline(now: GeyserNow, check?: GeyserCheck | null): string {
  if (check?.state === "checking") {
    if (check.action === "Off") return "Switching off…";
    return check.action.startsWith("On at") ? `Switching ${check.action.replace("On", "on")}…` : "Checking…";
  }
  if (now.kind === "unsure") return "Not sure";
  const at = now.watts != null ? ` at ${Math.round(now.watts)} W` : "";
  if (now.kind === "off") return now.hot ? "Off, water is hot" : "Off";
  if (now.hot) return at ? `Hot,${at}` : "Hot, still on";
  return `On${at}`;
}

const ACTORS = { app: "by the app", family: "by the family", remote: "with the remote", timer: "by the timer" } as const;

export function geyserSource(now: GeyserNow): string | null {
  const at = now.since ? clock(now.since) : null;
  if (now.kind === "unsure") return "The app can't tell if it's on.";
  if (now.by) return `Switched ${now.kind} ${ACTORS[now.by]}${at ? `, ${at}` : ""}`;
  return at ? `${now.kind === "on" ? "On" : "Off"} since ${at}` : null;
}

export function heldOffText(until: string | null | undefined): string | null {
  return until ? `Off by you. Automatic heating can start again after ${clock(until)}.` : null;
}

export function checkingLine(check: GeyserCheck): string {
  return `Pressed at ${clock(check.sent_at)}, waiting for the inverter reading.`;
}

export function geyserBadge(geyser: GeyserStatus): BadgeSpec {
  if (geyser.check?.state === "checking") {
    const { action } = geyser.check;
    return { label: action === "Off" ? "Stopping…" : action.startsWith("On at") ? "Starting…" : "Checking…", variant: "info" };
  }
  const now = geyserNow(geyser);
  if (now.kind === "unsure") return { label: "Not sure", variant: "warning" };
  if (geyser.phase === "ask") return { label: "Asking", variant: "info" };
  return LOAD_PHASES[geyser.phase];
}

export function quietReason(automation: Pick<AutomationStatus, "enabled" | "dry_run" | "ai_configured" | "other_controller"> | undefined): string | null {
  if (!automation) return null;
  if (automation.other_controller) return automation.other_controller;
  if (!automation.enabled) return "Automation is off";
  if (automation.dry_run) return "Dry run";
  if (!automation.ai_configured) return "No AI provider";
  return null;
}

function loadLines(loads: LoadsStatus, water: WaterStatus, config: AutomationConfig | undefined): LoadLine[] {
  if (!config) return [];
  const lines: LoadLine[] = [];
  const waterPhase = loads.ai.mode === "ai" ? loads.water.phase : water.phase;
  if (config.water_reminder_enabled && loads.water_running_since == null && waterPhase !== "done" && waterPhase !== "off") {
    lines.push({ watts: config.water_motor_watts, label: "motor" });
  }
  const geyser = loads.geyser;
  if (config.geyser_enabled && geyser.running_w == null && geyser.phase !== "done" && geyser.phase !== "off") {
    lines.push(...geyserLevels(config).map((watts) => ({ watts, label: "geyser" })));
  }
  const hotplate = loads.hotplate;
  if (config.hotplate_enabled && hotplate.cooking_day && hotplate.running_w == null && !["done", "skipped", "off"].includes(hotplate.phase)) {
    lines.push({ watts: config.hotplate_watts, label: "hotplate" });
  }
  if (config.ev_enabled && loads.ev.charge_today === true && loads.ev.running_w == null) {
    lines.push({ watts: config.ev_charger_watts, label: "scooter" });
  }
  return lines;
}

export function spareSummary(loads: LoadsStatus, water: WaterStatus, config: AutomationConfig | undefined): string {
  return [
    spareNowText(loads.sun_hours, loadLines(loads, water, config)),
    loads.full_by
      ? `battery full by ${clock(loads.full_by)}`
      : loads.projected_sunset_soc != null
        ? `battery ${loads.projected_sunset_soc.toFixed(0)}% by sunset`
        : null,
    loads.grid_kwh != null ? `grid tops up about ${loads.grid_kwh.toFixed(1)} kWh` : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

export function otherLoadsLine(loads: LoadsStatus): string | null {
  const others = loads.others.map((other) => `${other.name} ${kw(other.watts)} since ${clock(other.since)}`);
  const unknown = loads.unknown_w >= UNKNOWN_SHOWN_W ? `about ${kw(loads.unknown_w)} the app can't place` : null;
  if (others.length === 0 && !unknown) return loads.hotplate.phase === "running" ? "Is what's on really the hotplate?" : null;
  const line = [...others, unknown].filter(Boolean).join(" · ");
  return line.charAt(0).toUpperCase() + line.slice(1);
}
