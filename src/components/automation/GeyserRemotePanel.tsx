import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { getGeyserRemote, pressGeyserButton, toggleGeyserElement } from "@/lib/tauri";
import type { GeyserButton } from "@/lib/types";

type ElementButton = "800" | "1200";

const ELEMENT_BUTTONS: { name: ElementButton; label: string }[] = [
  { name: "800", label: "800 W" },
  { name: "1200", label: "1200 W" },
];

const TEMP_BUTTONS: { name: GeyserButton; label: string }[] = [
  { name: "up", label: "Temp +" },
  { name: "down", label: "Temp −" },
];

const REMOTE_KEY = ["geyser", "remote"] as const;
const STATUS_KEY = ["automation", "status"] as const;

export function GeyserRemotePanel({ disabled = false, className }: { disabled?: boolean; className?: string }) {
  const queryClient = useQueryClient();
  const [checking, setChecking] = useState(false);
  const remote = useQuery({
    queryKey: REMOTE_KEY,
    queryFn: getGeyserRemote,
    enabled: checking,
    retry: false,
  });
  const toggle = useMutation({
    mutationFn: toggleGeyserElement,
    onSettled: () => queryClient.invalidateQueries({ queryKey: STATUS_KEY }),
  });
  const press = useMutation({ mutationFn: pressGeyserButton });
  const status = remote.data;
  const busy = toggle.isPending || press.isPending;
  const error = remote.error ?? toggle.error ?? press.error;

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
          {remote.isLoading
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
        The geyser stays on; 800 W and 1200 W each toggle one element (both on is 2000 W, both off draws nothing). The app checks each press
        on the load. It never presses On/Off.
      </p>
      <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
        {ELEMENT_BUTTONS.map((button) => (
          <Button
            key={button.name}
            variant="outline"
            size="sm"
            className="tabular-nums"
            onClick={() => toggle.mutate(button.name)}
            disabled={disabled || !status || busy}
          >
            {button.label}
          </Button>
        ))}
        {TEMP_BUTTONS.map((button) => (
          <Button key={button.name} variant="outline" size="sm" onClick={() => press.mutate(button.name)} disabled={disabled || !status || busy}>
            {button.label}
          </Button>
        ))}
      </div>
      {error ? <p className="text-sm text-destructive">{String(error)}</p> : null}
    </div>
  );
}
