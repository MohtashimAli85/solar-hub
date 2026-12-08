import { useCallback, useSyncExternalStore } from "react";

const STORAGE_KEY = "solar-hub-setup-checklist-hidden";
const CHANGED = "solar-hub-setup-checklist-hidden-changed";

function read(): boolean {
  try {
    return localStorage.getItem(STORAGE_KEY) === "1";
  } catch {
    return false;
  }
}

function subscribe(onChange: () => void) {
  window.addEventListener(CHANGED, onChange);
  window.addEventListener("storage", onChange);
  return () => {
    window.removeEventListener(CHANGED, onChange);
    window.removeEventListener("storage", onChange);
  };
}

export function useSetupChecklistHidden() {
  const hidden = useSyncExternalStore(subscribe, read, read);
  const hide = useCallback(() => {
    try {
      localStorage.setItem(STORAGE_KEY, "1");
    } catch {
      return;
    }
    window.dispatchEvent(new Event(CHANGED));
  }, []);
  return { hidden, hide };
}
