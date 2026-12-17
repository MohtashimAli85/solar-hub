import { useCallback, useSyncExternalStore } from "react";

const STORAGE_KEY = "solar-hub-setup-checklist-hidden";
const CHANGED = "solar-hub-setup-checklist-hidden-changed";

function subscribe(onChange: () => void) {
  window.addEventListener(CHANGED, onChange);
  window.addEventListener("storage", onChange);
  return () => {
    window.removeEventListener(CHANGED, onChange);
    window.removeEventListener("storage", onChange);
  };
}

export function useSetupChecklistHidden(watchpowerId?: string) {
  const key = watchpowerId ? `${STORAGE_KEY}:watchpower:${watchpowerId}` : STORAGE_KEY;
  const read = useCallback(() => {
    try {
      return localStorage.getItem(key) === "1";
    } catch {
      return false;
    }
  }, [key]);
  const hidden = useSyncExternalStore(subscribe, read, read);
  const hide = useCallback(() => {
    try {
      localStorage.setItem(key, "1");
    } catch {
      return;
    }
    window.dispatchEvent(new Event(CHANGED));
  }, [key]);
  return { hidden, hide };
}
