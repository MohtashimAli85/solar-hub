import { useCallback, useEffect, useRef, useState } from "react";
import type { Tab } from "@/components/layout/AppNav";
import { pushHistory, startHistory, stepHistory } from "@/lib/gestures";

export function useTabHistory(isVisible: (tab: Tab) => boolean) {
  const [history, setHistory] = useState(() => startHistory<Tab>("dashboard"));
  const visible = useRef(isVisible);

  useEffect(() => {
    visible.current = isVisible;
  }, [isVisible]);

  const navigate = useCallback((tab: Tab) => setHistory((current) => pushHistory(current, tab)), []);
  const step = useCallback(
    (direction: -1 | 1) => setHistory((current) => stepHistory(current, direction, visible.current)?.history ?? current),
    [],
  );
  const back = useCallback(() => step(-1), [step]);
  const forward = useCallback(() => step(1), [step]);

  return {
    tab: history.entries[history.index],
    navigate,
    back,
    forward,
    canBack: stepHistory(history, -1, isVisible) !== null,
    canForward: stepHistory(history, 1, isVisible) !== null,
  };
}
