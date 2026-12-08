import { SEARCH_KEYS } from "@/lib/shortcuts";
import { isAndroidApp, isDesktop } from "@/lib/transport";

export const TOUR_SEEN_KEY = "solar-hub-tour-seen";
export const TOUR_CHANGED = "solar-hub-tour-changed";
export const TOUR_START = "solar-hub-tour-start";

export interface TourStep {
  id: string;
  selector: string;
  text: () => string;
}

const narrow = () => isAndroidApp || window.matchMedia("(max-width: 767px)").matches;

export const TOUR_STEPS: TourStep[] = [
  {
    id: "search",
    selector: '[data-tour="search"]',
    text: () => (narrow() ? "Find any setting here. Tap the magnifier." : `Find any setting here. Press ${SEARCH_KEYS}.`),
  },
  { id: "needs", selector: '[data-tour="needs"]', text: () => "Anything waiting for you shows here." },
  { id: "loads", selector: '[data-tour="loads"]', text: () => "Switch the geyser and other loads here." },
  { id: "info", selector: '[data-tour="info"]', text: () => "Tap ⓘ to see what a word means." },
  {
    id: "gestures",
    selector: '[data-tour="top"]',
    text: () => "Scroll up at the top to refresh. Swipe with two fingers to go back.",
  },
].filter((step) => step.id !== "gestures" || isDesktop);

export function readTourSeen(): boolean {
  try {
    return localStorage.getItem(TOUR_SEEN_KEY) === "1";
  } catch {
    return false;
  }
}

export function markTourSeen() {
  try {
    localStorage.setItem(TOUR_SEEN_KEY, "1");
  } catch {
    return;
  }
  window.dispatchEvent(new Event(TOUR_CHANGED));
}

export function subscribeTourSeen(onChange: () => void) {
  window.addEventListener(TOUR_CHANGED, onChange);
  window.addEventListener("storage", onChange);
  return () => {
    window.removeEventListener(TOUR_CHANGED, onChange);
    window.removeEventListener("storage", onChange);
  };
}

export function findTourElement(selector: string): HTMLElement | null {
  const all = document.querySelectorAll<HTMLElement>(selector);
  for (const element of all) {
    if (element.getClientRects().length > 0) return element;
  }
  return null;
}

export function tourReady(): boolean {
  if (!findTourElement('[data-tour="needs"]')) return false;
  return !document.querySelector("[data-tour][aria-busy='true']");
}

export async function replayTour(goToDashboard: (target: { tab: "dashboard" }) => Promise<boolean>) {
  await goToDashboard({ tab: "dashboard" });
  window.dispatchEvent(new Event(TOUR_START));
}
