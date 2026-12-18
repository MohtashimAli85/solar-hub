import { AlertCircle, Clock, Trash2, WifiOff } from "lucide-react";
import { useEffect, useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { Input, Label, Select } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import type { useTuya } from "@/hooks/useTuya";
import { cn } from "@/lib/utils";
import type { TuyaDevice, TuyaDeviceState } from "@/lib/types";
import { ScheduleForm, ScheduleRow } from "./Schedules";

type Hook = ReturnType<typeof useTuya>;

const COUNTDOWNS = [15, 30, 60, 120];

function minutesLeft(offAt: number | null): number | null {
  if (!offAt) return null;
  return Math.max(0, Math.ceil((offAt * 1000 - Date.now()) / 60_000));
}

function Reading({ label, value }: { label: string; value: string }) {
  return (
    <div>
      <p className="text-xs text-muted-foreground">{label}</p>
      <p className="text-sm font-medium tabular-nums">{value}</p>
    </div>
  );
}

function EnergyBars({ days }: { days: [string, number][] }) {
  const max = Math.max(...days.map(([, kwh]) => kwh), 0.01);
  const today = days.length - 1;
  return (
    <div className="mt-2" role="img" aria-label="Energy used per day, last 14 days">
      <div className="flex h-20 items-end gap-1">
        {days.map(([date, kwh], index) => (
          <div key={date} className="flex h-full flex-1 flex-col items-center justify-end gap-0.5" title={`${date}: ${kwh.toFixed(2)} kWh`}>
            {kwh > 0 ? <span className="text-[10px] leading-none tabular-nums text-muted-foreground">{kwh.toFixed(1)}</span> : null}
            <div
              className={cn("w-full rounded-sm", index === today ? "bg-primary" : "bg-primary/50", kwh === 0 && "bg-muted")}
              style={{ height: `${Math.max(kwh === 0 ? 2 : 6, (kwh / max) * 100)}%` }}
            />
          </div>
        ))}
      </div>
      <div className="mt-1 flex gap-1">
        {days.map(([date], index) => (
          <span key={date} className="flex-1 text-center text-[10px] tabular-nums text-muted-foreground">
            {index % 2 === (days.length - 1) % 2 ? date.slice(8) : ""}
          </span>
        ))}
      </div>
    </div>
  );
}

export function TuyaSensorCard({ device, state, hook }: { device: TuyaDevice; state?: TuyaDeviceState; hook: Hook }) {
  const { removeDevice } = hook;
  const offline = state ? !state.online : false;
  return (
    <Card>
      <CardContent className="flex flex-wrap items-center gap-3 pt-4 sm:pt-5">
        <div className="min-w-0 flex-1">
          <p className="truncate text-base font-semibold">{device.name}</p>
          <div className="mt-1 flex flex-wrap items-center gap-2">
            {!state ? (
              <Badge variant="secondary">Checking…</Badge>
            ) : offline ? (
              <Badge variant="destructive">
                <WifiOff className="size-3" /> Offline
              </Badge>
            ) : (
              <Badge variant={state.wet ? "info" : "success"}>{state.wet === null ? "No reading" : state.wet ? "Wet (tank full)" : "Dry"}</Badge>
            )}
            {state?.battery_pct != null ? <span className="text-xs text-muted-foreground">Battery {state.battery_pct.toFixed(0)}%</span> : null}
          </div>
          {state?.error ? <p className="mt-1 text-xs text-destructive">{state.error}</p> : null}
        </div>
        <Button size="sm" variant="destructive" onClick={() => removeDevice.mutate(device.id)} disabled={removeDevice.isPending}>
          <Trash2 /> Remove
        </Button>
      </CardContent>
    </Card>
  );
}

export function TuyaDeviceCard({ device, state, hook }: { device: TuyaDevice; state?: TuyaDeviceState; hook: Hook }) {
  const { toggle, cancelCountdown, updateDevice, removeDevice, saveSchedule, removeSchedule, tuya, notes, energy, states } = hook;
  const usage = energy.data?.find((entry) => entry.id === device.id);
  const price = tuya.data?.price_per_kwh ?? null;
  const [name, setName] = useState(device.name);
  const [watts, setWatts] = useState(device.watts?.toString() ?? "");
  const [cut, setCut] = useState(device.cut_below_soc?.toString() ?? "");
  const [outage, setOutage] = useState(device.cut_on_outage);
  const [tank, setTank] = useState(device.tank_sensor ?? "");
  const sensors = tuya.data?.devices.filter((other) => other.switch_code === "") ?? [];
  const tankState = device.tank_sensor ? states.data?.find((entry) => entry.id === device.tank_sensor) : undefined;
  const tankName = sensors.find((sensor) => sensor.id === device.tank_sensor)?.name ?? "water sensor";
  const [open, setOpen] = useState(false);
  const [, tick] = useState(0);
  useEffect(() => {
    const timer = window.setInterval(() => tick((n) => n + 1), 30_000);
    return () => window.clearInterval(timer);
  }, []);

  const schedules = tuya.data?.schedules.filter((schedule) => schedule.device_id === device.id) ?? [];
  const busy = toggle.isPending || saveSchedule.isPending || removeSchedule.isPending || updateDevice.isPending;
  const error = state?.error ?? toggle.error ?? saveSchedule.error ?? updateDevice.error;
  const left = minutesLeft(state?.off_at ?? null);
  const offline = state ? !state.online : false;

  return (
    <Card>
      <CardContent className="space-y-3 pt-4 sm:pt-5">
        <div className="flex flex-wrap items-center gap-3">
          <div className="min-w-0 flex-1">
            <p className="truncate text-base font-semibold">{device.name}</p>
            <div className="mt-1 flex flex-wrap items-center gap-2">
              {offline ? (
                <Badge variant="destructive">
                  <WifiOff className="size-3" /> Offline
                </Badge>
              ) : state?.on === undefined || state?.on === null ? (
                <Badge variant="secondary">Checking…</Badge>
              ) : (
                <Badge variant={state.on ? "success" : "secondary"}>{state.on ? "On" : "Off"}</Badge>
              )}
              {left !== null ? (
                <Badge variant="info">
                  <Clock className="size-3" /> off in {left} min
                </Badge>
              ) : null}
            </div>
          </div>
          <Switch
            checked={state?.on === true}
            disabled={!state || offline || state.on === null || toggle.isPending}
            onCheckedChange={(on) => toggle.mutate({ id: device.id, on })}
            aria-label={`Switch ${device.name}`}
          />
        </div>

        {device.tank_sensor ? (
          <p className="text-sm text-muted-foreground">
            Stops when {tankName} is wet, or if it is offline for a minute. Tank:{" "}
            <span className="font-medium text-foreground">
              {!tankState ? "checking…" : !tankState.online ? "sensor offline" : tankState.wet ? "full" : tankState.wet === false ? "not full" : "no reading"}
            </span>
          </p>
        ) : null}

        {state?.online && (state.power_w !== null || state.energy_kwh !== null) ? (
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
            {state.power_w !== null ? <Reading label="Power" value={`${state.power_w.toFixed(0)} W`} /> : null}
            {state.voltage_v !== null ? <Reading label="Voltage" value={`${state.voltage_v.toFixed(0)} V`} /> : null}
            {state.current_a !== null ? <Reading label="Current" value={`${state.current_a.toFixed(2)} A`} /> : null}
            {state.energy_kwh !== null ? <Reading label="Energy counted" value={`${state.energy_kwh.toFixed(2)} kWh`} /> : null}
          </div>
        ) : null}

        {energy.error ? <p className="text-xs text-destructive">Energy unavailable: {String(energy.error)}</p> : null}
        {!usage && !energy.error ? <p className="text-xs text-muted-foreground">Energy: loading…</p> : null}
        {usage ? (
          <div className="text-sm text-muted-foreground">
            <p>
              Today <span className="font-medium text-foreground">{usage.today_kwh.toFixed(2)} kWh</span> · This month{" "}
              <span className="font-medium text-foreground">{usage.month_kwh.toFixed(1)} kWh</span>
              {price ? ` · about ${(usage.month_kwh * price).toFixed(0)} this month` : ""}
            </p>
            {usage.month_kwh === 0 && usage.today_kwh === 0 ? (
              <p className="text-xs">Nothing counted yet. Use "Import from Smart Life" under Scenes and cost to load the past 30 days.</p>
            ) : null}
            {usage.days.some(([, kwh]) => kwh > 0) ? <EnergyBars days={usage.days} /> : null}
          </div>
        ) : null}

        <div className="flex flex-wrap items-center gap-2">
          <span className="text-sm text-muted-foreground">Run for</span>
          {COUNTDOWNS.map((minutes) => (
            <Button
              key={minutes}
              size="sm"
              variant="outline"
              disabled={!state || offline || toggle.isPending}
              onClick={() => toggle.mutate({ id: device.id, on: true, minutes })}
            >
              {minutes < 60 ? `${minutes} min` : `${minutes / 60} h`}
            </Button>
          ))}
          {left !== null ? (
            <Button size="sm" variant="ghost" onClick={() => cancelCountdown.mutate(device.id)}>
              Keep on
            </Button>
          ) : null}
        </div>

        {error ? (
          <p className="flex items-center gap-1.5 text-sm text-destructive">
            <AlertCircle className="size-4 shrink-0" /> {String(error)}
          </p>
        ) : null}

        <div className="space-y-2">
          <p className="text-sm font-medium">Schedules</p>
          {schedules.length === 0 ? <p className="text-sm text-muted-foreground">None yet.</p> : null}
          <ul className="space-y-2">
            {schedules.map((schedule) => (
              <ScheduleRow
                key={schedule.id}
                schedule={schedule}
                busy={busy}
                note={notes.data?.[schedule.id]}
                onChange={(next) => saveSchedule.mutate(next)}
                onRemove={() => removeSchedule.mutate(schedule.id)}
              />
            ))}
          </ul>
          <ScheduleForm device={device} busy={busy} onSave={(schedule) => saveSchedule.mutate(schedule)} />
        </div>

        <div>
          <Button size="sm" variant="ghost" onClick={() => setOpen(!open)}>
            {open ? "Hide settings" : "Settings"}
          </Button>
          {open ? (
            <div className="mt-2 flex flex-wrap items-end gap-3">
              <div className="space-y-1.5">
                <Label htmlFor={`name-${device.id}`}>Name</Label>
                <Input id={`name-${device.id}`} className="w-44" value={name} onChange={(event) => setName(event.target.value)} />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor={`watts-${device.id}`}>Rated watts</Label>
                <Input id={`watts-${device.id}`} className="w-28" inputMode="numeric" value={watts} onChange={(event) => setWatts(event.target.value)} />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor={`cut-${device.id}`}>Switch off below battery (%)</Label>
                <Input id={`cut-${device.id}`} className="w-28" inputMode="numeric" placeholder="never" value={cut} onChange={(event) => setCut(event.target.value)} />
              </div>
              {sensors.length > 0 ? (
                <div className="space-y-1.5">
                  <Label htmlFor={`tank-${device.id}`}>Tank full sensor</Label>
                  <Select id={`tank-${device.id}`} className="w-48" value={tank} onChange={(event) => setTank(event.target.value)}>
                    <option value="">None</option>
                    {sensors.map((sensor) => (
                      <option key={sensor.id} value={sensor.id}>
                        {sensor.name}
                      </option>
                    ))}
                  </Select>
                </div>
              ) : null}
              <label className="flex items-center gap-2 pb-2 text-sm">
                <Switch checked={outage} onCheckedChange={setOutage} aria-label="Switch off when the grid goes off" /> Off when grid fails
              </label>
              <Button
                size="sm"
                disabled={updateDevice.isPending}
                onClick={() =>
                  updateDevice.mutate({ id: device.id, name, watts: Number(watts) || null, cutBelowSoc: Number(cut) || null, cutOnOutage: outage, tankSensor: tank || null })
                }
              >
                Save
              </Button>
              <Button size="sm" variant="destructive" onClick={() => removeDevice.mutate(device.id)} disabled={removeDevice.isPending}>
                <Trash2 /> Remove
              </Button>
            </div>
          ) : null}
        </div>
      </CardContent>
    </Card>
  );
}
