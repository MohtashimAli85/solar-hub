import type { LoadKind } from "@/lib/types";

export const WATCH_LOAD_KINDS: LoadKind[] = ["water", "geyser", "ev", "hotplate"];

export const WATCH_LOAD_NAMES: Record<LoadKind, string> = {
  water: "Water tank",
  geyser: "Geyser",
  ev: "Scooter",
  hotplate: "Hotplate",
};

export const WATCH_LOAD_DEFAULTS: Record<LoadKind, { watts: number; minutes: number }> = {
  water: { watts: 750, minutes: 30 },
  geyser: { watts: 2000, minutes: 60 },
  ev: { watts: 400, minutes: 180 },
  hotplate: { watts: 1500, minutes: 60 },
};
