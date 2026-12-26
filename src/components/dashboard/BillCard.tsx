import { TriangleAlert } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Bar, BarChart, CartesianGrid, LabelList, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { CHART_FONT, ChartTooltipBox, VIZ } from "@/components/automation/shared";
import { Skeleton } from "@/components/ui/skeleton";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useEnergyUnits } from "@/hooks/useEnergyUnits";
import { useGoTo } from "@/hooks/useGoTo";
import { fmtNumber } from "@/lib/format";
import { meterLabel } from "@/lib/meters";
import type { BillEstimate, BillRates, MeterBill, MeterInfo, PeriodSavings } from "@/lib/types";
import { cn } from "@/lib/utils";

const FIELD =
  "h-7 rounded-md border border-border bg-background px-1.5 text-xs pointer-coarse:h-10 pointer-coarse:text-base tabular-nums text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring";
const TEXT_BUTTON =
  "rounded px-1 pointer-coarse:inline-flex pointer-coarse:min-h-10 pointer-coarse:items-center font-medium text-foreground underline underline-offset-2 hover:text-foreground/80 disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring";

function rupees(value: number): string {
  return `Rs ${Math.round(value).toLocaleString("en-US")}`;
}

function dayMonth(at: string): string {
  const [year, month, day] = at.slice(0, 10).split("-").map(Number);
  return new Date(year, month - 1, day).toLocaleDateString("en-GB", { day: "numeric", month: "short" });
}

function monthOf(at: string): string {
  const [year, month] = at.slice(0, 10).split("-").map(Number);
  return new Date(year, month - 1, 1).toLocaleDateString("en-GB", { month: "short", year: "numeric" });
}

export function BillCard({ sn, readOnly = false }: { sn?: string; readOnly?: boolean }) {
  const goTo = useGoTo();
  const { summary, saveBillUnits, saveRates } = useEnergyUnits(sn);
  if (!summary || (summary.configured && summary.updated_at == null && !summary.error)) {
    return (
      <section className="space-y-4 rounded-xl border border-border bg-card p-4 sm:p-5" aria-busy="true">
        <Skeleton className="h-4 w-40" />
        <Skeleton className="h-40 w-full" />
      </section>
    );
  }
  if (!summary.configured) return null;
  const estimate = summary.expected_bill;
  const meters = summary.configured_meters;

  return (
    <section className="overflow-hidden rounded-xl border border-border bg-card" aria-labelledby="bill-title">
      <div className="flex flex-wrap items-start justify-between gap-x-4 gap-y-2 border-b px-4 sm:px-5 py-3">
        <div>
        <h2 id="bill-title" className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
          Bill &amp; savings
        </h2>
        <p className="text-micro text-muted-foreground">IESCO A-1 protected residential{meters.length === 2 ? " · both connections, 2 kW each" : ""}</p>
        </div>
        {readOnly ? (
          <Button type="button" variant="link" size="sm" className="h-auto p-0 text-micro" onClick={() => void goTo({ tab: "settings", section: "settings.meters" })}>
            Rates and bill units
          </Button>
        ) : null}
      </div>
      <div className="grid grid-cols-1 lg:grid-cols-5 lg:divide-x">
        <div className="px-4 sm:px-5 py-4 lg:col-span-2">
          {estimate ? (
            <ExpectedBill estimate={estimate} configured={meters} readOnly={readOnly} />
          ) : (
            <p className="text-sm text-muted-foreground">The expected bill shows up once this bill has a few hours of data.</p>
          )}
        </div>
        <div className="border-t px-4 sm:px-5 py-4 lg:col-span-3 lg:border-t-0">
          <SavingsTable
            solarOnly={sn !== undefined}
            readOnly={readOnly}
            meters={meters}
            rows={summary.savings}
            pending={saveBillUnits.isPending}
            error={saveBillUnits.error ? String(saveBillUnits.error) : null}
            onSave={(start, values) => saveBillUnits.mutateAsync({ start, values })}
          />
        </div>
      </div>
      {readOnly ? null : (
        <RatesRow
          rates={summary.bill_rates}
          pending={saveRates.isPending}
          error={saveRates.error ? String(saveRates.error) : null}
          onSave={(fpa, qtr, adjustment) => saveRates.mutate({ fpa, qtr, adjustment })}
        />
      )}
    </section>
  );
}

