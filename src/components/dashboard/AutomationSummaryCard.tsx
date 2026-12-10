import { InfoHint } from "@/components/shared/InfoHint";
import { automationPhaseLabel, clock, gridChargeLine, PHASE_HINTS, PHASE_VARIANTS, relativeUntil } from "@/components/automation/shared";
import { Skeleton } from "@/components/ui/skeleton";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { AutomationStatus } from "@/lib/types";
import { ArrowRight, BrainCircuit } from "lucide-react";

function planLine(status: AutomationStatus): string | null {
  if (status.phase === "night_on_battery" || status.phase === "night_verifying") {
    return status.reserve_soc != null ? `On battery until ${Math.round(status.reserve_soc)}%` : "On battery";
  }
  if (status.phase === "night_reserve") return "Reserve kept — Solar mode for the rest of the night";
  if (status.phase === "day") {
    return status.effective_mode === "SBG" ? "SBG — the sun is charging the battery" : "Solar mode — battery kept for tonight";
  }
  return null;
}

export interface GridChargerInfo {
  appDecides: boolean;
  limit: number;
}

function gridLineText(status: AutomationStatus, gridCharger: GridChargerInfo | null): string | null {
  const app = status.enabled ? gridChargeLine(status) : null;
  if (app) return app;
  if (!gridCharger) return null;
  return gridCharger.appDecides ? `Grid charging: on, stops at ${gridCharger.limit}%` : "Grid charging: on by hand, won't stop by itself";
}

export function AutomationSummaryCard({
  status,
  gridCharger = null,
  failed = false,
  onOpen,
}: {
  status: AutomationStatus | undefined;
  gridCharger?: GridChargerInfo | null;
  failed?: boolean;
  onOpen: () => void;
}) {
  if (!status) {
    return (
      <section className="flex h-full min-h-40 flex-col gap-3 rounded-xl border border-border bg-card p-4 sm:p-5">
        <h3 className="inline-flex items-center gap-2 text-label font-semibold uppercase tracking-wide text-muted-foreground">
          <BrainCircuit className="size-4" aria-hidden /> Automation
        </h3>
        {failed ? (
          <p className="text-sm text-muted-foreground">Couldn't load the automation status. It will retry on its own.</p>
        ) : (
          <div className="space-y-2">
            <Skeleton className="h-6 w-2/3" />
            <Skeleton className="h-4 w-full" />
            <Skeleton className="h-4 w-3/4" />
          </div>
        )}
      </section>
    );
  }
  const next = relativeUntil(status.next_check_at);
  const plan = planLine(status);
  const gridLine = gridLineText(status, gridCharger);
  const pausedAt = status.last_event ? clock(status.last_event.timestamp) : null;
  const text = !status.enabled
    ? "Off. Turn it on to let the agent plan tonight's battery use."
    : status.phase === "blocked"
      ? status.blocked_reason ?? "Needs setup."
      : status.phase === "paused" || status.phase === "user_hold"
        ? status.last_event
          ? `${pausedAt}: ${status.last_event.message}.`
          : "Paused until the next window."
        : status.ai_reason ?? "Waiting for the first check…";

  return (
    <section className="flex h-full flex-col gap-3 rounded-xl border border-border bg-card p-4 sm:p-5">
      <div className="flex items-center justify-between gap-2">
        <h3 className="inline-flex items-center gap-2 text-label font-semibold uppercase tracking-wide text-muted-foreground">
          <BrainCircuit className="size-4" aria-hidden /> Automation
        </h3>
        <div className="flex items-center gap-1.5">
          {status.enabled && status.dry_run ? (
            <>
              <span className="text-micro font-medium uppercase tracking-wide text-sky-600 dark:text-sky-400">dry run</span>
              <InfoHint text="The app decides but writes nothing to the inverter. It only shows what it would do." label="About dry run" />
            </>
          ) : null}
          <Badge variant={PHASE_VARIANTS[status.phase]}>{automationPhaseLabel(status.phase)}</Badge>
          {PHASE_HINTS[status.phase] ? <InfoHint text={PHASE_HINTS[status.phase]!} label="What this step means" /> : null}
        </div>
      </div>
      {plan && status.enabled ? <p className="text-lg font-semibold leading-tight tabular-nums">{plan}</p> : null}
      <p className="line-clamp-3 text-sm leading-snug text-muted-foreground">{text}</p>
      {gridLine ? <p className="text-sm leading-snug">{gridLine}</p> : null}
      <div className="mt-auto flex items-center justify-between gap-2 pt-1">
        <span className="text-xs tabular-nums text-muted-foreground">{status.enabled && next ? `Next check ${next}` : ""}</span>
        <Button variant="ghost" size="sm" onClick={onOpen}>
          Open <ArrowRight />
        </Button>
      </div>
    </section>
  );
}
