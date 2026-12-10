import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { cn } from "@/lib/utils";
import { getAutomationConfig, getGeyserJobs, getGeyserRemote, pressGeyserButton, switchGeyser, toggleGeyserElement } from "@/lib/tauri";
import type { GeyserJob, GeyserJobKey } from "@/lib/types";

const PRESS_BUTTONS: { key: GeyserJobKey; label: string }[] = [
  { key: "800", label: "800 W" },
  { key: "1200", label: "1200 W" },
  { key: "up", label: "Temp +" },
  { key: "down", label: "Temp −" },
];

const JOB_LABELS: Record<GeyserJobKey, string> = {
  "800": "800 W",
  "1200": "1200 W",
  up: "Temp +",
  down: "Temp −",
  on: "On",
  off: "Off",
};

const REMOTE_KEY = ["geyser", "remote"] as const;
const JOBS_KEY = ["geyser", "jobs"] as const;
const STATUS_KEY = ["automation", "status"] as const;
const CONFIG_KEY = ["automation", "config"] as const;

const STATUS_RETRIES = 4;
const STATUS_REFRESH_MS = 30_000;
const STATUS_RECHECK_MS = 15_000;
const JOBS_POLL_MS = 1_500;
const retryDelay = (attempt: number) => Math.min(5_000 * 2 ** attempt, 20_000);
const isActive = (job: GeyserJob) => job.phase === "queued" || job.phase === "working";

function runAction(key: GeyserJobKey, watts: number) {
  switch (key) {
    case "800":
    case "1200":
      return toggleGeyserElement(key);
    case "up":
    case "down":
      return pressGeyserButton(key);
    case "on":
      return switchGeyser(watts);
    case "off":
      return switchGeyser(null);
  }
}

export function GeyserRemotePanel({ disabled = false, className }: { disabled?: boolean; className?: string }) {
  const queryClient = useQueryClient();
  const [checking, setChecking] = useState(false);
  const [target, setTarget] = useState<number | null>(null);
  const remote = useQuery({
    queryKey: REMOTE_KEY,
    queryFn: getGeyserRemote,
    enabled: checking,
    retry: STATUS_RETRIES,
    retryDelay,
    refetchInterval: (query) => (query.state.status === "error" ? STATUS_RECHECK_MS : STATUS_REFRESH_MS),
  });
  const config = useQuery({ queryKey: CONFIG_KEY, queryFn: getAutomationConfig, enabled: checking });
  const jobs = useQuery({
    queryKey: JOBS_KEY,
    queryFn: getGeyserJobs,
    enabled: checking,
    refetchInterval: (query) => (query.state.data?.some(isActive) ? JOBS_POLL_MS : false),
  });
  const act = useMutation({
    mutationFn: ({ key, watts }: { key: GeyserJobKey; watts: number }) => runAction(key, watts),
    onSettled: () => {
      queryClient.invalidateQueries({ queryKey: JOBS_KEY });
      queryClient.invalidateQueries({ queryKey: STATUS_KEY });
    },
  });
  const levels = config.data
    ? [config.data.geyser_low_watts, config.data.geyser_high_watts, config.data.geyser_low_watts + config.data.geyser_high_watts].sort((a, b) => a - b)
    : [800, 1200, 2000];
  const level = target ?? levels[0];
  const press = (key: GeyserJobKey) => act.mutate({ key, watts: level });
  const status = remote.data;
  const trying = remote.failureCount > 0 && remote.isFetching && !remote.isError;

  if (!checking) {
    return (
      <div className="flex items-center justify-between gap-2">
        <span className="text-sm text-muted-foreground">Geyser remote</span>
        <Button variant="outline" size="sm" onClick={() => setChecking(true)} disabled={disabled}>
          Connect
        </Button>
      </div>
    );
  }
  return (
    <div className={cn("space-y-3 rounded-lg border border-border p-3", className)}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-sm font-medium">
          {remote.isError
            ? "Not reachable"
            : trying
              ? "Couldn't reach the geyser remote — trying again…"
              : remote.isLoading
                ? "Connecting…"
                : status
                  ? `Connected${status.rssi != null ? ` · Wi-Fi ${status.rssi} dBm` : ""}`
                  : "Not reachable"}
        </p>
        <div className="flex items-center gap-1">
          <Button variant="ghost" size="sm" onClick={() => remote.refetch()} disabled={remote.isFetching}>
            <RefreshCw className={remote.isFetching ? "animate-spin motion-reduce:animate-none" : undefined} />
            Refresh
          </Button>
          <Button variant="ghost" size="sm" onClick={() => setChecking(false)}>
            Close
          </Button>
        </div>
      </div>
      <p className="text-xs text-muted-foreground">
        The geyser stays on; 800 W and 1200 W each toggle one element (both on is 2000 W, both off draws nothing). On and Off work out which
        elements to press from the load and check it. A press that doesn't get through is retried for about 2 minutes, and never repeated
        while it may already have gone out. The app never presses the geyser's own Power button.
      </p>
      <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
        {PRESS_BUTTONS.map((button) => (
          <Button
            key={button.key}
            variant="outline"
            size="sm"
            className="tabular-nums"
            onClick={() => press(button.key)}
            disabled={disabled || act.isPending}
          >
            {button.label}
          </Button>
        ))}
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <Select value={String(level)} onValueChange={(value) => value && setTarget(Number(value))} disabled={disabled}>
          <SelectTrigger size="sm" aria-label="Level for On" className="w-24 tabular-nums">
            <SelectValue>{level} W</SelectValue>
          </SelectTrigger>
          <SelectContent>
            {levels.map((watts) => (
              <SelectItem key={watts} value={String(watts)}>
                {watts} W
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Button variant="outline" size="sm" onClick={() => press("on")} disabled={disabled || act.isPending}>
          On
        </Button>
        <Button variant="outline" size="sm" onClick={() => press("off")} disabled={disabled || act.isPending}>
          Off
        </Button>
      </div>
      {(jobs.data ?? []).map((job) => (
        <div key={job.key} className="flex flex-wrap items-center justify-between gap-2">
          <p className={cn("text-sm", job.phase === "failed" ? "text-destructive" : "text-muted-foreground")}>
            <span className="font-medium">{JOB_LABELS[job.key]}</span>: {job.message}
          </p>
          {job.phase === "failed" ? (
            <Button variant="outline" size="sm" onClick={() => press(job.key)} disabled={disabled || act.isPending}>
              Try again
            </Button>
          ) : null}
        </div>
      ))}
      {remote.error ? (
        <p className="text-sm text-destructive">{String(remote.error)} The app keeps checking and shows it as soon as the geyser remote answers.</p>
      ) : null}
      {act.error ? <p className="text-sm text-destructive">{String(act.error)}</p> : null}
    </div>
  );
}
