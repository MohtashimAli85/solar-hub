import { type RefObject, useEffect, useRef, useState } from "react";
import { inScrolledVertically } from "@/lib/dom";
import { GESTURE_IDLE_MS, PULL_THRESHOLD, isPullReleased, pullAfterWheel } from "@/lib/gestures";
import { isAndroidApp } from "@/lib/transport";

export function useWheelPull(ref: RefObject<HTMLElement | null>, onRefresh: () => Promise<unknown>, enabled: boolean) {
  const [pull, setPull] = useState(0);
  const [busy, setBusy] = useState(false);
  const [dragging, setDragging] = useState(false);
  const refresh = useRef(onRefresh);

  useEffect(() => {
    refresh.current = onRefresh;
  }, [onRefresh]);

  useEffect(() => {
    const el = ref.current;
    if (!el || !enabled || isAndroidApp) return;
    let distance = 0;
    let live = false;
    let eligible = false;
    let running = false;
    let idle: number | undefined;

    const end = () => {
      live = false;
      eligible = false;
      setDragging(false);
      if (!isPullReleased(distance) || running) {
        distance = 0;
        setPull(0);
        return;
      }
      running = true;
      setBusy(true);
      setPull(PULL_THRESHOLD);
      distance = 0;
      void refresh.current().finally(() => {
        running = false;
        setBusy(false);
        setPull(0);
      });
    };

    const onWheel = (event: WheelEvent) => {
      const fresh = !live;
      live = true;
      window.clearTimeout(idle);
      idle = window.setTimeout(end, GESTURE_IDLE_MS);
      if (fresh) {
        eligible =
          !running &&
          el.scrollTop <= 0 &&
          event.deltaY < 0 &&
          Math.abs(event.deltaY) > Math.abs(event.deltaX) &&
          !inScrolledVertically(event.target, el);
        distance = 0;
      }
      if (!eligible || Math.abs(event.deltaX) > Math.abs(event.deltaY)) return;
      const next = pullAfterWheel(distance, event.deltaY);
      if (event.deltaY > 0 && next === 0) {
        eligible = false;
        distance = 0;
        setDragging(false);
        setPull(0);
        return;
      }
      distance = next;
      setDragging(true);
      setPull(next);
    };

    el.addEventListener("wheel", onWheel, { passive: true });
    return () => {
      el.removeEventListener("wheel", onWheel);
      window.clearTimeout(idle);
    };
  }, [ref, enabled]);

  return { pull, busy, dragging, ready: pull >= PULL_THRESHOLD };
}
