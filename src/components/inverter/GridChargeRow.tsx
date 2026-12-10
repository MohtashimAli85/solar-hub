import { hourLabel } from "@/components/automation/shared";
import { SwitchRow } from "@/components/inverter/SwitchRow";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import type { AutomationConfig, AutomationStatus, InverterSettings } from "@/lib/types";
import { fmtNumber } from "@/lib/format";
import { cn } from "@/lib/utils";

export interface GridChargeControl {
  config: AutomationConfig | undefined;
  status: AutomationStatus | undefined;
  chargeAmps: number | null;
  chargerPending: boolean;
  autoPending: boolean;
  onSetCharger: (value: string) => void;
  onSetAuto: (enabled: boolean) => void;
  onOpenSettings: () => void;
}

function hourRange(start: number, end: number): string {
  const from = hourLabel(start);
  const to = hourLabel(end);
  const [fromHour, fromSuffix] = from.split(" ");
  return fromSuffix === to.split(" ")[1] ? `${fromHour}–${to}` : `${from}–${to}`;
}

function chargerState(value: number | null | undefined, amps: number | null): string {
  if (value == null) return "not read yet";
  if (value !== 1) return "off";
  return amps != null && amps > 0 ? `on — charging at ${fmtNumber(amps, 1)} A` : "on — not charging yet";
}

export function GridChargeRow({ settings, control, disabled, className }: { settings: InverterSettings | null; control: GridChargeControl; disabled?: boolean; className?: string }) {
  const { config, chargeAmps, chargerPending, autoPending, onSetCharger, onSetAuto, onOpenSettings } = control;
  const value = settings?.charger_source_priority_value;
  const autoOn = config?.grid_charge_enabled ?? false;
  const limit = config?.grid_charge_max_soc ?? 50;
  const peak = config?.avoid_grid_charge_peak ? `, never ${hourRange(config.peak_start_hour, config.peak_end_hour)}` : "";

  return (
    <div className={cn("flex flex-col gap-2.5 rounded-lg border border-border px-3 py-2.5", className)}>
      <SwitchRow
        title="Charge from grid"
        state={chargerState(value, chargeAmps)}
        description={`The grid fills the battery. ${autoOn ? `Stops at ${limit}%.` : "Won't stop by itself."}`}
        dim={disabled || chargerPending}
        control={<Switch checked={value === 1} disabled={disabled || value == null || chargerPending} onCheckedChange={(next) => onSetCharger(next ? "1" : "0")} />}
      />
      <SwitchRow
        className="border-t border-border pt-2.5"
        title="Let the app decide"
        state={autoOn ? "on" : "off"}
        dim={autoPending}
        description={
          <>
            {`Charges from the grid only in an emergency, up to ${limit}%${peak}`}{" "}
            <Button variant="ghost" size="sm" className="h-auto px-1 py-0 align-baseline text-micro font-medium underline pointer-coarse:h-auto" onClick={onOpenSettings}>
              Settings
            </Button>
          </>
        }
        control={config ? <Switch checked={autoOn} disabled={autoPending} onCheckedChange={onSetAuto} /> : <Skeleton className="h-5 w-9" />}
      />
    </div>
  );
}
