import { Loader2, RefreshCw } from "lucide-react";
import { cn } from "@/lib/utils";

interface PullIndicatorProps {
  pull: number;
  busy: boolean;
  dragging: boolean;
  ready: boolean;
}

export function PullIndicator({ pull, busy, dragging, ready }: PullIndicatorProps) {
  const label = busy ? "Refreshing…" : ready ? "Release to refresh" : "Pull to refresh";
  return (
    <div
      aria-hidden={pull === 0}
      style={{ height: pull }}
      className={cn(
        "flex shrink-0 items-center justify-center gap-2 overflow-hidden text-xs text-muted-foreground",
        !dragging && "transition-[height] duration-200 motion-reduce:transition-none",
      )}
    >
      {pull > 0 ? (
        <>
          {busy ? (
            <Loader2 className="size-4 animate-spin motion-reduce:animate-none" />
          ) : (
            <RefreshCw
              className={cn("size-4 transition-transform motion-reduce:transition-none", ready && "rotate-180")}
            />
          )}
          <span role="status">{label}</span>
        </>
      ) : null}
    </div>
  );
}
