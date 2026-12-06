import { Badge } from "@/components/ui/badge";
import { EmptyState } from "@/components/ui/switch";
import { useNow } from "@/hooks/useNow";
import { staleText } from "@/lib/batteryReading";
import { chargeState } from "@/lib/batteryStatus";
import { fmtNumber } from "@/lib/format";
import type { BatteryReading } from "@/lib/types";
import { cn } from "@/lib/utils";

function Stat({ label, value, unit }: { label: string; value: string; unit: string }) {
  return (
    <div>
      <p className="text-micro font-medium uppercase tracking-wide text-muted-foreground">{label}</p>
      <p className="mt-1 text-2xl font-semibold leading-none tabular-nums">
        {value}
        <span className="ml-1 text-sm font-medium text-muted-foreground">{unit}</span>
      </p>
    </div>
  );
}

export function InverterBatteryCard({ reading }: { reading: BatteryReading | null }) {
  const now = useNow(30_000);
  if (!reading || reading.soc == null) {
    return <EmptyState message="Waiting for the inverter's battery reading." />;
  }
  const stale = staleText(reading, now);
  const current = reading.has_current ? reading.current_a : null;
  const state = current == null ? null : chargeState(current);

  return (
    <section className="rounded-xl border border-border bg-card p-4 sm:p-5">
      <div className="flex flex-wrap items-center gap-2">
        <h3 className="text-label font-semibold uppercase tracking-wide text-muted-foreground">Battery</h3>
        <span className="ml-auto flex flex-wrap gap-1.5">
          {state === "charging" ? <Badge variant="info">Charging</Badge> : null}
          {state === "discharging" ? <Badge variant="secondary">Discharging</Badge> : null}
          {stale ? <Badge variant="destructive">{stale}</Badge> : null}
        </span>
      </div>

      <div className="mt-3 grid gap-5 sm:grid-cols-5">
        <div className="sm:col-span-2">
          <p className="text-5xl font-semibold tabular-nums leading-none sm:text-6xl">
            {fmtNumber(reading.soc, 0)}
            <span className="ml-1 text-lg font-medium text-muted-foreground">%</span>
          </p>
          <div
            className="mt-3 h-3 overflow-hidden rounded-full bg-muted"
            role="progressbar"
            aria-label="Battery charge"
            aria-valuenow={Math.round(reading.soc)}
            aria-valuemin={0}
            aria-valuemax={100}
          >
            <div
              className={cn("h-full rounded-full", reading.soc < 20 ? "bg-destructive" : "bg-primary")}
              style={{ width: `${Math.max(0, Math.min(100, reading.soc))}%` }}
            />
          </div>
        </div>
        <div className="grid grid-cols-2 content-start gap-5 sm:col-span-3">
          <Stat label="Voltage" value={fmtNumber(reading.volts, 1)} unit="V" />
          {current != null ? <Stat label="Current" value={fmtNumber(Math.abs(current), 1)} unit="A" /> : null}
        </div>
      </div>

      <p className="mt-4 text-xs text-muted-foreground">
        From the inverter. Accurate only if a cable links your battery's BMS to the inverter. Without it, the inverter guesses from voltage.
      </p>
    </section>
  );
}
