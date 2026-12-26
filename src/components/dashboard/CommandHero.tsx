import { GridStatusPill } from "@/components/inverter/GridStatusPill";
import { PvBreakdown } from "@/components/inverter/PvBreakdown";
import { Skeleton } from "@/components/ui/skeleton";
import { useNow } from "@/hooks/useNow";
import { batteryEta, describeEta, EMPTY_TARGET_PERCENT, type SunOutlook } from "@/lib/batteryEta";
import { etaInput, feedHasBattery, staleText, type BatteryFeed } from "@/lib/batteryReading";
import { chargeState } from "@/lib/batteryStatus";
import { fieldPowerWatts, fieldValue, flowPowerWatts, fmtDuration, fmtNumber } from "@/lib/format";
import type { BatteryReading, InverterSnapshot } from "@/lib/types";
import { cn } from "@/lib/utils";

interface CommandHeroProps {
  feed: BatteryFeed;
  inverter: InverterSnapshot | null;
  inverterUpdatedAt: number | null;
  sunset: string | null;
  outlook: SunOutlook | null;
  gridCharger?: boolean;
  gridChargeLimit?: number | null;
  gridChargeTimed?: boolean;
  batteryLoading: boolean;
  inverterLoading: boolean;
}

const GRID_ONLY_PV_WATTS = 50;

function wattsParts(watts: number): { value: string; unit: string } {
  const abs = Math.abs(watts);
  return abs >= 1000 ? { value: (abs / 1000).toFixed(2), unit: "kW" } : { value: String(Math.round(abs)), unit: "W" };
}

function ageText(updatedAt: number | null, now: number): string | null {
  if (updatedAt == null) return null;
  const seconds = Math.max(0, Math.round((now - updatedAt) / 1000));
  if (seconds < 10) return "updated just now";
  if (seconds < 60) return `updated ${seconds} s ago`;
  return `updated ${fmtDuration(seconds / 60)} ago`;
}

export function CommandHero({ feed, inverter, inverterUpdatedAt, sunset, outlook, gridCharger = false, gridChargeLimit = null, gridChargeTimed = false, batteryLoading, inverterLoading }: CommandHeroProps) {
  const now = useNow(10_000);
  const fields = inverter?.fields ?? {};
  const source = feed.source;
  const hasBattery = feedHasBattery(feed);
  const showRate = source === "ble" || (source === "inverter" && feed.reading?.has_current === true);
  const columns = 2 + (hasBattery ? 1 : 0) + (showRate ? 1 : 0);
  const cloudOk = inverter != null;
  const age = ageText(inverterUpdatedAt, now);
  const stale = inverterUpdatedAt != null && now - inverterUpdatedAt > 120_000;
  const pvWatts = inverter ? flowPowerWatts(inverter.pv_panel_flow) ?? fieldPowerWatts(fields, ["pvInputPower", "generationPower", "pvPower"]) : null;

  return (
    <section className="@container overflow-hidden rounded-xl border border-border bg-card">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b px-4 sm:px-5 py-3 text-xs">
        <span className="font-semibold uppercase tracking-wide text-muted-foreground">Live plant</span>
        <span className="ml-auto flex flex-wrap items-center gap-3 text-muted-foreground">
          {source === "ble" ? <BmsStatus reading={feed.reading} deviceName={feed.deviceName} /> : null}
          <StatusDot ok={cloudOk && !stale} warn={cloudOk && stale} label={cloudOk ? `Inverter cloud${age ? ` · ${age}` : ""}` : "Inverter cloud offline"} />
        </span>
      </div>

      <div className={cn("grid grid-cols-2", COLUMN_CLASS[columns])}>
        {hasBattery ? <BatteryColumn feed={feed} loading={batteryLoading} now={now} /> : null}
        {showRate ? <RateColumn reading={feed.reading} loading={batteryLoading} now={now} sunset={sunset} outlook={outlook} gridCharger={gridCharger} gridChargeLimit={gridChargeLimit} gridChargeTimed={gridChargeTimed} pvWatts={pvWatts} /> : null}
        <SolarColumn inverter={inverter} loading={inverterLoading} fields={fields} />
        <HouseColumn inverter={inverter} loading={inverterLoading} fields={fields} />
      </div>
    </section>
  );
}

const COLUMN_CLASS: Record<number, string> = {
  2: "",
  3: "[&>*:last-child]:col-span-2 @2xl:grid-cols-3 @2xl:[&>*]:border-t-0 @2xl:[&>*+*]:border-l @2xl:[&>*:last-child]:col-span-1",
  4: "@4xl:grid-cols-4 @4xl:[&>*]:border-t-0 @4xl:[&>*+*]:border-l",
};

