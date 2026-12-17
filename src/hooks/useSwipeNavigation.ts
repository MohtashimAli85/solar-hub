import { useEffect, useRef, useState } from "react";
import { inHorizontalScroller } from "@/lib/dom";
import { GESTURE_IDLE_MS, type SwipeDirection, swipeAfterWheel, swipeDirection, swipeProgress } from "@/lib/gestures";
import { isAndroidApp } from "@/lib/transport";

interface SwipeOptions {
  enabled: boolean;
  canBack: boolean;
  canForward: boolean;
  onBack: () => void;
  onForward: () => void;
}

export interface SwipeState {
  direction: SwipeDirection | null;
  progress: number;
}

const IDLE: SwipeState = { direction: null, progress: 0 };
const CONFIRM_MS = 220;

export function useSwipeNavigation(options: SwipeOptions): SwipeState {
  const [swipe, setSwipe] = useState<SwipeState>(IDLE);
  const latest = useRef(options);

  useEffect(() => {
    latest.current = options;
  });

  const { enabled } = options;

  useEffect(() => {
    if (!enabled || isAndroidApp) return;
    let total = 0;
    let live = false;
    let eligible = false;
    let fired = false;
    let idle: number | undefined;
    let confirm: number | undefined;

    const end = () => {
      live = false;
      eligible = false;
      total = 0;
      if (!fired) setSwipe(IDLE);
    };

    const onWheel = (event: WheelEvent) => {
      const fresh = !live;
      live = true;
      window.clearTimeout(idle);
      idle = window.setTimeout(end, GESTURE_IDLE_MS);
      if (fresh) {
        total = 0;
        fired = false;
        eligible = Math.abs(event.deltaX) > Math.abs(event.deltaY) && !inHorizontalScroller(event.target);
      }
      if (!eligible || fired) return;
      const next = swipeAfterWheel(total, event.deltaX, event.deltaY);
      if (next === total) return;
      total = next;
      if (event.cancelable) event.preventDefault();
      const direction = swipeDirection(total);
      const allowed = direction === "back" ? latest.current.canBack : latest.current.canForward;
      if (!allowed) {
        setSwipe(IDLE);
        return;
      }
      const progress = swipeProgress(total);
      setSwipe({ direction, progress });
      if (progress < 1) return;
      fired = true;
      if (direction === "back") latest.current.onBack();
      else latest.current.onForward();
      window.clearTimeout(confirm);
      confirm = window.setTimeout(() => setSwipe(IDLE), CONFIRM_MS);
    };

    window.addEventListener("wheel", onWheel, { passive: false });
    return () => {
      window.removeEventListener("wheel", onWheel);
      window.clearTimeout(idle);
      window.clearTimeout(confirm);
    };
  }, [enabled]);

  return swipe;
}
