import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { getSources, getWatchpowerReading } from "@/lib/tauri";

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
