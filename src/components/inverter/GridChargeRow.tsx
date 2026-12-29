import { useState } from "react";
import { hourLabel } from "@/components/automation/shared";
import { GridChargeLimits } from "@/components/inverter/GridChargeLimits";
import { SwitchRow } from "@/components/inverter/SwitchRow";
import { TimedRun } from "@/components/timed/TimedRun";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { useNow } from "@/hooks/useNow";
import type { Timed } from "@/hooks/useTimed";
import { fmtNumber } from "@/lib/format";
import { clockTime, leftText, minutesLeft } from "@/lib/timed";
import type { AutomationConfig, AutomationStatus, InverterSettings, TimedControl } from "@/lib/types";
import { cn } from "@/lib/utils";

export interface GridChargeControl {
  config: AutomationConfig | undefined;
  status: AutomationStatus | undefined;
  statusUpdatedAt: number;
  timed: Timed;
  soc: number | null;
  chargeAmps: number | null;
  chargerPending: boolean;
  autoPending: boolean;
  /** Why the app's own charging can't be changed from here. */
  autoBlocked?: string;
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

function GridChargeRun({
  run,
  stillOn,
  control,
  onChange,
}: {
  run: TimedControl;
  stillOn: boolean;
  control: GridChargeControl;
  onChange: () => void;
}) {
  const now = useNow(5_000);
  const { soc, chargeAmps, chargerPending, timed, autoBlocked, onSetCharger } = control;
  const left = minutesLeft(run, control.statusUpdatedAt, now);
  const present = soc != null ? `${Math.round(soc)}%` : null;
  const target = run.soc != null ? `${Math.round(run.soc)}%` : null;
  const live = run.state !== "failed" && run.state !== "ending" && !run.paused;
  const title =
    run.state === "failed"
      ? "Timed charging failed"
      : present && target
        ? `Charging from the grid: ${present} → ${target}`
        : target
          ? `Charging from the grid to ${target}`
          : present
            ? `Charging from the grid: ${present}`
            : "Charging from the grid";
  const progress =
    soc != null && run.soc != null
      ? (soc / run.soc) * 100
      : run.minutes && left != null
        ? (1 - left / run.minutes) * 100
        : null;
  return (
    <TimedRun
      run={run}
      title={title}
      facts={[
        live && chargeAmps != null ? `${fmtNumber(chargeAmps, 1)} A` : null,
        live && target && run.estimate_at ? `${target} about ${clockTime(run.estimate_at)}` : null,
        run.state !== "failed" && run.state !== "ending" && left != null ? leftText(left) : null,
      ]}
      progress={progress}
      stopLabel={run.state !== "failed" ? undefined : stillOn ? "Switch it off" : run.restartable ? "Try again" : "Dismiss"}
      busy={timed.busy || chargerPending}
      disabled={autoBlocked}
      error={timed.error}
      onChange={onChange}
      onStop={() => {
        if (run.state !== "failed") return timed.stop();
        timed.reset();
        if (stillOn) onSetCharger("0");
        else if (!run.restartable) timed.stop();
        else void timed.start({ value: run.value, minutes: run.minutes, soc: run.soc });
      }}
    />
  );
}

export function GridChargeRow({ settings, control, disabled, className }: { settings: InverterSettings | null; control: GridChargeControl; disabled?: boolean; className?: string }) {
  const { config, status, timed, chargeAmps, chargerPending, autoPending, onSetCharger, onSetAuto, onOpenSettings } = control;
  const [editing, setEditing] = useState(false);
  const value = settings?.charger_source_priority_value;
  const autoOn = config?.grid_charge_enabled ?? false;
  const limit = config?.grid_charge_max_soc ?? 50;
  const peak = config?.avoid_grid_charge_peak ? `, never ${hourRange(config.peak_start_hour, config.peak_end_hour)}` : "";
  const run = timed.run;
  const canTime = timed.supported && control.autoBlocked == null;
  const on = value === 1 || (run != null && run.state !== "failed");
  const appState = status?.grid_charge.state;
  const appStopsAt = (appState === "charging" || appState === "waiting_for_grid" ? status?.grid_charge.target_soc : null) ?? (autoOn ? limit : null);

  const close = () => {
    setEditing(false);
    timed.reset();
  };
  const open = () => {
    timed.reset();
    setEditing(true);
  };
  const toggle = (next: boolean) => {
    if (next) {
      if (editing) close();
      else if (canTime) open();
      else onSetCharger("1");
      return;
    }
    close();
    if (run && run.state !== "failed" && canTime) timed.stop();
    else onSetCharger("0");
  };

  return (
    <div className={cn("flex flex-col gap-2.5 rounded-lg border border-border px-3 py-2.5", className)}>
      <SwitchRow
        title="Charge from grid"
        state={run ? undefined : chargerState(value, chargeAmps)}
        description={timed.supported ? "The grid fills the battery." : `The grid fills the battery. ${autoOn ? `Stops at ${limit}%.` : "Won't stop by itself."}`}
        dim={disabled || chargerPending}
        control={
          <Switch
            aria-label="Charge from grid"
            aria-expanded={canTime ? editing : undefined}
            checked={on}
            disabled={disabled || (value == null && !run) || chargerPending || timed.busy}
            onCheckedChange={toggle}
          />
        }
      />
      {editing && canTime && timed.defaults ? (
        <GridChargeLimits
          soc={control.soc}
          initialSoc={run?.soc ?? timed.defaults.grid_soc}
          initialMinutes={run?.minutes ?? timed.defaults.grid_minutes}
          changing={run != null}
          busy={timed.busy}
          error={timed.error}
          onSubmit={(limits) => void timed.start({ value: "1", ...limits }).then((ok) => ok && setEditing(false))}
          onCancel={close}
          outages={status?.usual_outages}
        />
      ) : run ? (
        <GridChargeRun run={run} stillOn={value === 1 || value == null} control={control} onChange={open} />
      ) : timed.supported ? (
        <>
          {value === 1 ? (
            <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
              <p className="min-w-0 text-sm">
                On without a limit of yours. {appStopsAt != null ? `The app stops it at ${Math.round(appStopsAt)}%.` : "It won't stop by itself."}
              </p>
              {canTime ? (
                <Button size="sm" variant="outline" onClick={open}>
                  Add a limit
                </Button>
              ) : null}
            </div>
          ) : null}
          {timed.error ? (
            <p role="alert" className="break-words text-sm text-destructive">
              {timed.error}
            </p>
          ) : null}
        </>
      ) : null}
      <SwitchRow
        className="border-t border-border pt-2.5"
        title="Let the app decide"
        state={autoOn ? "on" : "off"}
        dim={autoPending}
        action={
          <Button variant="ghost" size="sm" className="h-auto px-1 py-0 align-baseline text-xs font-medium whitespace-nowrap underline pointer-coarse:h-auto" onClick={onOpenSettings}>
            Settings
          </Button>
        }
        description={
          control.autoBlocked ??
          `Charges from the grid only in an emergency, up to ${limit}%${peak}${timed.supported ? ". Runs you start use your own limits." : ""}`
        }
        control={config ? <Switch aria-label="Let the app decide" checked={autoOn} disabled={autoPending || control.autoBlocked != null} onCheckedChange={onSetAuto} /> : <Skeleton className="h-5 w-9" />}
      />
    </div>
  );
}
