import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { STATUS_KEY } from "@/hooks/useAutomation";
import { SETTINGS_KEY } from "@/hooks/useInverterSettings";
import { SNAPSHOT_KEY } from "@/hooks/useInverterSnapshot";
import { startTimed, stopTimed } from "@/lib/tauri";
import type { AutomationStatus, TimedKind, TimedRequest } from "@/lib/types";

export function useTimed(control: TimedKind, status: AutomationStatus | undefined) {
  const queryClient = useQueryClient();
  const lock = useRef(false);
  const run = status?.timed?.find((entry) => entry.control === control) ?? null;

  const refreshInverter = () => {
    void queryClient.invalidateQueries({ queryKey: SETTINGS_KEY });
    void queryClient.invalidateQueries({ queryKey: SNAPSHOT_KEY });
  };
  const settle = () => {
    lock.current = false;
    void queryClient.invalidateQueries({ queryKey: STATUS_KEY });
    refreshInverter();
  };

  const state = run?.state ?? "none";
  const seen = useRef(state);
  useEffect(() => {
    if (seen.current === state) return;
    seen.current = state;
    void queryClient.invalidateQueries({ queryKey: SETTINGS_KEY });
  }, [queryClient, state]);

  const start = useMutation({
    mutationFn: startTimed,
    onSuccess: (timed) => {
      if (!timed) return;
      queryClient.setQueryData(STATUS_KEY, (previous: AutomationStatus | undefined) =>
        previous ? { ...previous, timed: [...(previous.timed ?? []).filter((entry) => entry.control !== control), timed] } : previous,
      );
    },
    onSettled: settle,
  });
  const stop = useMutation({ mutationFn: () => stopTimed(control), onSettled: settle });
  const failure = start.error ?? stop.error;

  const reset = () => {
    start.reset();
    stop.reset();
  };

  return {
    supported: status?.timed_defaults != null,
    defaults: status?.timed_defaults,
    run,
    busy: start.isPending || stop.isPending,
    error: failure ? String(failure) : null,
    reset,
    start: async (request: Omit<TimedRequest, "control">) => {
      if (lock.current) return false;
      lock.current = true;
      stop.reset();
      try {
        await start.mutateAsync({ control, ...request });
        return true;
      } catch {
        return false;
      }
    },
    stop: () => {
      if (lock.current) return;
      lock.current = true;
      start.reset();
      stop.mutate();
    },
  };
}

export type Timed = ReturnType<typeof useTimed>;