function BmsStatus({ reading, deviceName }: { reading: BatteryReading | null; deviceName: string | null }) {
  const freshness = reading?.freshness ?? "unavailable";
  if (freshness === "connecting") return <StatusDot ok={false} warn label="Battery connecting" title={deviceName ?? undefined} />;
  const ok = freshness === "live";
  return <StatusDot ok={ok} label={ok ? "Battery connected" : "Battery offline"} title={deviceName ?? undefined} />;
}

function Column({ label, children, className }: { label: string; children: React.ReactNode; className?: string }) {
  return (
    <div className={cn("min-w-0 border-t px-3 py-4 even:border-l [&:nth-child(-n+2)]:border-t-0 @lg:px-5", className)}>
      <p className="text-micro font-medium uppercase tracking-wide text-muted-foreground">
        {label}
      </p>
      {children}
    </div>
  );
}

function BigNumber({ value, unit, className }: { value: string; unit: string; className?: string }) {
  return (
    <p className={cn("mt-1 text-3xl font-semibold leading-none tabular-nums sm:text-4xl xl:text-5xl", className)}>
      {value}
      <span className="ml-1 text-lg font-medium text-muted-foreground">{unit}</span>
    </p>
  );
}

function BatteryColumn({ feed, loading, now }: { feed: BatteryFeed; loading: boolean; now: number }) {
  const reading = feed.reading;
  const soc = reading?.soc ?? null;
  const fromInverter = feed.source === "inverter";
  const stale = fromInverter ? staleText(reading, now) : null;
  return (
    <Column label="Battery">
      {loading ? (
        <>
          <Skeleton className="mt-2 h-12 w-32" />
          <Skeleton className="mt-2 h-4 w-40" />
          <Skeleton className="mt-1.5 h-5 w-24" />
        </>
      ) : soc == null || !reading ? (
        <p className="mt-1 text-sm text-muted-foreground">
          {fromInverter ? "Waiting for the inverter's battery reading." : "Connect the battery (BMS) on the Battery page."}
        </p>
      ) : (
        <>
          <BigNumber value={fmtNumber(soc, 0)} unit="%" className={cn(soc < 20 && "text-destructive")} />
          <div
            className="relative mt-3 h-2 overflow-hidden rounded-full bg-muted"
            role="progressbar"
            aria-label="Battery charge"
            aria-valuenow={Math.round(soc)}
            aria-valuemin={0}
            aria-valuemax={100}
          >
            <div
              className={cn("h-full rounded-full", soc < 20 ? "bg-destructive" : "bg-primary")}
              style={{ width: `${Math.max(0, Math.min(100, soc))}%` }}
            />
            <span
              className="absolute inset-y-0 w-0.5 bg-foreground/50"
              style={{ left: `${EMPTY_TARGET_PERCENT}%` }}
              title={`${EMPTY_TARGET_PERCENT}% — where the time estimate counts down to`}
              aria-hidden
            />
          </div>
          {fromInverter ? (
            <>
              <p className="mt-2 text-xs tabular-nums text-muted-foreground">
                {fmtNumber(reading.volts, 1)} V
                {reading.has_current && reading.current_a != null ? ` · ${fmtNumber(Math.abs(reading.current_a), 1)} A` : ""}
              </p>
              <p className="mt-1 text-micro text-muted-foreground">From the inverter</p>
              {stale ? <p className="text-micro text-destructive">{stale}</p> : null}
            </>
          ) : (
            <p className="mt-2 text-xs tabular-nums text-muted-foreground">
              {reading.remaining_ah != null && reading.rated_ah != null
                ? `${fmtNumber(reading.remaining_ah, 1)} of ${fmtNumber(reading.rated_ah, 0)} Ah · `
                : ""}
              {fmtNumber(reading.volts, 1)} V
            </p>
          )}
        </>
      )}
    </Column>
  );
}

