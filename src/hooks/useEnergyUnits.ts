import { listen, type UnlistenFn } from "@/lib/transport";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import {
  assignMeterRange,
  getEnergySummary,
  removeMeterAssignment,
  removeMeterReading,
  saveLastBillUnits,
  setBillRates,
  saveMeterReadings,
  setActiveMeter,
  setBillReading,
  setStandbyWatts,
} from "@/lib/tauri";
import type { EnergySummary, MeterNumber } from "@/lib/types";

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
      base1,
      base2,
      at,
      meter1,
      meter2,
    }: {
      baseAt: string | null;
      base1: number;
      base2: number;
      at: string | null;
      meter1: number;
      meter2: number;
    }) => saveMeterReadings(baseAt, base1, base2, at, meter1, meter2, sn),
    onSuccess: store,
  });

  const saveBillUnits = useMutation({
    mutationFn: ({ start = null, meter1, meter2 }: { start?: string | null; meter1: number; meter2: number }) =>
      saveLastBillUnits(start, meter1, meter2, sn),
    onSuccess: store,
  });

  const saveRates = useMutation({
    mutationFn: ({ fpa, qtr, adjustment }: { fpa: number; qtr: number; adjustment: number }) => setBillRates(fpa, qtr, adjustment, sn),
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
    switchMeter,
    assignRange,
    removeAssignment,
    saveReadings,
    removeReading,
    saveBillUnits,
    saveRates,
  };
}
