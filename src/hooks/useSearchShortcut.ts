import { useEffect, useRef } from "react";
import { isTypingTarget } from "@/lib/dom";

interface SearchShortcutOptions {
  enabled: boolean;
  onToggle: () => void;
  onOpen: () => void;
  onOpenShortcuts: () => void;
}

export function useSearchShortcut(options: SearchShortcutOptions) {
  const latest = useRef(options);

  useEffect(() => {
    latest.current = options;
  });

  const { enabled } = options;

  useEffect(() => {
    if (!enabled) return;

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.altKey) return;
      const { onToggle, onOpen, onOpenShortcuts } = latest.current;
      if ((event.metaKey || event.ctrlKey) && !event.shiftKey && event.key.toLowerCase() === "k") {
        event.preventDefault();
        onToggle();
        return;
      }
      if (event.metaKey || event.ctrlKey || isTypingTarget(event.target)) return;
      if (event.key === "/") {
        event.preventDefault();
        onOpen();
      } else if (event.key === "?") {
        event.preventDefault();
        onOpenShortcuts();
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [enabled]);
}
