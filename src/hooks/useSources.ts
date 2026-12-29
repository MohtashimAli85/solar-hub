import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  addWatchpowerAppliance,
  getBmsCheck,
  getLocalAlertLog,
  getLocalHistory,
  getSources,
  getWatchpowerAppliances,
  getWatchpowerLoads,
  markWatchpowerLoad,
  removeWatchpowerLoad,
  saveWatchpowerLoad,
  getWatchpowerOutlook,
  getWatchpowerReading,
  getWatchpowerSunLoads,
  removeWatchpowerAppliance,
  setWatchpowerPanelWatts,
  updateWatchpowerAppliance,
} from "@/lib/tauri";
import type { ApplianceList, ApplianceSpec, HouseholdDevice, LoadKind, WatchLoad, WatchLoadMark } from "@/lib/types";

export const SOURCES_KEY = ["sources"] as const;

export const readingKey = (sn: string) => ["watchpower", "reading", sn] as const;

export function useSources(enabled = true) {
  return useQuery({
    queryKey: SOURCES_KEY,
    queryFn: getSources,
    enabled,
    staleTime: 5 * 60_000,
  });
}

export function useWatchpowerReading(sn: string) {
  return useQuery({
    queryKey: readingKey(sn),
    queryFn: () => getWatchpowerReading(sn),
    refetchInterval: (query) => (query.state.data?.live ? 3_000 : 60_000),
  });
}

export function useLiveHistory(enabled: boolean) {
  return useQuery({
    queryKey: ["local", "history"],
    queryFn: getLocalHistory,
    enabled,
    refetchInterval: 5_000,
  });
}

export function useBmsCheck(batteryType: string | null, enabled: boolean) {
  return useQuery({
    queryKey: ["local", "bms-check", batteryType],
    queryFn: () => getBmsCheck(batteryType),
    enabled,
    refetchInterval: 10_000,
  });
}

export function useAlertLog(enabled: boolean) {
  return useQuery({
    queryKey: ["local", "alert-log"],
    queryFn: getLocalAlertLog,
    enabled,
    refetchInterval: 5_000,
  });
}

export function useRefreshWatchpowerReading(sn: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () => getWatchpowerReading(sn, true),
    onSuccess: (reading) => queryClient.setQueryData(readingKey(sn), reading),
  });
}

export const outlookKey = (sn: string) => ["watchpower", "outlook", sn] as const;

export function useWatchpowerOutlook(sn: string) {
  return useQuery({
    queryKey: outlookKey(sn),
    queryFn: () => getWatchpowerOutlook(sn),
    refetchInterval: 5 * 60_000,
  });
}

export function useRefreshWatchpowerOutlook(sn: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () => getWatchpowerOutlook(sn, true),
    onSuccess: (outlook) => queryClient.setQueryData(outlookKey(sn), outlook),
  });
}

export function useSaveWatchpowerPanelWatts(sn: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (watts: number | null) => setWatchpowerPanelWatts(sn, watts),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: outlookKey(sn) }),
  });
}

const appliancesKey = ["watchpower", "appliances"] as const;

export function useWatchpowerSunLoads(sn: string) {
  return useQuery({
    queryKey: ["watchpower", "sun-loads", sn],
    queryFn: () => getWatchpowerSunLoads(sn),
    refetchInterval: 5 * 60_000,
  });
}

export function useWatchpowerAppliances() {
  const queryClient = useQueryClient();
  const appliances = useQuery({ queryKey: appliancesKey, queryFn: getWatchpowerAppliances });
  const settle = (next: ApplianceList) => {
    queryClient.setQueryData(appliancesKey, next);
    void queryClient.invalidateQueries({ queryKey: ["watchpower", "sun-loads"] });
  };
  const add = useMutation({
    mutationFn: ({ name, appliance }: { name: string; appliance: ApplianceSpec }) => addWatchpowerAppliance(name, appliance),
    onSuccess: settle,
  });
  const update = useMutation({ mutationFn: (device: HouseholdDevice) => updateWatchpowerAppliance(device), onSuccess: settle });
  const remove = useMutation({ mutationFn: (id: string) => removeWatchpowerAppliance(id), onSuccess: settle });
  return { appliances, add, update, remove };
}

export function useWatchpowerLoads(sn: string) {
  const queryClient = useQueryClient();
  const key = ["watchpower", "loads", sn] as const;
  const refreshAdvice = () => queryClient.invalidateQueries({ queryKey: ["watchpower", "sun-loads", sn] });
  const loads = useQuery({ queryKey: key, queryFn: () => getWatchpowerLoads(sn) });
  const settle = (next: WatchLoad[]) => {
    queryClient.setQueryData(key, next);
    void refreshAdvice();
  };
  const save = useMutation({ mutationFn: (load: WatchLoad) => saveWatchpowerLoad(sn, load), onSuccess: settle });
  const remove = useMutation({ mutationFn: (kind: LoadKind) => removeWatchpowerLoad(sn, kind), onSuccess: settle });
  return { loads, save, remove };
}

export function useMarkWatchpowerLoad(sn: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({ kind, mark }: { kind: LoadKind; mark: WatchLoadMark | null }) => markWatchpowerLoad(sn, kind, mark),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["watchpower", "sun-loads", sn] }),
  });
}
