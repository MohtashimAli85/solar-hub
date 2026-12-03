import { useSyncExternalStore } from "react";

export type ActiveDevice = { source: "solar_of_things" } | { source: "watchpower"; id: string; name: string };

export const HOME_DEVICE: ActiveDevice = { source: "solar_of_things" };

const STORAGE_KEY = "solarhub.activeDevice";
const listeners = new Set<() => void>();

function load(): ActiveDevice {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : null;
    if (parsed && typeof parsed === "object") {
      const entry = parsed as Record<string, unknown>;
      if (entry.source === "watchpower" && typeof entry.id === "string" && entry.id) {
        return { source: "watchpower", id: entry.id, name: typeof entry.name === "string" ? entry.name : entry.id };
      }
    }
  } catch {
    // Storage can be unavailable; the home system is the safe default.
  }
  return HOME_DEVICE;
}

let current = load();
let chosen = hasSavedChoice();

function hasSavedChoice(): boolean {
  try {
    return localStorage.getItem(STORAGE_KEY) != null;
  } catch {
    return false;
  }
}

export function deviceWasChosen(): boolean {
  return chosen;
}

export function setActiveDevice(next: ActiveDevice) {
  current = next;
  chosen = true;
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  } catch {
    // Keep the choice for this session even if it can't be saved.
  }
  listeners.forEach((listener) => listener());
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useActiveDevice(): ActiveDevice {
  return useSyncExternalStore(subscribe, () => current);
}
