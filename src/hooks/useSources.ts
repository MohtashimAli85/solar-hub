import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { getSources, getWatchpowerOutlook, getWatchpowerReading, setWatchpowerPanelWatts } from "@/lib/tauri";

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
    refetchInterval: 60_000,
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
