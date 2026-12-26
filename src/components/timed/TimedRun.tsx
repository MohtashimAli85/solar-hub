import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import type { TimedControl } from "@/lib/types";

const PASSING: Partial<Record<TimedControl["state"], string>> = { starting: "Starting…", ending: "Stopping…" };

export function TimedRun({
  run,
  title,
  facts = [],
  progress = null,
  stopLabel = "Stop now",
  busy,
  disabled,
  error,
  onChange,
  onStop,
}: {
  run: TimedControl;
  title: string;
  facts?: (string | null)[];
  progress?: number | null;
  stopLabel?: string;
  busy: boolean;
  disabled?: string;
  error: string | null;
  onChange: () => void;
  onStop: () => void;
}) {
  const passing = PASSING[run.state];
  const notice = passing
    ? (run.message ?? passing)
    : run.paused
      ? "Paused: the grid is off. It continues when the grid is back."
      : null;
  const line = facts.filter(Boolean).join(" · ");
  const failure = run.state === "failed" ? (run.message ?? "It didn't work. Try again.") : null;
  return (
    <div className="@container">
      <div className="grid gap-2 @xl:grid-cols-[minmax(0,1fr)_auto] @xl:items-center @xl:gap-x-4">
        <div className="min-w-0 space-y-0.5">
          <p className="text-sm font-medium tabular-nums">{title}</p>
          {line ? <p className="text-xs tabular-nums text-muted-foreground">{line}</p> : null}
        </div>
        <div className="order-last flex flex-wrap gap-2 @xl:order-none">
          <Button size="sm" variant="outline" disabled={busy || disabled != null} onClick={onChange}>
            Change
          </Button>
          <Button size="sm" variant="outline" disabled={busy || disabled != null} onClick={onStop}>
            {stopLabel}
          </Button>
        </div>
        <div className="space-y-2 empty:hidden @xl:col-span-2">
          {progress != null && !failure ? <Progress aria-label={title} value={Math.max(0, Math.min(100, progress))} /> : null}
          {notice ? (
            <p role="status" className="text-sm">
              {notice}
            </p>
          ) : null}
          {failure || error ? (
            <p role="alert" className="break-words text-sm text-destructive">
              {error ?? failure}
            </p>
          ) : null}
          {disabled ? <p className="text-micro text-muted-foreground">{disabled}</p> : null}
        </div>
      </div>
    </div>
  );
}
