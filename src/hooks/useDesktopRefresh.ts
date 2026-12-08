import { useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";
import { toast } from "sonner";
import { SNAPSHOT_KEY } from "@/hooks/useInverterSnapshot";
import { outlookKey, readingKey } from "@/hooks/useSources";
import { getWatchpowerOutlook, getWatchpowerReading, refreshForecast } from "@/lib/tauri";

interface RefreshTarget {
  watchpowerSn: string | null;
  forecast: boolean;
}

export function useDesktopRefresh({ watchpowerSn, forecast }: RefreshTarget) {
  const queryClient = useQueryClient();

  return useCallback(async () => {
    const backend: Promise<unknown>[] = [];
    if (watchpowerSn) {
      backend.push(
        getWatchpowerReading(watchpowerSn, true).then((reading) => queryClient.setQueryData(readingKey(watchpowerSn), reading)),
        getWatchpowerOutlook(watchpowerSn, true).then((outlook) => queryClient.setQueryData(outlookKey(watchpowerSn), outlook)),
      );
    } else {
      backend.push(queryClient.refetchQueries({ queryKey: SNAPSHOT_KEY }));
      if (forecast) backend.push(refreshForecast());
    }
    const [, ...results] = await Promise.allSettled([
      queryClient.refetchQueries({ type: "active" }, { cancelRefetch: false }),
      ...backend,
    ]);
    const failed =
      results.some((result) => result.status === "rejected") ||
      queryClient.getQueryCache().findAll({ type: "active" }).some((query) => query.state.status === "error");
    if (failed) toast.error("Couldn't refresh everything");
  }, [queryClient, watchpowerSn, forecast]);
}
