import { focusManager } from "@tanstack/react-query";
import { useEffect } from "react";
import { refreshDue } from "@/lib/gestures";

export function useRefreshOnFocus(enabled: boolean) {
  useEffect(() => {
    let last: number | null = null;
    focusManager.setEventListener((handleFocus) => {
      const onWake = () => {
        if (!enabled || document.visibilityState !== "visible") return;
        const now = Date.now();
        if (!refreshDue(now, last)) return;
        last = now;
        handleFocus();
      };
      window.addEventListener("focus", onWake);
      document.addEventListener("visibilitychange", onWake);
      return () => {
        window.removeEventListener("focus", onWake);
        document.removeEventListener("visibilitychange", onWake);
      };
    });
  }, [enabled]);
}
