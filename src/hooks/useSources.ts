import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  addWatchpowerAppliance,
  getLocalHistory,
  getSources,
  getWatchpowerAppliances,
  getWatchpowerOutlook,
  getWatchpowerReading,
  getWatchpowerSunLoads,
  removeWatchpowerAppliance,
  setWatchpowerPanelWatts,
  updateWatchpowerAppliance,
} from "@/lib/tauri";
import type { ApplianceList, ApplianceSpec, HouseholdDevice } from "@/lib/types";

export const SOURCES_KEY = ["sources"] as const;

const readingKey = (sn: string) => ["watchpower", "reading", sn] as const;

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

export function useRefreshWatchpowerReading(sn: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () => getWatchpowerReading(sn, true),
    onSuccess: (reading) => queryClient.setQueryData(readingKey(sn), reading),
  });
}

const outlookKey = (sn: string) => ["watchpower", "outlook", sn] as const;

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
