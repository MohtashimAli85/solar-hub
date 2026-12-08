import { useCallback, useEffect, useRef } from "react";
import { registerGoToTarget, unregisterGoToTarget } from "@/lib/goto";

export interface GoToTargetOptions {
  onReveal?: () => void;
}

export function useGoToTarget<T extends HTMLElement = HTMLDivElement>(id: string | null | undefined, options: GoToTargetOptions = {}) {
  const reveal = useRef(options.onReveal);

  useEffect(() => {
    reveal.current = options.onReveal;
  });

  return useCallback(
    (element: T | null) => {
      if (!id || !element) return;
      element.style.scrollMarginTop = "1rem";
      registerGoToTarget(id, { element, reveal: () => reveal.current?.() });
      return () => unregisterGoToTarget(id, element);
    },
    [id],
  );
}
