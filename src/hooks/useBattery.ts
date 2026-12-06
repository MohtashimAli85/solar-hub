import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { getBatteryReading, getBatterySetup } from "@/lib/tauri";
import { listen, type UnlistenFn } from "@/lib/transport";
import type { BatteryFeed } from "@/lib/batteryReading";
import type { BatteryReading, BatterySetup } from "@/lib/types";

export const BATTERY_READING_KEY = ["battery", "reading"] as const;
export const BATTERY_SETUP_KEY = ["battery", "setup"] as const;

function capturedMs(reading: BatteryReading | null): number {
  const value = reading?.captured_at ? new Date(reading.captured_at).getTime() : NaN;
  return Number.isFinite(value) ? value : -Infinity;
}

function newer(current: BatteryReading | null, incoming: BatteryReading | null): BatteryReading | null {
  if (!current) return incoming;
  if (!incoming) return current;
  return capturedMs(incoming) >= capturedMs(current) ? incoming : current;
}

export function useBatterySetup() {
  return useQuery({ queryKey: BATTERY_SETUP_KEY, queryFn: getBatterySetup });
}

export function useBattery(enabled = true): BatteryFeed & { setup: BatterySetup | null; isLoading: boolean } {
  const queryClient = useQueryClient();

  const readingQuery = useQuery({
    queryKey: BATTERY_READING_KEY,
    queryFn: async () => newer(queryClient.getQueryData<BatteryReading | null>(BATTERY_READING_KEY) ?? null, (await getBatteryReading()) ?? null),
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
    void listen<BatteryReading>("battery://reading", (event) =>
      queryClient.setQueryData<BatteryReading | null>(BATTERY_READING_KEY, (current) => newer(current ?? null, event.payload)),
    ).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [enabled, queryClient]);

  const setup = setupQuery.data ?? null;
  const expectedKind = setup ? (setup.source === "unset" ? "none" : setup.source) : null;
  const rawReading = readingQuery.data ?? null;
  const reading = rawReading && expectedKind && rawReading.kind === expectedKind ? rawReading : null;
  const isLoading = enabled && (setupQuery.isLoading || readingQuery.isLoading);

  return {
    source: setup?.source ?? (setupQuery.isError ? "ble" : null),
    reading,
    deviceName: setup?.ble_device?.name ?? null,
    setup,
    isLoading,
  };
}
