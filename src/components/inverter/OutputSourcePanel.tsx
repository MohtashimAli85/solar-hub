import { clock } from "@/components/automation/shared";
import { GridChargeRow, type GridChargeControl } from "@/components/inverter/GridChargeRow";
import { OutputHold } from "@/components/inverter/OutputHold";
import { SmartLoadRow } from "@/components/inverter/SmartLoadRow";
import { GoToAnchor } from "@/components/layout/GoToAnchor";
import { InfoHint } from "@/components/shared/InfoHint";
import { Button } from "@/components/ui/button";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { Timed } from "@/hooks/useTimed";
import { OUTPUT_MODES } from "@/lib/types";
import type { InverterSettings, UsualOutage } from "@/lib/types";
import { cn } from "@/lib/utils";
import { Loader2 } from "lucide-react";

const MODE_HINTS: Record<string, string> = {
  "0": "Solar: panels first, then grid. The battery only powers the house when both are gone.",
  "1": "SBG: panels first, then battery, then grid.",
  "2": "Utility: grid first, then battery. The panels don't power the house.",
};

interface OutputSourcePanelProps {
  settings: InverterSettings | null;
  pending: boolean;
  smartLoadPending: boolean;
  onSet: (mode: string) => void;
  onSetSmartLoad: (enabled: boolean) => void;
  gridCharge?: GridChargeControl;
  timed?: { output: Timed; smartLoad: Timed; updatedAt: number; blocked?: string };
  outages?: UsualOutage[];
  drainPerHour?: number;
  hold?: { until: string; busy: boolean; error: string | null; onRelease: () => void };
  onRefresh?: () => void;
  refreshing?: boolean;
  disabled?: boolean;
  title?: string;
  compact?: boolean;
  className?: string;
}

export function OutputSourcePanel({
  settings,
  pending,
  smartLoadPending,
  onSet,
  onSetSmartLoad,
  gridCharge,
  timed,
  outages,
  drainPerHour = 0,
  hold,
  disabled,
  title = "Output source",
  compact = false,
  className,
}: OutputSourcePanelProps) {
  const currentValue = settings?.output_source_priority_value;
  const held = timed?.output.run != null;

  return (
    <section
      className={cn(
        "@container rounded-xl border border-border bg-card",
        compact ? "p-4" : "p-4 sm:p-5",
        className,
      )}
    >
      <div className="flex items-center justify-between gap-2">
        <h3 className="text-label font-semibold uppercase tracking-wide text-muted-foreground">
          {title}{" "}
          <InfoHint text="Solar: panels, then grid. SBG: panels, then battery, then grid. Utility: grid, then battery — the panels don't power the house." label="About output source" />
        </h3>
        {pending || smartLoadPending || gridCharge?.chargerPending || gridCharge?.autoPending ? (
          <span className="flex items-center gap-1.5 text-xs text-muted-foreground">
            <Loader2 className="size-3 animate-spin" /> Saving…
          </span>
        ) : null}
      </div>

      <ToggleGroup
        aria-label="Output source priority"
        value={currentValue != null ? [String(currentValue)] : []}
        onValueChange={(next) => {
          const mode = next[0] ?? (currentValue != null ? String(currentValue) : undefined);
          if (mode != null) onSet(mode);
        }}
        disabled={disabled || pending}
        spacing={1}
        className="mt-3 grid w-full grid-cols-3 rounded-lg border border-border p-1"
      >
        {OUTPUT_MODES.map((mode) => (
          <ToggleGroupItem
            key={mode.value}
            value={mode.value}
            className="h-auto rounded-md px-1.5 py-2 text-xs font-semibold tracking-wide sm:px-2 sm:text-sm pointer-coarse:py-3"
          >
            {mode.label}
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
      <p className="mt-2 text-micro leading-snug text-muted-foreground">
        {MODE_HINTS[String(currentValue ?? "")] ?? "Pick where the house draws power from."}
        {held || hold ? "" : " Changing it by hand pauses automation until the next window."}
      </p>
      {hold && !held ? (
        <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1">
          <p className="text-sm font-medium tabular-nums">Kept until {clock(hold.until)}</p>
          <Button size="sm" variant="outline" disabled={disabled || hold.busy} onClick={hold.onRelease}>
            Let the app decide now
          </Button>
          {hold.error ? (
            <p role="alert" className="w-full break-words text-sm text-destructive">
              {hold.error}
            </p>
          ) : null}
        </div>
      ) : null}
      {timed ? (
        <div className="mt-2 empty:hidden">
          <OutputHold
            timed={timed.output}
            updatedAt={timed.updatedAt}
            mode={currentValue != null ? String(currentValue) : null}
            soc={gridCharge?.soc ?? null}
            floor={gridCharge?.config?.min_soc_percent ?? null}
            blocked={timed.blocked}
            disabled={disabled || pending}
            outages={outages}
            drainPerHour={drainPerHour}
          />
        </div>
      ) : null}

      <div className="mt-3 grid gap-3">
        {gridCharge ? (
          <GoToAnchor id="inverter.charge">
            <GridChargeRow settings={settings} control={gridCharge} disabled={disabled} />
          </GoToAnchor>
        ) : null}

        <SmartLoadRow
          settings={settings}
          pending={smartLoadPending}
          disabled={disabled}
          timed={timed?.smartLoad}
          updatedAt={timed?.updatedAt ?? 0}
          blocked={timed?.blocked}
          onSet={onSetSmartLoad}
        />
      </div>
    </section>
  );
}
