import { useState } from "react";
import { AlertCircle, ChevronRight, RefreshCw } from "lucide-react";
import { Skeleton } from "@/components/automation/shared";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { useRefreshWatchpowerReading, useWatchpowerReading } from "@/hooks/useSources";
import { fmtDuration, fmtNumber, fmtTime } from "@/lib/format";
import { OUTPUT_MODES } from "@/lib/types";
import type { WatchPowerParamGroup, WatchPowerReading } from "@/lib/types";
import { cn } from "@/lib/utils";

function watts(value: number | null): { value: string; unit: string } {
  if (value == null) return { value: "–", unit: "W" };
  return Math.abs(value) >= 1000
    ? { value: fmtNumber(value / 1000, 2), unit: "kW" }
    : { value: fmtNumber(value, 0), unit: "W" };
}

function Column({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="border-t px-4 py-4 first:border-t-0 sm:px-5 sm:[&:nth-child(2)]:border-t-0 lg:border-t-0">
      <p className="text-micro font-medium uppercase tracking-wide text-muted-foreground">{label}</p>
      {children}
    </div>
  );
}

function BigNumber({ value, unit, muted }: { value: string; unit: string; muted?: boolean }) {
  return (
    <p className={cn("mt-1 text-3xl font-semibold leading-none tabular-nums sm:text-4xl xl:text-5xl", muted && "text-muted-foreground")}>
      {value}
      <span className="ml-1 text-lg font-medium text-muted-foreground">{unit}</span>
    </p>
  );
}

function Detail({ children }: { children: React.ReactNode }) {
  return <p className="mt-2 text-xs tabular-nums text-muted-foreground">{children}</p>;
}

function dataAge(reading: WatchPowerReading): string {
  if (!reading.data_time) return "Data time unknown";
  const age = reading.data_age_minutes ?? 0;
  return `Data from ${fmtTime(reading.data_time)}${age >= 1 ? ` · ${fmtDuration(age)} old` : ""}`;
}

function statusVariant(status: number): "success" | "warning" | "destructive" | "secondary" {
  if (status === 0) return "success";
  if (status === 1 || status === 2) return "destructive";
  if (status === 4) return "warning";
  return "secondary";
}

function LiveCard({ reading }: { reading: WatchPowerReading }) {
  const solar = watts(reading.pv_w);
  const house = watts(reading.load_w);
  const strings = reading.pv_strings
    .filter((string) => string.watts != null || string.volts != null)
    .map((string) => `${string.name} ${fmtNumber(string.watts, 0)} W${string.volts != null ? ` · ${fmtNumber(string.volts, 0)} V` : ""}`);
  const capacity =
    reading.load_percent != null
      ? `${fmtNumber(reading.load_percent, 0)}% of ${reading.rated_power_w ? `${fmtNumber(reading.rated_power_w / 1000, 1)} kW` : "capacity"}`
      : null;

  return (
    <section className="overflow-hidden rounded-xl border border-border bg-card">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b px-4 py-3 text-xs sm:px-5">
        <span className="font-semibold uppercase tracking-wide text-muted-foreground">Live inverter</span>
        <span className="ml-auto flex flex-wrap items-center gap-2 text-muted-foreground">
          <Badge variant={statusVariant(reading.device.status)}>{reading.device.status_name}</Badge>
          {reading.stale ? <Badge variant="warning">Old data</Badge> : null}
          <span className="tabular-nums">{dataAge(reading)}</span>
        </span>
      </div>
      <div className="grid grid-cols-1 sm:grid-cols-2 sm:divide-x lg:grid-cols-4">
        <Column label="Solar">
          <BigNumber value={solar.value} unit={solar.unit} muted={!reading.pv_w} />
          <Detail>{strings.length > 0 ? strings.join(" · ") : "Coming from the panels"}</Detail>
        </Column>
        <Column label="House">
          <BigNumber value={house.value} unit={house.unit} />
          <Detail>{capacity ?? "Load on the inverter output"}</Detail>
        </Column>
        <Column label="Grid">
          <BigNumber
            value={reading.grid_on == null ? "–" : reading.grid_on ? "On" : "Off"}
            unit=""
            muted={reading.grid_on !== true}
          />
          <Detail>
            {reading.grid_v != null ? `${fmtNumber(reading.grid_v, 1)} V` : "No grid reading"}
            {reading.grid_hz != null ? ` · ${fmtNumber(reading.grid_hz, 1)} Hz` : ""}
          </Detail>
        </Column>
        <Column label="Battery">
          {reading.battery_detected && reading.battery_soc != null ? (
            <>
              <BigNumber value={fmtNumber(reading.battery_soc, 0)} unit="%" />
              <Detail>
                {reading.battery_v != null ? `${fmtNumber(reading.battery_v, 1)} V` : ""}
                {reading.battery_charge_a ? ` · charging ${fmtNumber(reading.battery_charge_a, 1)} A` : ""}
                {reading.battery_discharge_a ? ` · discharging ${fmtNumber(reading.battery_discharge_a, 1)} A` : ""}
              </Detail>
            </>
          ) : (
            <>
              <BigNumber value="None" unit="" muted />
              <Detail>
                {reading.battery_detected ? "No battery reading" : "No battery detected on the inverter"}
                {reading.battery_rated_v != null ? ` · rated ${fmtNumber(reading.battery_rated_v, 0)} V` : ""}
              </Detail>
            </>
          )}
        </Column>
      </div>
    </section>
  );
}

function Row({ label, value, hint }: { label: string; value: string; hint?: string | null }) {
  return (
    <div className="flex items-start justify-between gap-3 py-2 text-sm">
      <span className="text-muted-foreground">{label}</span>
      <span className="text-right">
        <span className="font-medium">{value}</span>
        {hint ? <span className="block text-xs text-muted-foreground">{hint}</span> : null}
      </span>
    </div>
  );
}

