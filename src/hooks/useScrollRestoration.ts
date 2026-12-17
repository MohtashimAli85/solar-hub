import { type RefObject, useEffect, useLayoutEffect, useRef } from "react";

export function useScrollRestoration(
  scroller: RefObject<HTMLElement | null>,
  content: RefObject<HTMLElement | null>,
  key: string,
  enabled: boolean,
) {
  const positions = useRef(new Map<string, number>());
  const current = useRef(key);
  const restoring = useRef(false);

  useEffect(() => {
    const el = scroller.current;
    if (!el || !enabled) return;
    const onScroll = () => {
      if (!restoring.current) positions.current.set(current.current, el.scrollTop);
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => el.removeEventListener("scroll", onScroll);
  }, [scroller, enabled]);

  useLayoutEffect(() => {
    const el = scroller.current;
    const inner = content.current;
    if (!el || !inner || !enabled) return;
    current.current = key;
    const target = positions.current.get(key) ?? 0;
    const apply = () => {
      el.scrollTop = target;
      return Math.abs(el.scrollTop - target) <= 1;
    };
    if (apply()) return;
    restoring.current = true;
    const interrupts = ["wheel", "touchstart", "keydown"] as const;
    const finish = () => {
      restoring.current = false;
      observer.disconnect();
      window.clearTimeout(timer);
      for (const name of interrupts) el.removeEventListener(name, finish);
    };
    const observer = new ResizeObserver(() => {
      if (apply()) finish();
    });
    observer.observe(inner);
    const timer = window.setTimeout(finish, 1500);
    for (const name of interrupts) el.addEventListener(name, finish, { passive: true });
    return finish;
  }, [scroller, content, key, enabled]);
}
