import { useState } from "react";
import { AlertCircle, ChevronRight, RefreshCw } from "lucide-react";
import { clock as hourClock } from "@/components/automation/shared";
import { Skeleton } from "@/components/ui/skeleton";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { BmsLinkCheckCard } from "@/components/battery/BmsLinkCheckCard";
import { AlertDetails } from "@/components/inverter/AlertDetails";
import { BillCard } from "@/components/dashboard/BillCard";
import { spareNowText } from "@/components/dashboard/spareSun";
import { WatchPowerLoadsCard } from "@/components/dashboard/WatchPowerLoadsCard";
import { LiveChartCard } from "@/components/dashboard/LiveChartCard";
import { SunCurveCard } from "@/components/dashboard/SunCurveCard";
import { UnitsCard } from "@/components/dashboard/UnitsCard";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input, Label } from "@/components/ui/input";
import { useCanEdit } from "@/hooks/useCanEdit";
import {
  useAlertLog,
  useRefreshWatchpowerOutlook,
  useRefreshWatchpowerReading,
  useSaveWatchpowerPanelWatts,
  useWatchpowerOutlook,
  useWatchpowerReading,
  useWatchpowerSunLoads,
} from "@/hooks/useSources";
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
  if (reading.live) return `Live from the inverter · ${Math.round(reading.live_age_secs ?? 0)}s ago`;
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
  const [detailsOpen, setDetailsOpen] = useState(false);
  const log = useAlertLog(reading.live).data ?? [];
  const hasAlert = log.length > 0 || reading.device.status === 2 || reading.device.status === 4 || reading.alerts.length > 0 || reading.cloud_status_note != null;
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
      {hasAlert ? <AlertDetails reading={reading} log={log} open={detailsOpen} onOpenChange={setDetailsOpen} /> : null}
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b px-4 py-3 text-xs sm:px-5">
        <span className="font-semibold uppercase tracking-wide text-muted-foreground">Live inverter</span>
        <span className="ml-auto flex flex-wrap items-center gap-2 text-muted-foreground">
          <Badge variant={statusVariant(reading.device.status)}>{reading.device.status_name}</Badge>
          {reading.live_alert ? <Badge variant={reading.alerts.every((alert) => alert.benign) ? "info" : "destructive"}>{reading.live_alert}</Badge> : null}
          {hasAlert ? (
            <button type="button" className="font-medium text-primary underline-offset-2 hover:underline" onClick={() => setDetailsOpen(true)}>
              Details
            </button>
          ) : null}
          {reading.live ? <Badge variant="success">Live</Badge> : null}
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

function LiveCardSkeleton() {
  return (
    <section className="overflow-hidden rounded-xl border border-border bg-card" aria-busy>
      <div className="flex items-center gap-3 border-b px-4 py-3 sm:px-5">
        <Skeleton className="h-3 w-24" />
        <Skeleton className="ml-auto h-5 w-16 rounded-full" />
        <Skeleton className="h-3 w-28" />
      </div>
      <div className="grid grid-cols-1 sm:grid-cols-2 sm:divide-x lg:grid-cols-4">
        {["Solar", "House", "Grid", "Battery"].map((label) => (
          <Column key={label} label={label}>
            <Skeleton className="mt-2 h-9 w-24 sm:h-10 xl:h-12" />
            <Skeleton className="mt-3 h-3 w-32" />
          </Column>
        ))}
      </div>
    </section>
  );
}

function SunSkeleton() {
  return (
    <section className="flex flex-col gap-3 rounded-xl border border-border bg-card p-4 sm:p-5" aria-busy>
      <div className="flex items-center justify-between gap-4">
        <Skeleton className="h-3 w-24" />
        <Skeleton className="h-7 w-28" />
      </div>
      <div className="space-y-1.5">
        <Skeleton className="h-4 w-3/4 max-w-md" />
        <Skeleton className="h-3 w-40" />
      </div>
      <Skeleton className="h-44 w-full" />
    </section>
  );
}

function CardSkeleton({ rows }: { rows: number }) {
  return (
    <Card aria-busy>
      <CardHeader className="space-y-2">
        <Skeleton className="h-4 w-32" />
        <Skeleton className="h-3 w-56" />
      </CardHeader>
      <CardContent className="space-y-3">
        {Array.from({ length: rows }, (_, index) => (
          <div key={index} className="flex justify-between gap-4">
            <Skeleton className="h-3 w-28" />
            <Skeleton className="h-3 w-16" />
          </div>
        ))}
      </CardContent>
    </Card>
  );
}

