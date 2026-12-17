import type { Tab } from "@/components/layout/AppNav";

export interface GoToTarget {
  tab: Tab;
  section?: string;
}

interface Registered {
  element: HTMLElement;
  reveal: () => void;
}

const FIND_TIMEOUT_MS = 5000;
const FIND_INTERVAL_MS = 100;
const HIGHLIGHT_MS = 1500;

const targets = new Map<string, Registered>();
let router: ((tab: Tab) => boolean) | null = null;
let current = 0;

export function registerGoToNavigator(navigate: ((tab: Tab) => boolean) | null) {
  router = navigate;
}

export function registerGoToTarget(id: string, entry: Registered) {
  targets.set(id, entry);
}

export function unregisterGoToTarget(id: string, element: HTMLElement) {
  if (targets.get(id)?.element === element) targets.delete(id);
}

function sleep(ms: number) {
  return new Promise<void>((resolve) => window.setTimeout(resolve, ms));
}

function nextFrame() {
  return new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
}

async function waitFor(id: string, run: number): Promise<Registered | null> {
  const started = Date.now();
  while (Date.now() - started < FIND_TIMEOUT_MS) {
    const found = targets.get(id);
    if (found?.element.isConnected) return found;
    await sleep(FIND_INTERVAL_MS);
    if (run !== current) return null;
  }
  return null;
}

export function highlight(element: HTMLElement) {
  const ring = getComputedStyle(document.documentElement).getPropertyValue("--ring").trim();
  if (!ring || typeof element.animate !== "function") return;
  const base = { outlineStyle: "solid", outlineWidth: "2px", outlineOffset: "4px" };
  element.animate(
    [
      { ...base, outlineColor: ring },
      { ...base, outlineColor: ring, offset: 0.6 },
      { ...base, outlineColor: "transparent" },
    ],
    { duration: HIGHLIGHT_MS, easing: "ease-out" },
  );
}

export async function goTo({ tab, section }: GoToTarget): Promise<boolean> {
  const run = ++current;
  if (router && !router(tab)) return false;
  if (!section) return true;
  const found = await waitFor(section, run);
  if (!found || run !== current) return false;
  found.reveal();
  await nextFrame();
  await nextFrame();
  const latest = targets.get(section);
  if (!latest || run !== current) return false;
  const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  latest.element.scrollIntoView({ block: "start", behavior: reduced ? "instant" : "smooth" });
  highlight(latest.element);
  return true;
}
