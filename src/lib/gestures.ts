export const PULL_THRESHOLD = 64;
export const PULL_MAX = 96;
export const PULL_RESISTANCE = 0.5;
export const GESTURE_IDLE_MS = 150;
export const SWIPE_THRESHOLD = 140;
export const FOCUS_REFRESH_MS = 60_000;
export const HISTORY_LIMIT = 50;

export function pullAfterWheel(pull: number, deltaY: number): number {
  return Math.min(PULL_MAX, Math.max(0, pull - deltaY * PULL_RESISTANCE));
}

export function isPullReleased(pull: number): boolean {
  return pull >= PULL_THRESHOLD;
}

export type SwipeDirection = "back" | "forward";

export function swipeAfterWheel(total: number, deltaX: number, deltaY: number): number {
  return Math.abs(deltaX) > Math.abs(deltaY) ? total + deltaX : total;
}

export function swipeDirection(total: number): SwipeDirection {
  return total < 0 ? "back" : "forward";
}

export function swipeProgress(total: number): number {
  return Math.min(1, Math.abs(total) / SWIPE_THRESHOLD);
}

export function refreshDue(now: number, last: number | null, interval = FOCUS_REFRESH_MS): boolean {
  return last === null || now - last >= interval;
}

export function shortcutIndex(key: string, count: number): number | null {
  if (!/^[1-9]$/.test(key)) return null;
  const index = Number(key) - 1;
  return index < count ? index : null;
}

export interface History<T> {
  entries: T[];
  index: number;
}

export function startHistory<T>(first: T): History<T> {
  return { entries: [first], index: 0 };
}

export function pushHistory<T>(history: History<T>, entry: T): History<T> {
  if (history.entries[history.index] === entry) return history;
  const kept = history.entries.slice(0, history.index + 1);
  kept.push(entry);
  const entries = kept.length > HISTORY_LIMIT ? kept.slice(kept.length - HISTORY_LIMIT) : kept;
  return { entries, index: entries.length - 1 };
}

export function stepHistory<T>(
  history: History<T>,
  step: -1 | 1,
  accept: (entry: T) => boolean = () => true,
): { history: History<T>; entry: T } | null {
  const current = history.entries[history.index];
  for (let index = history.index + step; index >= 0 && index < history.entries.length; index += step) {
    const entry = history.entries[index];
    if (entry !== current && accept(entry)) return { history: { entries: history.entries, index }, entry };
  }
  return null;
}
