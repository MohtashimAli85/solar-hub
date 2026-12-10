import { GRID_CHARGE_LABELS, GRID_CHARGE_VARIANTS, gridChargeLine } from "@/components/automation/shared";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { chargeState } from "@/lib/batteryStatus";
import { fmtNumber } from "@/lib/format";
import type { AutomationConfig, AutomationStatus, BatteryReading, InverterSettings } from "@/lib/types";
import { cn } from "@/lib/utils";
import { Loader2 } from "lucide-react";

interface GridChargePanelProps {
  settings: InverterSettings | null;
  reading: BatteryReading | null;
  config: AutomationConfig | undefined;
  status: AutomationStatus | undefined;
  chargerPending: boolean;
  autoPending: boolean;
  onSetCharger: (value: string) => void;
  onSetAuto: (enabled: boolean) => void;
  onOpenSettings: () => void;
  className?: string;
}

function nowLine(settings: InverterSettings | null, reading: BatteryReading | null): string {
  if (!settings) return "Not read yet";
  const value = settings.charger_source_priority_value;
  if (value === 0) return `${settings.charger_source_priority} · not charging from the grid`;
  const amps = reading?.has_current && reading.current_a != null && chargeState(reading.current_a) === "charging" ? ` · charging at ${fmtNumber(reading.current_a, 1)} A` : "";
  return `${settings.charger_source_priority}${amps}`;
}

export function GridChargePanel({
  settings,
  reading,
  config,
  status,
  chargerPending,
  autoPending,
  onSetCharger,
  onSetAuto,
  onOpenSettings,
  className,
}: GridChargePanelProps) {
  const value = settings?.charger_source_priority_value;
  const gridOn = value === 1;
  const autoOn = config?.grid_charge_enabled ?? false;
  const appLine = status ? gridChargeLine(status) : null;
  const gridState = status?.grid_charge.state;

  return (
    <section className={cn("@container rounded-xl border border-border bg-card p-4 sm:p-5", className)}>
      <div className="flex items-center justify-between gap-2">
        <h3 className="text-label font-semibold uppercase tracking-wide text-muted-foreground">Grid charging</h3>
        {chargerPending || autoPending ? (
          <span className="flex items-center gap-1.5 text-xs text-muted-foreground">
            <Loader2 className="size-3 animate-spin" /> Saving…
          </span>
        ) : null}
      </div>
      <p className="mt-1 text-sm tabular-nums">{nowLine(settings, reading)}</p>

      <div className={cn("mt-3 flex items-center justify-between gap-3 rounded-lg border border-border px-3 py-2.5", chargerPending && "opacity-60")}>
        <div className="min-w-0">
          <p className="text-sm font-medium">Charge from grid</p>
          <p className="text-micro text-muted-foreground">
            {value == null
              ? "Not read yet"
              : !gridOn
                ? autoOn
                  ? "Off. The app turns it on when the battery needs it."
                  : "Off"
                : autoOn
                  ? `Stops at ${config?.grid_charge_max_soc ?? 50}%`
                  : "Won't stop by itself: turn on automatic grid charging below"}
          </p>
        </div>
        <Switch
          checked={gridOn}
          disabled={value == null || chargerPending}
          onCheckedChange={(next) => onSetCharger(next ? "1" : "0")}
        />
      </div>

      <div className={cn("mt-3 flex items-center justify-between gap-3 rounded-lg border border-border px-3 py-2.5", autoPending && "opacity-60")}>
        <div className="min-w-0">
          <p className="text-sm font-medium">Automatic grid charging</p>
          {config ? (
            appLine ? (
              <div className="mt-1 flex flex-wrap items-start gap-2">
                {gridState ? <Badge variant={GRID_CHARGE_VARIANTS[gridState]}>{GRID_CHARGE_LABELS[gridState]}</Badge> : null}
                <p className="min-w-0 flex-1 basis-40 text-micro leading-snug text-muted-foreground">{appLine}</p>
              </div>
            ) : (
              <p className="text-micro text-muted-foreground">
                {autoOn ? "Charges only when the battery can't ride out an outage and the sun can't fix it" : "Off"}
              </p>
            )
          ) : (
            <Skeleton className="mt-1 h-4 w-40" />
          )}
        </div>
        <Switch checked={autoOn} disabled={!config || autoPending} onCheckedChange={onSetAuto} />
      </div>

      <div className="mt-2 flex justify-end">
        <Button variant="ghost" size="sm" onClick={onOpenSettings}>
          Peak hours and limit in Settings
        </Button>
      </div>
    </section>
  );
}
