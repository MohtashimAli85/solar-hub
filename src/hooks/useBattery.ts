import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { getBatteryReading, getBatterySetup } from "@/lib/tauri";
import { listen, type UnlistenFn } from "@/lib/transport";
import type { BatteryFeed } from "@/lib/batteryReading";
import type { BatteryReading, BatterySetup } from "@/lib/types";

export const BATTERY_READING_KEY = ["battery", "reading"] as const;
export const BATTERY_SETUP_KEY = ["battery", "setup"] as const;

export function useBatterySetup() {
  return useQuery({ queryKey: BATTERY_SETUP_KEY, queryFn: getBatterySetup });
}

export function useBattery(enabled = true): BatteryFeed & { setup: BatterySetup | null; isLoading: boolean } {
  const queryClient = useQueryClient();

  const readingQuery = useQuery({
    queryKey: BATTERY_READING_KEY,
    queryFn: async () => (await getBatteryReading()) ?? null,
    enabled,
  });

  const setupQuery = useQuery({
    queryKey: BATTERY_SETUP_KEY,
    queryFn: getBatterySetup,
    enabled,
  });

  useEffect(() => {
    if (!enabled) return;
    let unlisten: UnlistenFn | undefined;
    let cancelled = false;
    void listen<BatteryReading>("battery://reading", (event) => queryClient.setQueryData(BATTERY_READING_KEY, event.payload)).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [enabled, queryClient]);

  const setup = setupQuery.data ?? null;
  const isLoading = enabled && (setupQuery.isLoading || readingQuery.isLoading);

  return {
    source: setup?.source ?? (setupQuery.isError ? "ble" : null),
    reading: readingQuery.data ?? null,
    deviceName: setup?.ble_device?.name ?? null,
    setup,
    isLoading,
  };
}