function RateColumn({
  reading,
  loading,
  now,
  sunset,
  outlook,
  gridCharger,
  gridChargeLimit,
  gridChargeTimed,
  pvWatts,
}: {
  reading: BatteryReading | null;
  loading: boolean;
  now: number;
  sunset: string | null;
  outlook: SunOutlook | null;
  gridCharger: boolean;
  gridChargeLimit: number | null;
  gridChargeTimed: boolean;
  pvWatts: number | null;
}) {
  if (loading) {
    return (
      <Column label="Charge / discharge">
        <>
          <Skeleton className="mt-2 h-12 w-40" />
          <Skeleton className="mt-2 h-4 w-40" />
          <Skeleton className="mt-1.5 h-5 w-24" />
        </>
      </Column>
    );
  }
  if (!reading || reading.current_a == null || reading.volts == null) {
    return (
      <Column label="Charge / discharge">
        <p className="mt-1 text-sm text-muted-foreground">No battery readings yet.</p>
      </Column>
    );
  }
  const current = reading.current_a;
  const state = chargeState(current);
  const watts = reading.volts * current;
  const sunsetMs = sunset ? new Date(sunset).getTime() : NaN;
  const input = etaInput(reading);
  let eta = input ? describeEta(batteryEta(input, now), now, Number.isFinite(sunsetMs) && sunsetMs > now ? sunsetMs : null, outlook) : null;
  if (input && gridChargeLimit != null && state === "charging" && (pvWatts ?? 0) < GRID_ONLY_PV_WATTS) {
    const missing = (input.rated_capacity * gridChargeLimit) / 100 - input.remaining_capacity;
    if (missing > 0 && input.current > 0) {
      eta = { headline: `${gridChargeLimit}% in ~${fmtDuration((missing / input.current) * 60)}`, detail: "grid charging stops there" };
    }
  } else if (eta && gridCharger && state === "charging" && (pvWatts ?? 0) < GRID_ONLY_PV_WATTS) {
    eta = { headline: eta.headline, detail: gridChargeTimed ? "grid charging stops on your timer" : "grid charging won't stop by itself" };
  }
  const moving = state === "charging" || state === "discharging";
  const power = wattsParts(watts);
  const amps = `${fmtNumber(Math.abs(current), 1)} A`;
  const sunCharging = (pvWatts ?? 0) >= GRID_ONLY_PV_WATTS;
  const origin = sunCharging ? (gridCharger ? "the sun and grid" : "the sun") : gridCharger ? "the grid" : null;
  const flow = state === "charging" ? (origin ? `${amps} from ${origin}` : `${amps} into the battery`) : state === "discharging" ? `${amps} from the battery` : "no flow";

  return (
    <Column label={state === "charging" ? "Charging" : state === "discharging" ? "Discharging" : "Charge / discharge"}>
      <BigNumber value={moving ? power.value : "0"} unit={moving ? power.unit : "W"} className={cn(!moving && "text-muted-foreground")} />
      <p className="mt-2 text-xs tabular-nums text-muted-foreground">{flow}</p>
      {eta ? <p className="mt-2 text-sm font-medium tabular-nums">{eta.headline}</p> : null}
      {eta?.detail ? <p className="text-xs text-muted-foreground">{eta.detail}</p> : null}
    </Column>
  );
}

function SolarColumn({ inverter, loading, fields }: { inverter: InverterSnapshot | null; loading: boolean; fields: InverterSnapshot["fields"] }) {
  const pv = inverter ? flowPowerWatts(inverter.pv_panel_flow) ?? fieldPowerWatts(fields, ["pvInputPower", "generationPower", "pvPower"]) : null;
  return (
    <Column label="Solar">
      {loading ? (
        <>
          <Skeleton className="mt-2 h-12 w-32" />
          <Skeleton className="mt-2 h-4 w-40" />
          <Skeleton className="mt-1.5 h-5 w-24" />
        </>
      ) : !inverter ? (
        <p className="mt-1 text-sm text-muted-foreground">Add Solar credentials in Settings.</p>
      ) : (
        <>
          <BigNumber value={pv == null ? "–" : fmtNumber(Math.round(pv), 0)} unit="W" />
          <p className="mt-2 text-xs text-muted-foreground">{pv != null && pv < 20 ? "No sun on the panels" : "Coming from the panels"}</p>
          <div className="mt-1">
            <PvBreakdown fields={fields} />
          </div>
        </>
      )}
    </Column>
  );
}

function HouseColumn({ inverter, loading, fields }: { inverter: InverterSnapshot | null; loading: boolean; fields: InverterSnapshot["fields"] }) {
  const load = inverter
    ? flowPowerWatts(inverter.load_flow) ?? fieldPowerWatts(fields, ["load_power", "loadPower", "outputActivePower", "acOutputActivePower"])
    : null;
  const loadPercent = fieldValue(fields, ["loadPercentage"]);
  return (
    <Column label="House">
      {loading ? (
        <>
          <Skeleton className="mt-2 h-12 w-32" />
          <Skeleton className="mt-2 h-4 w-40" />
          <Skeleton className="mt-1.5 h-5 w-24" />
        </>
      ) : !inverter ? (
        <p className="mt-1 text-sm text-muted-foreground">No inverter readings yet.</p>
      ) : (
        <>
          <BigNumber value={load == null ? "–" : fmtNumber(Math.round(load), 0)} unit="W" />
          <p className="mt-2 text-xs tabular-nums text-muted-foreground">
            {loadPercent != null ? `${fmtNumber(loadPercent, 0)}% of the inverter's capacity` : "Being used right now"}
          </p>
          <GridStatusPill grid={inverter.grid} stale={inverter.energy_flow_stale} className="mt-2" />
        </>
      )}
    </Column>
  );
}

function StatusDot({ ok, warn = false, label, title }: { ok: boolean; warn?: boolean; label: string; title?: string }) {
  return (
    <span className="inline-flex items-center gap-1.5" title={title}>
      <span className={cn("size-1.5 rounded-full", warn ? "bg-amber-500" : ok ? "bg-emerald-500" : "bg-destructive")} aria-hidden />
      {label}
    </span>
  );
}
