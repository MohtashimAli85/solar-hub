import { listen, type UnlistenFn } from "@/lib/transport";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import {
  assignMeterRange,
  onboardBill,
  getEnergySummary,
  removeMeterAssignment,
  removeMeterReading,
  saveLastBillUnits,
  setBillRates,
  saveMeterReadings,
  setActiveMeter,
  setMeters,
  setBillReading,
  setStandbyWatts,
  setMeterAlert,
} from "@/lib/tauri";
import type { BillEntry, EnergySummary, MeterInfo, MeterNumber } from "@/lib/types";

export function energyEventName(sn?: string): string {
  if (sn === undefined) return "energy://updated";
  return `energy://updated/watchpower/${sn.replace(/[^A-Za-z0-9_-]/g, "_")}`;
}

export function useEnergyUnits(sn?: string) {
  const queryClient = useQueryClient();
  const summaryKey = ["energy", "summary", sn ?? "solar_of_things"] as const;

  const summaryQuery = useQuery({
    queryKey: summaryKey,
    queryFn: () => getEnergySummary(sn),
    refetchInterval: 5 * 60_000,
  });

  useEffect(() => {
    let unlisten: UnlistenFn | undefined;
    const key = ["energy", "summary", sn ?? "solar_of_things"];
    let active = true;
    listen<EnergySummary>(energyEventName(sn), (event) => {
      queryClient.setQueryData(key, event.payload);
    }).then((fn) => {
      if (active) unlisten = fn;
      else fn();
    });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [queryClient, sn]);

  const store = (summary: EnergySummary) => queryClient.setQueryData(summaryKey, summary);

  const saveReading = useMutation({
    mutationFn: ({ day, time }: { day: number; time: string }) => setBillReading(day, time, sn),
    onSuccess: store,
  });

  const saveStandby = useMutation({
    mutationFn: (watts: number) => setStandbyWatts(watts, sn),
    onSuccess: store,
  });

  const saveMeterAlert = useMutation({
    mutationFn: (units: number | null) => setMeterAlert(units, sn),
    onSuccess: store,
  });

  const switchMeter = useMutation({
    mutationFn: ({ meter, at }: { meter: MeterNumber; at: string | null }) => setActiveMeter(meter, at, sn),
    onSuccess: store,
  });

  const assignRange = useMutation({
    mutationFn: ({ from, to, meter }: { from: string; to: string; meter: MeterNumber }) => assignMeterRange(from, to, meter, sn),
    onSuccess: store,
  });

  const removeAssignment = useMutation({
    mutationFn: (from: string) => removeMeterAssignment(from, sn),
    onSuccess: store,
  });

  const saveReadings = useMutation({
    mutationFn: ({
      baseAt,
      base,
      at,
      values,
    }: {
      baseAt: string | null;
      base: Record<number, number>;
      at: string | null;
      values: Record<number, number>;
    }) => saveMeterReadings(baseAt, base, at, values, sn),
    onSuccess: store,
  });

  const saveBillUnits = useMutation({
    mutationFn: ({ start = null, values }: { start?: string | null; values: Record<number, number> }) =>
      saveLastBillUnits(start, values, sn),
    onSuccess: store,
  });

  const saveMeters = useMutation({
    mutationFn: (meters: MeterInfo[]) => setMeters(meters, sn),
    onSuccess: store,
  });

  const saveRates = useMutation({
    mutationFn: ({ fpa, qtr, adjustment }: { fpa: number; qtr: number; adjustment: number }) => setBillRates(fpa, qtr, adjustment, sn),
    onSuccess: store,
  });

  const saveBill = useMutation({
    mutationFn: (entry: BillEntry) => onboardBill(entry, sn),
    onSuccess: store,
  });

  const removeReading = useMutation({
    mutationFn: (at: string) => removeMeterReading(at, sn),
    onSuccess: store,
  });

  return {
    summary: summaryQuery.data,
    isLoading: summaryQuery.isLoading,
    saveReading,
    saveStandby,
    saveMeterAlert,
    switchMeter,
    assignRange,
    removeAssignment,
    saveReadings,
    removeReading,
    saveBillUnits,
    saveMeters,
    saveRates,
    saveBill,
  };
}
