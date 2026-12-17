import { isAndroidApp } from "@/lib/transport";

export interface ShortcutInfo {
  id: string;
  title: string;
  keys: string;
  keywords: string[];
}

const mac = typeof navigator !== "undefined" && /Mac/i.test(navigator.userAgent);

export const MOD_KEY = mac ? "⌘" : "Ctrl+";
export const SEARCH_KEYS = `${MOD_KEY}K`;

const KEYBOARD: ShortcutInfo[] = [
  { id: "search", title: "Search anything", keys: `${SEARCH_KEYS} or /`, keywords: ["find", "open"] },
  { id: "shortcuts", title: "Show these shortcuts", keys: "?", keywords: ["help", "keys"] },
  { id: "pages", title: "Go to a page", keys: `${MOD_KEY}1 to ${MOD_KEY}6`, keywords: ["tab", "dashboard", "battery", "inverter"] },
  { id: "settings", title: "Open Settings", keys: `${MOD_KEY},`, keywords: ["preferences"] },
  { id: "refresh", title: "Refresh everything", keys: `${MOD_KEY}R`, keywords: ["reload", "update"] },
  { id: "back", title: "Go back a page", keys: `${MOD_KEY}[`, keywords: ["previous"] },
  { id: "forward", title: "Go forward a page", keys: `${MOD_KEY}]`, keywords: ["next"] },
];

const DESKTOP_GESTURES: ShortcutInfo[] = [
  { id: "swipe-back", title: "Go back a page", keys: "Swipe right with two fingers", keywords: ["trackpad", "gesture", "previous"] },
  { id: "swipe-forward", title: "Go forward a page", keys: "Swipe left with two fingers", keywords: ["trackpad", "gesture", "next"] },
  { id: "mouse", title: "Go back or forward", keys: "Mouse side buttons", keywords: ["gesture", "previous", "next"] },
  { id: "pull-desktop", title: "Refresh everything", keys: "Scroll up past the top", keywords: ["pull", "trackpad", "gesture", "reload"] },
];

const PHONE_GESTURES: ShortcutInfo[] = [
  { id: "pull-phone", title: "Refresh everything", keys: "Pull down from the top", keywords: ["pull", "swipe", "gesture", "reload"] },
];

export function shortcutList(): { heading: string; items: ShortcutInfo[] } {
  if (isAndroidApp) return { heading: "Gestures", items: PHONE_GESTURES };
  return { heading: "Keyboard shortcuts", items: [...KEYBOARD, ...DESKTOP_GESTURES] };
}
