import { gridChargeLine } from "@/components/automation/shared";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import type { AutomationConfig, AutomationStatus, InverterSettings } from "@/lib/types";
import { cn } from "@/lib/utils";

export interface GridChargeControl {
  config: AutomationConfig | undefined;
  status: AutomationStatus | undefined;
  chargerPending: boolean;
  autoPending: boolean;
  onSetCharger: (value: string) => void;
  onSetAuto: (enabled: boolean) => void;
  onOpenSettings: () => void;
}

function subtitle(value: number | null | undefined, autoOn: boolean, limit: number): string {
  if (value == null) return "Not read yet";
  if (value === 1) return autoOn ? `On · stops at ${limit}%` : "On · won't stop by itself";
  return autoOn ? "Off · the app switches it on only in an emergency" : "Off · the battery charges from the sun only";
}

export function GridChargeRow({ settings, control, disabled }: { settings: InverterSettings | null; control: GridChargeControl; disabled?: boolean }) {
  const { config, status, chargerPending, autoPending, onSetCharger, onSetAuto, onOpenSettings } = control;
  const value = settings?.charger_source_priority_value;
  const autoOn = config?.grid_charge_enabled ?? false;
  const appLine = status ? gridChargeLine(status) : null;

  return (
    <div className={cn("mt-3 rounded-lg border border-border px-3 py-2.5", (disabled || chargerPending) && "opacity-60")}>
      <div className="flex items-center justify-between gap-3">
        <div className="min-w-0">
          <p className="text-sm font-medium">Charge from grid</p>
          <p className="text-micro text-muted-foreground">{subtitle(value, autoOn, config?.grid_charge_max_soc ?? 50)}</p>
        </div>
        <Switch checked={value === 1} disabled={disabled || value == null || chargerPending} onCheckedChange={(next) => onSetCharger(next ? "1" : "0")} />
      </div>
      <div className={cn("mt-2 flex items-center justify-between gap-3 border-t border-border pt-2", autoPending && "opacity-60")}>
        <div className="min-w-0">
          <p className="text-xs">Let the app decide (emergencies only)</p>
          {appLine ? <p className="text-micro leading-snug text-muted-foreground">{appLine}</p> : null}
        </div>
        {config ? <Switch checked={autoOn} disabled={autoPending} onCheckedChange={onSetAuto} /> : <Skeleton className="h-5 w-9" />}
      </div>
      <div className="mt-1 flex justify-end">
        <Button variant="link" size="sm" onClick={onOpenSettings}>
          Settings
        </Button>
      </div>
    </div>
  );
}