function Row({ label, value, hint }: { label: string; value: string; hint?: string | null }) {
  return (
    <div className="flex items-start justify-between gap-3 py-2 text-sm">
      <span className="text-muted-foreground">{label}</span>
      <span className="min-w-0 break-words text-right">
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
                  <span className="min-w-0 break-words text-muted-foreground">{param.name}</span>
                  <span className="text-right tabular-nums">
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

function PanelSizeForm({ sn, current, onDone }: { sn: string; current: number | null; onDone: () => void }) {
  const save = useSaveWatchpowerPanelWatts(sn);
  const [text, setText] = useState(current != null ? String(current) : "");
  const watts = Number(text);
  const valid = text.trim() !== "" && Number.isFinite(watts) && watts > 0 && watts <= 100_000;

  const submit = (event: React.FormEvent) => {
    event.preventDefault();
    if (!valid) return;
    save.mutate(Math.round(watts), { onSuccess: onDone });
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle>Sun today</CardTitle>
        <CardDescription>Add the size of the solar panels to see how much sun to expect today.</CardDescription>
      </CardHeader>
      <CardContent>
        <form onSubmit={submit} className="space-y-2">
          <Label htmlFor="panel-watts">Solar panels (W)</Label>
          <div className="flex flex-wrap items-center gap-2">
            <Input
              id="panel-watts"
              type="number"
              inputMode="numeric"
              autoComplete="off"
              min={1}
              max={100000}
              placeholder="5500"
              value={text}
              onChange={(event) => setText(event.target.value)}
              className="w-36"
            />
            <Button type="submit" disabled={!valid || save.isPending}>
              Save
            </Button>
            {current != null ? (
              <Button type="button" variant="ghost" onClick={onDone}>
                Cancel
              </Button>
            ) : null}
          </div>
          <p className="text-xs text-muted-foreground">The total of all panels, e.g. 10 × 550 W = 5500 W.</p>
          {save.error ? <p className="text-sm text-destructive">{String(save.error)}</p> : null}
        </form>
      </CardContent>
    </Card>
  );
}

function SunSection({ sn, onOpenSettings }: { sn: string; onOpenSettings: () => void }) {
  const query = useWatchpowerOutlook(sn);
  const refresh = useRefreshWatchpowerOutlook(sn);
  const [editing, setEditing] = useState(false);
  const canEdit = useCanEdit();
  const outlook = query.data;
  if (!outlook) return query.isLoading ? <SunSkeleton /> : null;

  if (!outlook.location_set) {
    return (
      <Card>
        <CardHeader>
          <CardTitle>Sun today</CardTitle>
          <CardDescription>The sun curve needs your location. Set it in Settings.</CardDescription>
        </CardHeader>
        <CardContent>
          <Button variant="outline" onClick={onOpenSettings}>
            Set location
          </Button>
        </CardContent>
      </Card>
    );
  }

  if (outlook.panel_watts == null && !canEdit) {
    return (
      <Card>
        <CardHeader>
          <CardTitle>Sun today</CardTitle>
          <CardDescription>Add the size of the solar panels in the desktop app to see the sun curve.</CardDescription>
        </CardHeader>
      </Card>
    );
  }

  if (outlook.panel_watts == null || editing) {
    return <PanelSizeForm sn={sn} current={outlook.panel_watts} onDone={() => setEditing(false)} />;
  }

  const panelButton = canEdit ? (
    <Button variant="ghost" size="sm" onClick={() => setEditing(true)}>
      Panel size: {fmtNumber(outlook.panel_watts, 0)} W
    </Button>
  ) : (
    <span className="text-sm text-muted-foreground">Panel size: {fmtNumber(outlook.panel_watts, 0)} W</span>
  );

  if (!outlook.expected.some((point) => point.watts > 0)) {
    return (
      <Card>
        <CardHeader>
          <CardTitle>Sun today</CardTitle>
          <CardDescription>
            {outlook.fetched_at
              ? "The forecast expects little or no useful sun today."
              : "Couldn't get the weather forecast yet. Check the internet connection and try again."}
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-wrap gap-2">
          <Button variant="outline" size="sm" disabled={refresh.isPending} onClick={() => refresh.mutate()}>
            <RefreshCw className={refresh.isPending ? "animate-spin" : undefined} /> Try again
          </Button>
          {panelButton}
        </CardContent>
      </Card>
    );
  }

  return (
    <div className="space-y-2">
      <SunCurveCard
        forecast={outlook.expected}
        measured={outlook.measured}
        fetchedAt={outlook.fetched_at}
        refreshing={refresh.isPending}
        onRefresh={() => refresh.mutate()}
      />
      <div className="flex justify-end">{panelButton}</div>
    </div>
  );
}

function SunLoadsSkeleton() {
  return (
    <Card aria-busy>
      <CardHeader className="space-y-2">
        <Skeleton className="h-4 w-40" />
        <Skeleton className="h-3 w-64 max-w-full" />
      </CardHeader>
      <CardContent className="space-y-3">
        {[0, 1, 2].map((row) => (
          <div key={row} className="flex justify-between gap-4">
            <Skeleton className="h-3 w-28" />
            <Skeleton className="h-3 w-24" />
          </div>
        ))}
      </CardContent>
    </Card>
  );
}

function AppliancesOnSunCard({ sn }: { sn: string }) {
  const data = useWatchpowerSunLoads(sn).data;
  const now = data?.sun_hours[0];
  if (!data || !now) return null;

  const appliances = data.appliances.flatMap((device) =>
    device.enabled && device.spec.kind === "appliance" ? [{ name: device.name, watts: device.spec.watts }] : [],
  );
  if (appliances.length === 0) return null;
  const spare = (hour: (typeof data.sun_hours)[number]) => Math.max(0, hour.sun_w - hour.house_w - hour.loads_w);
  const free = spare(now);
  const headline = spareNowText(
    data.sun_hours,
    appliances.map(({ name, watts }) => ({ watts, label: name })),
  );

  return (
    <Card>
      <CardHeader>
        <CardTitle>Other appliances on the sun</CardTitle>
        <CardDescription>
          {headline} · from the forecast, minus what the house usually takes
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        <ul className="divide-y divide-border">
          {appliances
            .sort((a, b) => b.watts - a.watts)
            .map(({ name, watts }) => {
              const fits = watts <= free;
              const until = data.sun_hours.find((hour) => spare(hour) < watts);
              return (
                <li key={name} className="flex items-center justify-between gap-3 py-2 text-sm">
                  <span className="min-w-0">
                    <span className="font-medium">{name}</span>{" "}
                    <span className="tabular-nums text-muted-foreground">{fmtNumber(watts, 0)} W</span>
                  </span>
                  <span className="shrink-0 text-muted-foreground">
                    {fits ? (until ? `fits until about ${hourClock(until.at)}` : "fits until sunset") : "not enough sun now"}
                  </span>
                </li>
              );
            })}
        </ul>
      </CardContent>
    </Card>
  );
}

function clock(timestamp: string): string {
  const parsed = new Date(timestamp);
  if (Number.isNaN(parsed.getTime())) return "–";
  return parsed.toLocaleTimeString("en-US", { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

export function WatchPowerDashboardPage({
  sn,
  name,
  onOpenSettings,
  onOpenDevices,
}: {
  sn: string;
  name: string;
  onOpenSettings: () => void;
  onOpenDevices: () => void;
}) {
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
            WatchPower inverter · Solar Hub only reads it. {reading?.live ? "Updating live from the inverter." : "New readings come about every 5 minutes."}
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
        query.isLoading ? (
          <>
            <LiveCardSkeleton />
            <SunSkeleton />
            <SunLoadsSkeleton />
            <div className="grid items-start gap-4 lg:grid-cols-2">
              <CardSkeleton rows={3} />
              <CardSkeleton rows={4} />
            </div>
            <Skeleton className="h-64 w-full rounded-xl" />
            <CardSkeleton rows={4} />
          </>
        ) : null
      ) : (
        <>
          <LiveCard reading={reading} />
          {reading.live ? <LiveChartCard /> : null}
          <BmsLinkCheckCard reading={reading} />
          <SunSection sn={sn} onOpenSettings={onOpenSettings} />
          <WatchPowerLoadsCard sn={sn} onOpenDevices={onOpenDevices} />
          <AppliancesOnSunCard sn={sn} />
          <div className="grid items-start gap-4 lg:grid-cols-2">
            <ModeCard reading={reading} />
            <EnergyCard reading={reading} />
          </div>
          <UnitsCard sn={sn} />
          <BillCard sn={sn} />
          <ParametersCard groups={reading.groups} />
        </>
      )}
    </div>
  );
}
