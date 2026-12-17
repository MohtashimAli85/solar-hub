import { useEffect, useState, useSyncExternalStore } from "react";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent } from "@/components/ui/popover";
import { highlight } from "@/lib/goto";
import {
  findTourElement,
  markTourSeen,
  readTourSeen,
  subscribeTourSeen,
  TOUR_START,
  TOUR_STEPS,
  tourReady,
  type TourStep,
} from "@/lib/tour";

const POLL_MS = 400;

export function AppTour({ enabled, onDashboard }: { enabled: boolean; onDashboard: boolean }) {
  const seen = useSyncExternalStore(subscribeTourSeen, readTourSeen, readTourSeen);
  const [requested, setRequested] = useState(false);
  const [queue, setQueue] = useState<TourStep[] | null>(null);
  const [index, setIndex] = useState(0);
  const [target, setTarget] = useState<HTMLElement | null>(null);

  useEffect(() => {
    const request = () => setRequested(true);
    window.addEventListener(TOUR_START, request);
    return () => window.removeEventListener(TOUR_START, request);
  }, []);

  const wanted = enabled && onDashboard && (requested || !seen) && queue === null;

  useEffect(() => {
    if (!wanted) return;
    const timer = window.setInterval(() => {
      if (!tourReady()) return;
      window.clearInterval(timer);
      const present = TOUR_STEPS.filter((step) => findTourElement(step.selector));
      setRequested(false);
      if (present.length === 0) {
        markTourSeen();
        return;
      }
      setIndex(0);
      setQueue(present);
    }, POLL_MS);
    return () => window.clearInterval(timer);
  }, [wanted]);

  const finish = () => {
    setQueue(null);
    setTarget(null);
    setRequested(false);
    markTourSeen();
  };

  useEffect(() => {
    if (queue && !(enabled && onDashboard)) {
      setQueue(null);
      setTarget(null);
      markTourSeen();
    }
  }, [queue, enabled, onDashboard]);

  const step = queue?.[index] ?? null;

  useEffect(() => {
    if (!step) return;
    const element = findTourElement(step.selector);
    setTarget(element);
    if (!element) return;
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const tall = element.getBoundingClientRect().height > window.innerHeight * 0.5;
    const margin = element.style.scrollMarginTop;
    if (tall) element.style.scrollMarginTop = "7rem";
    element.scrollIntoView({ block: tall ? "start" : "center", behavior: reduced ? "instant" : "smooth" });
    highlight(element);
    return () => {
      element.style.scrollMarginTop = margin;
    };
  }, [step]);

  useEffect(() => {
    if (!queue) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      setQueue(null);
      setTarget(null);
      markTourSeen();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [queue]);

  if (!queue || !step || !target) return null;

  const tall = target.getBoundingClientRect().height > window.innerHeight * 0.5;
  const anchor = tall && target.firstElementChild instanceof HTMLElement ? target.firstElementChild : target;
  const rect = target.getBoundingClientRect();
  const side = tall ? "top" : rect.top > 60 && rect.right < 300 && window.innerWidth >= 768 ? "right" : "bottom";
  const last = index === queue.length - 1;

  return (
    <Popover open>
      <PopoverContent anchor={anchor} side={side} align="center" sideOffset={10} finalFocus={false} role="dialog" aria-label="Quick tour" className="w-72 max-w-[calc(100vw-1.5rem)]">
        <p className="text-sm font-medium">{step.text()}</p>
        <div className="flex items-center gap-2">
          <span className="text-xs text-muted-foreground">
            {index + 1} of {queue.length}
          </span>
          <div className="ml-auto flex gap-1.5">
            <Button variant="ghost" size="sm" onClick={finish}>
              Skip
            </Button>
            <Button variant="outline" size="sm" disabled={index === 0} onClick={() => setIndex(index - 1)}>
              Back
            </Button>
            <Button size="sm" onClick={() => (last ? finish() : setIndex(index + 1))}>
              {last ? "Done" : "Next"}
            </Button>
          </div>
        </div>
      </PopoverContent>
    </Popover>
  );
}
