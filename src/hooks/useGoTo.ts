import { useEffect } from "react";
import type { Tab } from "@/components/layout/AppNav";
import { goTo, registerGoToNavigator } from "@/lib/goto";

export function useGoTo() {
  return goTo;
}

export function useGoToNavigator(navigate: (tab: Tab) => boolean) {
  useEffect(() => {
    registerGoToNavigator(navigate);
    return () => registerGoToNavigator(null);
  }, [navigate]);
}
