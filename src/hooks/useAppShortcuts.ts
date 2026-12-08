import { useEffect, useRef } from "react";
import type { Tab } from "@/components/layout/AppNav";
import { isTypingTarget } from "@/lib/dom";
import { shortcutIndex } from "@/lib/gestures";
import { isAndroidApp } from "@/lib/transport";

interface ShortcutOptions {
  enabled: boolean;
  tabs: { id: Tab }[];
  onSelect: (tab: Tab) => void;
  onBack: () => void;
  onForward: () => void;
  onRefresh: () => void;
}

export function useAppShortcuts(options: ShortcutOptions) {
  const latest = useRef(options);

  useEffect(() => {
    latest.current = options;
  });

  const { enabled } = options;

  useEffect(() => {
    if (!enabled || isAndroidApp) return;

    const onKeyDown = (event: KeyboardEvent) => {
      if (!event.metaKey || event.ctrlKey || event.altKey || event.shiftKey || isTypingTarget(event.target)) return;
      const { tabs, onSelect, onBack, onForward, onRefresh } = latest.current;
      const index = shortcutIndex(event.key, tabs.length);
      if (index !== null) {
        event.preventDefault();
        onSelect(tabs[index].id);
      } else if (event.key === ",") {
        if (!tabs.some(({ id }) => id === "settings")) return;
        event.preventDefault();
        onSelect("settings");
      } else if (event.key === "r") {
        event.preventDefault();
        onRefresh();
      } else if (event.key === "[") {
        event.preventDefault();
        onBack();
      } else if (event.key === "]") {
        event.preventDefault();
        onForward();
      }
    };

    const onMouseUp = (event: MouseEvent) => {
      if (event.button !== 3 && event.button !== 4) return;
      event.preventDefault();
      if (event.button === 3) latest.current.onBack();
      else latest.current.onForward();
    };

    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("mouseup", onMouseUp);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("mouseup", onMouseUp);
    };
  }, [enabled]);
}