function ExpectedBill({ estimate, configured, readOnly }: { estimate: BillEstimate; configured: MeterInfo[]; readOnly: boolean }) {
  const meters = estimate.meters
    .filter((entry) => configured.some((meter) => meter.id === entry.id))
    .map((entry) => ({ meter: entry.id, bill: entry.bill }));
  return (
    <div>
      <p className="flex flex-wrap items-baseline justify-between gap-x-2 text-micro font-medium uppercase tracking-wide text-muted-foreground">
        <span>Expected this bill</span>
        <span className="normal-case tracking-normal tabular-nums">
          {dayMonth(estimate.start)} → {dayMonth(estimate.end)}
        </span>
      </p>
      <p className="mt-2 flex items-baseline gap-2 tabular-nums">
        <span className="text-2xl font-semibold">~{rupees(estimate.total)}</span>
        <span className="text-xs text-muted-foreground">
          {estimate.basis === "plan" ? "if you follow the switch plan" : "at this pace"}
        </span>
      </p>
      <div className="mt-3 overflow-x-auto">
      <table className="w-full text-xs tabular-nums">
        <thead className="text-muted-foreground">
          <tr>
            <th scope="col" className="pb-1 text-left font-normal">
              <span className="sr-only">Charge</span>
            </th>
            {meters.map(({ meter }) => (
              <th key={meter} scope="col" className="pb-1 text-right font-normal">
                {meterLabel(configured, meter)}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          <BillRow label="Units" values={meters.map(({ bill }) => `~${fmtNumber(bill.units, 0)}`)} />
          <BillRow label="Energy" values={meters.map(({ bill }) => rupees(bill.energy))} />
          <BillRow label="Fixed" values={meters.map(({ bill }) => rupees(bill.fixed))} />
          <BillRow label="Surcharge & adjustment" values={meters.map(({ bill }) => rupees(bill.surcharges))} />
          <BillRow label="Duty & GST" values={meters.map(({ bill }) => rupees(bill.taxes))} />
          <BillRow label="Fuel adjustment" values={meters.map(({ bill }) => `${rupees(bill.fpa)} (${fmtNumber(bill.fpa_units, 0)} u)`)} />
          <tr className="border-t">
            <th scope="row" className="pt-1 text-left font-normal text-muted-foreground">
              Total
            </th>
            {meters.map(({ meter, bill }) => (
              <td key={meter} className="pt-1 text-right font-semibold">
                {rupees(bill.total)}
              </td>
            ))}
          </tr>
        </tbody>
      </table>
      </div>
      <ul className="mt-2 space-y-1 text-xs text-muted-foreground">
        {meters.map(({ meter, bill }) => (
          <SlabWarning key={meter} label={meterLabel(configured, meter)} bill={bill} />
        ))}
      </ul>
      <p className="mt-2 text-micro leading-snug text-muted-foreground">
        The fuel adjustment is charged on the units of the bill two months back, at the rate {readOnly ? "set in Settings" : "below"}.
      </p>
    </div>
  );
}

function BillRow({ label, values }: { label: string; values: string[] }) {
  return (
    <tr>
      <th scope="row" className="py-0.5 text-left font-normal text-muted-foreground">
        {label}
      </th>
      {values.map((value, index) => (
        <td key={index} className="py-0.5 text-right">
          {value}
        </td>
      ))}
    </tr>
  );
}

function SlabWarning({ label, bill }: { label: string; bill: MeterBill }) {
  if (!bill.protected) {
    return (
      <li className="flex items-start gap-1.5">
        <TriangleAlert className="mt-0.5 size-3.5 shrink-0 text-destructive" aria-hidden />
        <span>{label} is over 200 units: it loses protected rates for six months.</span>
      </li>
    );
  }
  if (bill.units > 100) {
    return (
      <li className="flex items-start gap-1.5">
        <TriangleAlert className="mt-0.5 size-3.5 shrink-0 text-amber-600 dark:text-amber-400" aria-hidden />
        <span>{label} goes over 100 units: fixed charges rise from Rs 400 to Rs 600 and units above 100 cost 13.01.</span>
      </li>
    );
  }
  return null;
}

function SavingsTable({
  solarOnly,
  readOnly,
  meters,
  rows,
  pending,
  error,
  onSave,
}: {
  solarOnly: boolean;
  readOnly: boolean;
  meters: MeterInfo[];
  rows: PeriodSavings[];
  pending: boolean;
  error: string | null;
  onSave: (start: string, values: Record<number, number>) => Promise<unknown>;
}) {
  const [editing, setEditing] = useState<string | null>(null);
  const finished = rows.filter((row) => !row.partial);
  const total = finished.reduce((sum, row) => sum + row.saved, 0);
  const newestFirst = [...rows].reverse();
  const stacks = !solarOnly;
  const gap = stacks ? "pl-2" : undefined;
  const wide = stacks ? "hidden @md:table-cell" : undefined;

  return (
    <div>
      <p className="flex flex-wrap items-baseline justify-between gap-x-2 text-micro font-medium uppercase tracking-wide text-muted-foreground">
        <span>{solarOnly ? "Saved by solar" : "Saved by solar & battery"}</span>
        {finished.length > 0 ? (
          <span className="normal-case tracking-normal tabular-nums">
            {rupees(total)} over {finished.length} {finished.length === 1 ? "bill" : "bills"}
          </span>
        ) : null}
      </p>
      {rows.length === 0 ? (
        <p className="mt-2 text-sm text-muted-foreground">Savings show up once a bill period has data.</p>
      ) : (
        <>
          <SavingsBars rows={rows} />
          <div className={cn(stacks && "@container", "overflow-x-auto")}>
            <table className={cn("mt-2 w-full text-xs tabular-nums", !stacks && "min-w-[30rem]")}>
              <thead className="text-muted-foreground">
                <tr className={stacks ? "align-bottom" : undefined}>
                  <th scope="col" className="pb-1 text-left font-normal">
                    Bill
                  </th>
                  <th scope="col" className={cn("pb-1 text-right font-normal", gap)}>
                    Units
                  </th>
                  <th scope="col" className={cn("pb-1 text-right font-normal", gap, wide)}>
                    Without solar
                  </th>
                  <th scope="col" className={cn("pb-1 text-right font-normal", gap)}>
                    Bill
                    {stacks ? <span className="block @md:hidden">without solar</span> : null}
                  </th>
                  <th scope="col" className={cn("pb-1 text-right font-normal", gap, wide)}>
                    Without solar
                  </th>
                  <th scope="col" className={cn("pb-1 text-right font-normal", gap)}>
                    Saved
                  </th>
                </tr>
              </thead>
              <tbody>
                {newestFirst.map((row) =>
                  editing === row.start ? (
                    <tr key={row.start}>
                      <td colSpan={6} className="py-1">
                        <BilledUnitsForm
                          label={monthOf(row.end)}
                          meters={meters}
                          pending={pending}
                          onCancel={() => setEditing(null)}
                          onSave={async (values) => {
                            await onSave(row.start, values);
                            setEditing(null);
                          }}
                        />
                      </td>
                    </tr>
                  ) : (
                    <tr key={row.start} className="align-baseline">
                      <th scope="row" className="py-1 text-left font-normal">
                        <span className="text-foreground">{monthOf(row.end)}</span>
                        <span className="ml-1.5 inline-flex items-center gap-1">
                          {row.partial ? (
                            <Badge variant="secondary">so far</Badge>
                          ) : row.billed || readOnly ? null : (
                            <button type="button" onClick={() => setEditing(row.start)} className={cn(TEXT_BUTTON, "text-micro")}>
                              enter bill
                            </button>
                          )}
                          {row.coverage < 0.95 ? (
                            <span className="text-micro text-muted-foreground" title="Share of the period the inverter's log covers">
                              {fmtNumber(row.coverage * 100, 0)}% logged
                            </span>
                          ) : null}
                        </span>
                      </th>
                      <td className={cn("py-1 text-right", gap)}>
                        {fmtNumber(row.units, 0)}
                        {stacks ? <span className="block text-muted-foreground @md:hidden">{fmtNumber(row.units_without, 0)}</span> : null}
                      </td>
                      <td className={cn("py-1 text-right text-muted-foreground", gap, wide)}>{fmtNumber(row.units_without, 0)}</td>
                      <td className={cn("py-1 text-right", gap)}>
                        {rupees(row.bill)}
                        {stacks ? <span className="block text-muted-foreground @md:hidden">{rupees(row.bill_without)}</span> : null}
                      </td>
                      <td className={cn("py-1 text-right text-muted-foreground", gap, wide)}>{rupees(row.bill_without)}</td>
                      <td className={cn("py-1 text-right font-semibold", gap)}>{rupees(row.saved)}</td>
                    </tr>
                  ),
                )}
              </tbody>
            </table>
          </div>
        </>
      )}
      {error ? (
        <p role="alert" className="mt-1 text-xs text-destructive">
          {error}
        </p>
      ) : null}
      <p className="mt-2 text-micro leading-snug text-muted-foreground">
        {meters.length > 1
          ? "Without solar the house would take its whole load from the grid, split between the meters as it was, so a meter can cross 100 or 200 units."
          : "Without solar the house would take its whole load from the grid, so the meter can cross 100 or 200 units."}{" "}
        Bills you haven't entered use the app's count. Today's rates are used for every month.
      </p>
    </div>
  );
}

interface SavingsBar {
  key: string;
  label: string;
  row: PeriodSavings;
  bill: number;
  without: number;
}

function SavingsLegend({ fill, label }: { fill: string; label: string }) {
  return (
    <span className="inline-flex items-center gap-1.5">
      <span className="size-2 rounded-xs" style={{ background: fill }} aria-hidden />
      {label}
    </span>
  );
}

/** Each bill next to what it would have been without solar; the saving sits on top. */
function SavingsBars({ rows }: { rows: PeriodSavings[] }) {
  const bars: SavingsBar[] = rows.map((row) => ({
    key: row.start,
    label: `${monthOf(row.end).split(" ")[0]}${row.partial ? "*" : ""}`,
    row,
    bill: row.bill,
    without: row.bill_without,
  }));
  const peak = Math.max(1000, ...bars.map((bar) => bar.without));
  const step = peak <= 4000 ? 1000 : peak <= 10000 ? 2000 : 5000;
  const top = Math.ceil(peak / step) * step;
  const ticks = Array.from({ length: Math.round(top / step) + 1 }, (_, index) => index * step);
  const partial = rows.some((row) => row.partial);

  return (
    <div className="mt-3">
      <div
        className="h-44"
        role="img"
        aria-label={`Bills compared with what they would have been without solar, for ${rows.length} bill periods`}
      >
        <ResponsiveContainer width="100%" height="100%">
          <BarChart data={bars} margin={{ top: 18, right: 0, bottom: 0, left: 0 }} barCategoryGap="22%" barGap={2}>
            <CartesianGrid vertical={false} stroke={VIZ.grid} />
            <XAxis dataKey="label" tickLine={false} axisLine={false} tick={{ fontSize: CHART_FONT, fill: VIZ.ink }} />
            <YAxis
              orientation="right"
              domain={[0, top]}
              ticks={ticks}
              tickFormatter={(value: number) => `${value / 1000}k`}
              tick={{ fontSize: CHART_FONT, fill: VIZ.ink }}
              tickLine={false}
              axisLine={false}
              width={28}
            />
            <Tooltip
              cursor={{ fill: VIZ.grid }}
              content={({ active, payload }) => {
                const bar = payload?.[0]?.payload as SavingsBar | undefined;
                if (!active || !bar) return null;
                return (
                  <ChartTooltipBox>
                    <p className="font-medium">
                      {monthOf(bar.row.end)}
                      {bar.row.partial ? " · so far" : ""}
                    </p>
                    <p className="text-muted-foreground">
                      Bill <span className="text-foreground">{rupees(bar.bill)}</span>
                    </p>
                    <p className="text-muted-foreground">
                      Without solar <span className="text-foreground">{rupees(bar.without)}</span>
                    </p>
                    <p className="text-muted-foreground">
                      Saved <span className="font-semibold text-foreground">{rupees(bar.row.saved)}</span>
                    </p>
                  </ChartTooltipBox>
                );
              }}
            />
            <Bar dataKey="bill" fill={VIZ.accent} radius={[4, 4, 0, 0]} isAnimationActive={false} />
            <Bar dataKey="without" fill={VIZ.context} radius={[4, 4, 0, 0]} isAnimationActive={false}>
              <LabelList
                dataKey={(bar: SavingsBar) => bar.row.saved}
                position="top"
                formatter={(value: unknown) => `−${rupees(Number(value))}`}
                style={{ fontSize: CHART_FONT, fill: "var(--foreground)" }}
              />
            </Bar>
          </BarChart>
        </ResponsiveContainer>
      </div>
      <div className="mt-1 flex flex-wrap gap-x-3 gap-y-1 text-micro text-muted-foreground">
        <SavingsLegend fill={VIZ.accent} label="Your bill" />
        <SavingsLegend fill={VIZ.context} label="Without solar (saving on top)" />
        {partial ? <span>* this bill so far</span> : null}
      </div>
    </div>
  );
}

export function BilledUnitsForm({
  label,
  meters,
  pending,
  onSave,
  onCancel,
}: {
  label: string;
  meters: MeterInfo[];
  pending: boolean;
  onSave: (values: Record<number, number>) => Promise<unknown>;
  onCancel: () => void;
}) {
  const [draft, setDraft] = useState<Record<number, string>>({});
  const values = meters.map((meter) => ((draft[meter.id] ?? "").trim() === "" ? NaN : Number(draft[meter.id])));
  const ready = values.every((value) => Number.isFinite(value) && value >= 0);
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!ready) return;
    try {
      await onSave(Object.fromEntries(meters.map((meter, index) => [meter.id, values[index]])));
    } catch {
      return;
    }
  };
  return (
    <form onSubmit={submit} className="flex flex-wrap items-center gap-2">
      <span className="text-muted-foreground">{label} bill units</span>
      {meters.map((meter) => (
        <label key={meter.id} className="inline-flex items-center gap-1.5">
          {meterLabel(meters, meter.id)}
          <input
            type="number"
            inputMode="decimal"
            min={0}
            step="any"
            className={cn(FIELD, "w-16 pointer-coarse:w-20")}
            value={draft[meter.id] ?? ""}
            onChange={(event) => setDraft({ ...draft, [meter.id]: event.target.value })}
          />
        </label>
      ))}
      <Button type="submit" size="sm" disabled={pending || !ready}>
        Save
      </Button>
      <Button type="button" variant="ghost" size="sm" onClick={onCancel}>
        Cancel
      </Button>
    </form>
  );
}

export function RatesRow({
  rates,
  pending,
  error,
  onSave,
  className = "flex flex-wrap items-center gap-x-4 gap-y-2 border-t px-4 sm:px-5 py-3 text-xs text-muted-foreground",
  title = "Rates from your latest bill",
}: {
  className?: string;
  title?: string | null;
  rates: BillRates;
  pending: boolean;
  error: string | null;
  onSave: (fpa: number, qtr: number, adjustment: number) => void;
}) {
  const [draft, setDraft] = useState({
    fpa: String(rates.fpa_per_unit),
    qtr: String(rates.qtr_per_unit),
    adjustment: String(rates.adjustment_per_unit),
  });
  const [shown, setShown] = useState(rates);
  if (rates !== shown) {
    setShown(rates);
    setDraft({ fpa: String(rates.fpa_per_unit), qtr: String(rates.qtr_per_unit), adjustment: String(rates.adjustment_per_unit) });
  }
  const values = [draft.fpa, draft.qtr, draft.adjustment].map((text) => (text.trim() === "" ? NaN : Number(text)));
  const ready = values.every(Number.isFinite);
  const changed =
    ready && (values[0] !== rates.fpa_per_unit || values[1] !== rates.qtr_per_unit || values[2] !== rates.adjustment_per_unit);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (changed) onSave(values[0], values[1], values[2]);
  };
  const fields = [
    { key: "fpa", label: "Fuel adjustment", hint: "FPA … @ rate" },
    { key: "qtr", label: "QTR surcharge", hint: "per unit" },
    { key: "adjustment", label: "Tariff adjustment", hint: "per unit, negative is a discount" },
  ] as const;
  return (
    <form onSubmit={submit} className={className}>
      {title ? <span className="font-semibold text-foreground">{title}</span> : null}
      {fields.map((field) => (
        <label key={field.key} className="inline-flex items-center gap-1.5" title={field.hint}>
          {field.label}
          <input
            type="number"
            inputMode="decimal"
            step="any"
            className={cn(FIELD, "w-20 pointer-coarse:w-24")}
            value={draft[field.key]}
            onChange={(event) => setDraft({ ...draft, [field.key]: event.target.value })}
          />
        </label>
      ))}
      <Button type="submit" size="sm" variant="outline" disabled={pending || !changed}>
        Save rates
      </Button>
      {error ? (
        <span role="alert" className="text-destructive">
          {error}
        </span>
      ) : null}
    </form>
  );
}