function ModeCard({ reading }: { reading: WatchPowerReading }) {
  const mode = OUTPUT_MODES.find((candidate) => Number(candidate.value) === reading.output_mode);
  return (
    <Card>
      <CardHeader>
        <CardTitle>Modes</CardTitle>
        <CardDescription>As set on the inverter. Change them in the WatchPower app.</CardDescription>
      </CardHeader>
      <CardContent className="divide-y">
        <Row
          label="Output priority"
          value={reading.output_priority ?? "–"}
          hint={mode ? `Same as ${mode.label} mode in Solar Hub` : null}
        />
        <Row label="Charger priority" value={reading.charger_priority ?? "–"} />
        <Row label="Working mode" value={reading.working_mode ?? "–"} />
        <Row
          label="Output"
          value={reading.output_v != null ? `${fmtNumber(reading.output_v, 1)} V · ${fmtNumber(reading.output_hz, 1)} Hz` : "–"}
        />
      </CardContent>
    </Card>
  );
}

function EnergyCard({ reading }: { reading: WatchPowerReading }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Solar energy</CardTitle>
        <CardDescription>What the panels have made, as WatchPower counts it.</CardDescription>
      </CardHeader>
      <CardContent className="divide-y">
        <Row label="Today" value={`${fmtNumber(reading.device.energy_today_kwh, 2)} kWh`} />
        <Row label="All time" value={`${fmtNumber(reading.device.energy_total_kwh, 0)} kWh`} />
        <Row
          label="Inverter size"
          value={reading.rated_power_w != null ? `${fmtNumber(reading.rated_power_w / 1000, 1)} kW` : "–"}
        />
        <Row label="Serial" value={reading.device.sn} />
      </CardContent>
    </Card>
  );
}

function ParametersCard({ groups }: { groups: WatchPowerParamGroup[] }) {
  return (
    <details className="group rounded-xl border border-border bg-card">
      <summary className="flex cursor-pointer list-none items-center justify-between gap-2 p-4 sm:p-5 [&::-webkit-details-marker]:hidden">
        <div className="flex flex-col space-y-1">
          <h3 className="text-base font-semibold leading-none tracking-tight">Everything WatchPower reports</h3>
          <p className="text-sm text-muted-foreground">Each value under the name WatchPower gives it.</p>
        </div>
        <ChevronRight className="size-4 shrink-0 text-muted-foreground transition-transform group-open:rotate-90" />
      </summary>
      <div className="space-y-4 p-4 pt-0 sm:p-5 sm:pt-0">
        {groups.map((group) => (
          <div key={group.title}>
            <p className="mb-1.5 text-micro font-medium uppercase tracking-wide text-muted-foreground">{group.title}</p>
            <div className="grid grid-cols-1 gap-1.5 sm:grid-cols-2 lg:grid-cols-3">
              {group.params.map((param) => (
                <div
                  key={`${group.title}-${param.id}`}
                  className="flex items-center justify-between gap-2 rounded-md bg-muted px-3 py-2 text-sm"
                >
                  <span className="text-muted-foreground">{param.name}</span>
                  <span className="tabular-nums">
                    {param.value || "–"}
                    {param.unit ? ` ${param.unit}` : ""}
                  </span>
                </div>
              ))}
            </div>
          </div>
        ))}
      </div>
    </details>
  );
}

function clock(timestamp: string): string {
  const parsed = new Date(timestamp);
  if (Number.isNaN(parsed.getTime())) return "–";
  return parsed.toLocaleTimeString("en-US", { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

export function WatchPowerDashboardPage({ sn, name }: { sn: string; name: string }) {
  const query = useWatchpowerReading(sn);
  const refresh = useRefreshWatchpowerReading(sn);
  const [unchangedAt, setUnchangedAt] = useState<string | null>(null);
  const reading = query.data;
  const busy = refresh.isPending || query.isFetching;
  const error = refresh.error ?? query.error;
  const noNewReading = unchangedAt != null && reading?.data_time === unchangedAt;

  const press = () => {
    const before = reading?.data_time ?? null;
    setUnchangedAt(null);
    refresh.mutate(undefined, {
      onSuccess: (next) => setUnchangedAt(next.data_time != null && next.data_time === before ? next.data_time : null),
    });
  };

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight sm:text-2xl">{reading ? reading.device.alias || name : name}</h1>
          <p className="text-sm text-muted-foreground">
            WatchPower inverter · Solar Hub only reads it. New readings come about every 5 minutes.
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-3">
          {reading ? (
            <span className="text-xs tabular-nums text-muted-foreground">Checked {clock(reading.read_at)}</span>
          ) : null}
          <Button variant="outline" onClick={press} disabled={busy}>
            <RefreshCw className={cn(busy && "animate-spin motion-reduce:animate-none")} />
            Refresh
          </Button>
        </div>
      </div>

      {noNewReading && reading ? (
        <p className="text-sm text-muted-foreground">
          No new reading yet. The latest WatchPower has is from {fmtTime(reading.data_time)}.
        </p>
      ) : null}

      {error ? (
        <p className="flex items-center gap-1.5 text-sm text-destructive">
          <AlertCircle className="size-4" /> {String(error)}
        </p>
      ) : null}

      {!reading ? (
        query.isLoading ? <Skeleton className="h-40 w-full" /> : null
      ) : (
        <>
          <LiveCard reading={reading} />
          <div className="grid items-start gap-4 lg:grid-cols-2">
            <ModeCard reading={reading} />
            <EnergyCard reading={reading} />
          </div>
          <ParametersCard groups={reading.groups} />
        </>
      )}
    </div>
  );
}
