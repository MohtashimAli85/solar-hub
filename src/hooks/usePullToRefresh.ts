import { type RefObject, useEffect, useRef, useState } from "react";
import { isAndroidApp } from "@/lib/transport";

const THRESHOLD = 64;
const MAX_PULL = 96;

export function usePullToRefresh(ref: RefObject<HTMLElement | null>, onRefresh: () => Promise<unknown>, enabled: boolean) {
  const [pull, setPull] = useState(0);
  const [busy, setBusy] = useState(false);
  const [dragging, setDragging] = useState(false);
  const refresh = useRef(onRefresh);

  useEffect(() => {
    refresh.current = onRefresh;
  }, [onRefresh]);

  useEffect(() => {
    const el = ref.current;
    if (!el || !enabled) return;
    let startY: number | null = null;
    let distance = 0;
    let running = false;

    const onStart = (event: TouchEvent) => {
      const phone = isAndroidApp || !window.matchMedia("(min-width: 768px)").matches;
      if (!phone || running || event.touches.length !== 1 || el.scrollTop > 0) return;
      startY = event.touches[0].clientY;
      distance = 0;
    };

    const onMove = (event: TouchEvent) => {
      if (startY === null) return;
      const delta = event.touches[0].clientY - startY;
      if (delta <= 0 || el.scrollTop > 0) {
        if (distance > 0) {
          distance = 0;
          setPull(0);
        }
        return;
      }
      if (event.cancelable) event.preventDefault();
      distance = Math.min(MAX_PULL, delta * 0.5);
      setDragging(true);
      setPull(distance);
    };

    const onEnd = () => {
      if (startY === null) return;
      startY = null;
      setDragging(false);
      if (distance < THRESHOLD) {
        distance = 0;
        setPull(0);
        return;
      }
      distance = 0;
      running = true;
      setBusy(true);
      setPull(THRESHOLD);
      void refresh.current().finally(() => {
        running = false;
        setBusy(false);
        setPull(0);
      });
    };

    el.addEventListener("touchstart", onStart, { passive: true });
    el.addEventListener("touchmove", onMove, { passive: false });
    el.addEventListener("touchend", onEnd);
    el.addEventListener("touchcancel", onEnd);
    return () => {
      el.removeEventListener("touchstart", onStart);
      el.removeEventListener("touchmove", onMove);
      el.removeEventListener("touchend", onEnd);
      el.removeEventListener("touchcancel", onEnd);
    };
  }, [ref, enabled]);

  return { pull, busy, dragging, ready: pull >= THRESHOLD };
}
