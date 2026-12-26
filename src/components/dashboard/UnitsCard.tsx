import { InfoHint } from "@/components/shared/InfoHint";
import { ArrowLeftRight, CircleCheck, Info, TriangleAlert, type LucideIcon } from "lucide-react";
import { Bar, BarChart, CartesianGrid, Cell, ReferenceLine, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { CHART_FONT, ChartTooltipBox, chartStep, VIZ } from "@/components/automation/shared";
import { FormFooter } from "@/components/settings/SettingsForms";
import { SettingsSection } from "@/components/settings/MeterSettings";
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from "@/components/ui/accordion";
import { Button } from "@/components/ui/button";
import { Field, FieldDescription, FieldError, FieldGroup, FieldLabel, FieldLegend, FieldSeparator, FieldSet } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { useCanEdit } from "@/hooks/useCanEdit";
import { useEnergyUnits } from "@/hooks/useEnergyUnits";
import { useGoTo } from "@/hooks/useGoTo";
import { useGoToTarget } from "@/hooks/useGoToTarget";
import { fmtNumber, fmtTime } from "@/lib/format";
import { METER_FILL, meterKwh, meterLabel } from "@/lib/meters";
import type { BilledUnits, BillPeriod, DayUnits, EnergySummary, MeterAssignment, MeterBalance, MeterInfo, MeterNumber, MeterReading, MetersNow } from "@/lib/types";
import { cn } from "@/lib/utils";
import { dayMonth, fmtUnits, lateStart, meterCheck, parseDay, unitsLabel, type MeterCheck } from "@/lib/units";

const SOLAR_FILL = "var(--viz-accent)";
const BATTERY_FILL = "var(--viz-context-strong)";

type Editor = "readings" | "assign" | null;

function readingMoment(at: string): string {
  return `${dayMonth(at)}, ${fmtTime(at)}`;
}

function nowHHMM(): string {
  const now = new Date();
  return `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
}

function localInputValue(date: Date): string {
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

export function UnitsCard({ sn, readOnly = false }: { sn?: string; readOnly?: boolean }) {
  const canEdit = useCanEdit();
  const { summary, switchMeter, assignRange, removeAssignment, saveReadings, removeReading, saveBillUnits } =
    useEnergyUnits(sn);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [editor, setEditor] = useState<Editor>(null);
  const settingsRef = useRef<HTMLDivElement>(null);
  const goTo = useGoTo();

  const openEditor = (next: Exclude<Editor, null>) => {
    setSettingsOpen(true);
    setEditor(next);
    requestAnimationFrame(() => settingsRef.current?.scrollIntoView({ behavior: "smooth", block: "nearest" }));
  };
  const anchor = useGoToTarget<HTMLElement>("dashboard.units");
  const readingsAnchor = useGoToTarget(readOnly ? null : "dashboard.units.readings", { onReveal: () => openEditor("readings") });
  const openMeterSettings = () => void goTo({ tab: "settings", section: "settings.meters" });

  if (!summary || (summary.configured && summary.updated_at == null && !summary.error)) {
    return (
      <section ref={anchor} className="space-y-4 rounded-xl border border-border bg-card p-4 sm:p-5" aria-busy="true">
        <Skeleton className="h-4 w-40" />
        <Skeleton className="h-48 w-full" />
      </section>
    );
  }

  const check = meterCheck(summary);
  const latestReading = summary.latest_reading;
  const meters = summary.configured_meters;
  const multi = meters.length > 1;
  const unassigned = multi ? (summary.bill?.so_far.unassigned_kwh ?? 0) : 0;

  const settingsSummary = [
    latestReading ? `${multi ? "Meters" : "Meter"} checked ${dayMonth(latestReading.at)}` : `${multi ? "Meters" : "Meter"} not checked yet`,
    unassigned >= 0.005 ? `${unitsLabel(unassigned)} not on a meter` : null,
  ]
    .filter(Boolean)
    .join(" · ");

  return (
    <section ref={anchor} className="overflow-hidden rounded-xl border border-border bg-card" aria-labelledby="units-title">
      <div className="flex flex-wrap items-start justify-between gap-x-4 gap-y-2 border-b px-4 sm:px-5 py-3">
        <div>
          <h2 id="units-title" className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
            Electricity units
          </h2>
          <p className="text-micro text-muted-foreground">
            Taken from the grid · 1 unit = 1 kWh
            <StatusLine summary={summary} />
          </p>
        </div>
        {summary.configured ? (
          <Button type="button" variant="link" size="sm" className="h-auto p-0 text-micro" onClick={openMeterSettings}>
            {readOnly ? "Readings and meter settings" : "Meter settings"}
          </Button>
        ) : null}
      </div>

      {!summary.configured ? (
        <p className="px-4 sm:px-5 py-6 text-sm text-muted-foreground">{sn ? "Add your WatchPower login in Settings to count units." : "Add your Solar of Things login in Settings to count units."}</p>
      ) : (
        <>
          {multi ? (
            <PlanBand
              summary={summary}
              check={check}
              readOnly={readOnly}
              pending={switchMeter.isPending}
              error={switchMeter.error ? String(switchMeter.error) : null}
              onSwitch={(meter, at) => switchMeter.mutateAsync({ meter, at })}
            />
          ) : null}
          <div className="grid grid-cols-1 lg:grid-cols-3 lg:divide-x">
            <TodayColumn summary={summary} solarOnly={sn !== undefined} />
            <BillsColumn
              summary={summary}
              check={check}
              readOnly={readOnly}
              onCheckReadings={() => openEditor("readings")}
              billUnits={{
                pending: saveBillUnits.isPending,
                error: saveBillUnits.error ? String(saveBillUnits.error) : null,
                onSave: (values) => saveBillUnits.mutateAsync({ values }),
              }}
            />
            <RecentColumn days={summary.recent_days} meters={meters} billStart={summary.bill?.start ?? null} />
          </div>
          <AttentionStrip
            summary={summary}
            meters={meters}
            check={check}
            readOnly={readOnly}
            pending={assignRange.isPending}
            error={assignRange.error && editor !== "assign" ? String(assignRange.error) : null}
            onAssign={() => openEditor("assign")}
            onQuickAssign={(from, to, meter) => assignRange.mutate({ from, to, meter })}
            onCheckReadings={() => openEditor("readings")}
          />
        </>
      )}

      {!readOnly && !multi && summary.configured && canEdit ? (
        <p className="border-t px-4 py-2 text-micro text-muted-foreground sm:px-5">
          Have a second meter?{" "}
          <Button type="button" variant="link" size="sm" className="h-auto p-0 text-micro align-baseline" onClick={openMeterSettings}>
            Add it in meter settings
          </Button>
        </p>
      ) : null}

      {readOnly ? null : (
      <div ref={settingsRef} className="scroll-mb-4 border-t">
        <div ref={readingsAnchor}>
          <Accordion value={settingsOpen ? ["settings"] : []} onValueChange={(value) => setSettingsOpen(value.includes("settings"))}>
            <AccordionItem value="settings">
              <AccordionTrigger className="items-center px-4 sm:px-5 py-3 hover:no-underline">
                <span className="flex flex-1 flex-wrap items-baseline gap-x-3 gap-y-0.5 pr-3">
                  <span className="text-xs font-semibold text-foreground">{multi ? "Meter readings & past units" : "Meter readings"}</span>
                  <span className="text-micro font-normal tabular-nums text-muted-foreground">{settingsSummary}</span>
                </span>
              </AccordionTrigger>
              <AccordionContent className="h-auto px-4 sm:px-5 pb-4">
                <FieldGroup className="gap-6 pt-1">
                  <SettingsSection title="Meter readings" hint="Type in what the meters show so the counts match.">
                    <MeterReadings
                      open={editor === "readings"}
                      onOpenChange={(open) => setEditor(open ? "readings" : null)}
                      billStart={summary.bill?.start ?? null}
                      opening={summary.opening_reading}
                      latest={summary.latest_reading}
                      meters={meters}
                      pending={saveReadings.isPending || removeReading.isPending}
                      error={saveReadings.error ? String(saveReadings.error) : removeReading.error ? String(removeReading.error) : null}
                      onSave={(baseAt, base, at, values) => saveReadings.mutateAsync({ baseAt, base, at, values })}
                      onRemove={(at) => removeReading.mutate(at)}
                    />
                  </SettingsSection>
                  {multi ? (
                    <>
                      <FieldSeparator />
                      <SettingsSection title="Past units" hint="Say which meter the grid was on." info="Tell the app which meter earlier grid units were used on, so each meter's total is right.">
                        <AssignPast
                          meters={meters}
                          open={editor === "assign"}
                          onOpenChange={(open) => setEditor(open ? "assign" : null)}
                          billStart={summary.bill?.start ?? null}
                          assignments={summary.assignments}
                          unassigned={unassigned}
                          pending={assignRange.isPending || removeAssignment.isPending}
                          error={assignRange.error ? String(assignRange.error) : removeAssignment.error ? String(removeAssignment.error) : null}
                          onAssign={(from, to, meter) => assignRange.mutateAsync({ from, to, meter })}
                          onRemove={(from) => removeAssignment.mutate(from)}
                        />
                      </SettingsSection>
                    </>
                  ) : null}
                </FieldGroup>
              </AccordionContent>
            </AccordionItem>
          </Accordion>
        </div>
      </div>
      )}
    </section>
  );
}

function ErrorText({ error }: { error: string | null }) {
  return error ? (
    <p role="alert" className="text-destructive">
      {error}
    </p>
  ) : null;
}

function ReadingPair({ label, reading, meters }: { label: string; reading: MeterReading | undefined; meters: MeterInfo[] }) {
  return (
    <span className="inline-flex flex-col">
      <span className="text-micro text-muted-foreground">{label}</span>
      <span className="font-medium tabular-nums text-foreground">{reading ? meters.map((meter) => reading.values[String(meter.id)] ?? 0).join(" · ") : "–"}</span>
    </span>
  );
}

export function MeterReadings({
  open,
  onOpenChange,
  billStart,
  meters,
  opening,
  latest,
  pending,
  error,
  onSave,
  onRemove,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  billStart: string | null;
  meters: MeterInfo[];
  opening: MeterReading | null;
  latest: MeterReading | null;
  pending: boolean;
  error: string | null;
  onSave: (baseAt: string, base: Record<number, number>, at: string, values: Record<number, number>) => Promise<unknown>;
  onRemove: (at: string) => void;
}) {
  const id = useId();
  const textOf = (reading: MeterReading | null) =>
    Object.fromEntries(meters.map((meter) => [meter.id, reading ? String(reading.values[String(meter.id)] ?? 0) : ""]));
  const initial = () => ({
    baseAt: (opening?.at ?? billStart ?? "").slice(0, 16),
    base: textOf(opening),
    at: latest ? latest.at.slice(0, 16) : localInputValue(new Date()),
    values: textOf(latest),
  });
  const [draft, setDraft] = useState(initial);
  const [wasOpen, setWasOpen] = useState(open);
  if (open !== wasOpen) {
    setWasOpen(open);
    if (open) setDraft(initial());
  }
  const multi = meters.length > 1;
  const numberOf = (text: string | undefined) => (text == null || text.trim() === "" ? NaN : Number(text));
  const baseNumbers = meters.map((meter) => numberOf(draft.base[meter.id]));
  const latestNumbers = meters.map((meter) => numberOf(draft.values[meter.id]));
  const ready = draft.baseAt !== "" && draft.at !== "" && [...baseNumbers, ...latestNumbers].every((value) => Number.isFinite(value) && value >= 0);
  const backwards = ready && latestNumbers.some((value, index) => value < baseNumbers[index]);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!ready || backwards) return;
    const pairs = (numbers: number[]) => Object.fromEntries(meters.map((meter, index) => [meter.id, numbers[index]]));
    try {
      await onSave(draft.baseAt, pairs(baseNumbers), draft.at, pairs(latestNumbers));
      onOpenChange(false);
    } catch {
      return;
    }
  };

  const meterInputs = (group: "base" | "values") => (
    <div className="grid grid-cols-[repeat(auto-fit,minmax(6.5rem,1fr))] gap-3">
      {meters.map((meter) => (
        <Field key={meter.id}>
          <FieldLabel htmlFor={`${id}-${group}-${meter.id}`}>{meterLabel(meters, meter.id)}</FieldLabel>
          <Input
            autoComplete="off"
            id={`${id}-${group}-${meter.id}`}
            type="number"
            inputMode="decimal"
            min={0}
            step="any"
            value={draft[group][meter.id]}
            onChange={(event) => setDraft({ ...draft, [group]: { ...draft[group], [meter.id]: event.target.value } })}
          />
        </Field>
      ))}
    </div>
  );

  if (open) {
    return (
      <form onSubmit={submit}>
        <FieldGroup className="gap-6">
          <div className="grid gap-6 @xl/field-group:grid-cols-2">
            <FieldSet>
              <FieldLegend variant="label">Bill's meter photo</FieldLegend>
              <FieldGroup className="gap-3">
                <Field>
                  <FieldLabel htmlFor={`${id}-base-at`}>Date and time above the photo</FieldLabel>
                  <Input
                    autoComplete="off"
                    id={`${id}-base-at`}
                    type="datetime-local"
                    value={draft.baseAt}
                    onChange={(event) => setDraft({ ...draft, baseAt: event.target.value })}
                  />
                </Field>
                {meterInputs("base")}
              </FieldGroup>
            </FieldSet>
            <FieldSet>
              <FieldLegend variant="label">Latest reading</FieldLegend>
              <FieldGroup className="gap-3">
                <Field>
                  <FieldLabel htmlFor={`${id}-latest-at`}>{multi ? "When you read the meters" : "When you read the meter"}</FieldLabel>
                  <Input
                    autoComplete="off"
                    id={`${id}-latest-at`}
                    type="datetime-local"
                    value={draft.at}
                    max={localInputValue(new Date())}
                    onChange={(event) => setDraft({ ...draft, at: event.target.value })}
                  />
                </Field>
                {meterInputs("values")}
              </FieldGroup>
            </FieldSet>
          </div>
          <FieldDescription>
            A “Pro-Rata” bill's Present Reading is an estimate for the reading date. Use the number on the meter in the bill's photo, and the
            date and time printed above the photo (the meter reader's visit). Previous + Outstanding units gives the same number. Type the
            decimals too.
          </FieldDescription>
          {backwards ? <FieldError>The latest reading can't be lower than the photo.</FieldError> : null}
          <FormFooter unrestricted busy={pending} label="Save readings" disabled={!ready || backwards} message={null} error={error}>
            <Button type="button" variant="ghost" onClick={() => onOpenChange(false)}>
              Cancel
            </Button>
          </FormFooter>
        </FieldGroup>
      </form>
    );
  }

  return (
    <div className="space-y-3 text-xs text-muted-foreground">
      {latest ? (
        <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
          <ReadingPair label={opening ? readingMoment(opening.at) : "Bill's meter photo"} reading={opening ?? undefined} meters={meters} />
          <span aria-hidden>→</span>
          <ReadingPair label={readingMoment(latest.at)} reading={latest} meters={meters} />
          <span className="flex items-center gap-1">
            <Button type="button" variant="outline" size="sm" onClick={() => onOpenChange(true)} disabled={!billStart}>
              Edit
            </Button>
            <Button type="button" variant="ghost" size="sm" disabled={pending} onClick={() => onRemove(latest.at)}>
              Remove
            </Button>
          </span>
        </div>
      ) : (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
          <span>{multi ? "Type in what both meters show, and the counts are corrected to match." : "Type in what the meter shows, and the counts are corrected to match."}</span>
          <Button type="button" variant="outline" size="sm" onClick={() => onOpenChange(true)} disabled={!billStart}>
            Enter readings
          </Button>
        </div>
      )}
      <ErrorText error={error} />
    </div>
  );
}

export function AssignPast({
  meters,
  open,
  onOpenChange,
  billStart,
  assignments,
  unassigned,
  pending,
  error,
  onAssign,
  onRemove,
}: {
  meters: MeterInfo[];
  open: boolean;
  onOpenChange: (open: boolean) => void;
  billStart: string | null;
  assignments: MeterAssignment[];
  unassigned: number;
  pending: boolean;
  error: string | null;
  onAssign: (from: string, to: string, meter: MeterNumber) => Promise<unknown>;
  onRemove: (from: string) => void;
}) {
  const id = useId();
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [meter, setMeter] = useState<MeterNumber>(meters[1]?.id ?? meters[0].id);
  const [wasOpen, setWasOpen] = useState(open);
  if (open !== wasOpen) {
    setWasOpen(open);
    if (open) {
      setFrom(billStart ? billStart.slice(0, 16) : "");
      setTo(localInputValue(new Date()));
    }
  }

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!from || !to) return;
    try {
      await onAssign(from, to, meter);
      onOpenChange(false);
    } catch {
      return;
    }
  };

  return (
    <div className="space-y-3 text-xs text-muted-foreground">
      {assignments.length > 0 ? (
        <ul className="divide-y divide-border border-y border-border">
          {assignments.map((assignment) => (
            <li key={assignment.from} className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 py-1.5 tabular-nums">
              <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
                <span className="size-2 shrink-0 rounded-full" style={{ background: METER_FILL[String(assignment.meter)] }} aria-hidden />
                <span className="text-foreground">
                  {readingMoment(assignment.from)} – {readingMoment(assignment.to)}
                </span>
                <span>on {meterLabel(meters, assignment.meter)}</span>
              </span>
              <Button type="button" variant="ghost" size="sm" disabled={pending} onClick={() => onRemove(assignment.from)}>
                Remove
              </Button>
            </li>
          ))}
        </ul>
      ) : null}
      {open ? (
        <form onSubmit={submit}>
          <FieldGroup className="gap-4">
            <div className="grid gap-3 @xl/field-group:grid-cols-3">
              <Field>
                <FieldLabel htmlFor={`${id}-from`}>From</FieldLabel>
                <Input autoComplete="off" id={`${id}-from`} type="datetime-local" value={from} max={to || undefined} onChange={(event) => setFrom(event.target.value)} />
              </Field>
              <Field>
                <FieldLabel htmlFor={`${id}-to`}>To</FieldLabel>
                <Input autoComplete="off" id={`${id}-to`} type="datetime-local" value={to} min={from || undefined} onChange={(event) => setTo(event.target.value)} />
              </Field>
              <Field>
                <FieldLabel htmlFor={`${id}-meter`}>The grid was on</FieldLabel>
                <Select value={String(meter)} onValueChange={(next) => next && setMeter(Number(next) as MeterNumber)}>
                  <SelectTrigger id={`${id}-meter`} className="h-9 w-full pointer-coarse:h-11">
                    <SelectValue>{meterLabel(meters, meter)}</SelectValue>
                  </SelectTrigger>
                  <SelectContent>
                    {meters.map((option) => (
                      <SelectItem key={option.id} value={String(option.id)}>
                        {meterLabel(meters, option.id)}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </Field>
            </div>
            <FormFooter unrestricted busy={pending} label="Assign" disabled={!from || !to} message={null} error={error}>
              <Button type="button" variant="ghost" onClick={() => onOpenChange(false)}>
                Cancel
              </Button>
            </FormFooter>
          </FieldGroup>
        </form>
      ) : (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
          {unassigned >= 0.005 ? (
            <span className="tabular-nums text-foreground">{unitsLabel(unassigned)} this bill aren't on a meter yet.</span>
          ) : assignments.length === 0 ? (
            <span>Every unit this bill is on a meter.</span>
          ) : null}
          <Button type="button" variant="outline" size="sm" onClick={() => onOpenChange(true)}>
            Assign a time range
          </Button>
        </div>
      )}
      {open ? null : <ErrorText error={error} />}
    </div>
  );
}

function StatusLine({ summary }: { summary: EnergySummary }) {
  if (summary.backfill) {
    return (
      <span className="tabular-nums" role="status">
        {" "}
        · Filling in past days… {summary.backfill.done} of {summary.backfill.total}
      </span>
    );
  }
  if (summary.error) {
    return (
      <span className="text-destructive" role="alert">
        {" "}
        · {summary.error}
      </span>
    );
  }
  return summary.updated_at ? <span className="tabular-nums"> · updated {fmtTime(summary.updated_at)}</span> : null;
}

function MeterRegister({ kwh }: { kwh: number }) {
  const [whole, fraction] = Math.max(0, kwh).toFixed(2).split(".");
  const digits = whole.padStart(4, "0");
  const firstSignificant = digits.search(/[1-9]/);
  const leading = firstSignificant === -1 ? digits.length - 1 : firstSignificant;
  return (
    <div className="mt-2 flex items-end gap-2">
      <div
        role="img"
        aria-label={`${unitsLabel(kwh)} from the grid today`}
        className="flex items-end gap-[3px] rounded-md bg-neutral-900 p-[3px] shadow-inner ring-1 ring-black/10 dark:bg-black/70 dark:ring-white/10"
      >
        {digits.split("").map((digit, index) => (
          <Digit key={`whole-${index}`} digit={digit} dim={index < leading} />
        ))}
        <span aria-hidden className="self-end px-px pb-1 text-xl font-bold leading-none text-neutral-100 sm:text-2xl">
          .
        </span>
        {fraction.split("").map((digit, index) => (
          <Digit key={`fraction-${index}`} digit={digit} fraction />
        ))}
      </div>
      <span className="pb-1 text-sm font-medium text-muted-foreground">units</span>
    </div>
  );
}

function Digit({ digit, dim = false, fraction = false }: { digit: string; dim?: boolean; fraction?: boolean }) {
  return (
    <span
      aria-hidden
      className={cn(
        "grid h-10 w-7 place-items-center rounded-[3px] bg-linear-to-b from-white/10 via-transparent to-white/5 text-xl sm:h-11 sm:w-8 sm:text-2xl font-semibold leading-none tabular-nums",
        fraction ? "bg-[var(--viz-accent)] text-white" : dim ? "text-neutral-500" : "text-neutral-100",
      )}
    >
      {digit}
    </span>
  );
}

function TodayColumn({ summary, solarOnly }: { summary: EnergySummary; solarOnly: boolean }) {
  const meters = summary.configured_meters;
  const today = summary.today;
  const yesterday = summary.yesterday;
  return (
    <div className="px-4 sm:px-5 py-4">
      <p className="flex items-baseline justify-between text-micro font-medium uppercase tracking-wide text-muted-foreground">
        <span>Today so far</span>
        <span className="normal-case tracking-normal">from the inverter log</span>
      </p>
      {today ? (
        <>
          <MeterRegister kwh={today.grid_kwh} />
          <p className="mt-4 text-sm tabular-nums">
            The house used <span className="font-semibold">{unitsLabel(today.house_kwh)}</span>
          </p>
          <ShareBar day={today} meters={meters} solarOnly={solarOnly} />
        </>
      ) : summary.error ? (
        <p className="mt-2 text-sm text-muted-foreground">Today's numbers show up once the inverter cloud answers.</p>
      ) : (
        <div className="mt-2 space-y-2" role="status">
          <Skeleton className="h-12 w-52" />
          <p className="text-xs text-muted-foreground">Fetching today's log from the inverter cloud…</p>
        </div>
      )}
      <p className="mt-4 border-t pt-3 text-xs tabular-nums text-muted-foreground">
        {yesterday && yesterday.house_kwh > 0 ? (
          <>
            Yesterday <span className="font-semibold text-foreground">{unitsLabel(yesterday.grid_kwh)}</span> from the grid ·{" "}
            {fmtUnits(Math.max(0, yesterday.house_kwh - yesterday.grid_kwh))} {solarOnly ? "from solar" : "from solar and the battery"}
          </>
        ) : (
          "Yesterday isn't in the records yet."
        )}
      </p>
    </div>
  );
}

function ShareBar({ day, meters, solarOnly }: { day: DayUnits; meters: MeterInfo[]; solarOnly: boolean }) {
  const multi = meters.length > 1;
  const grid = [
    ...meters.map((meter) => ({
      label: multi ? `Grid · ${meterLabel(meters, meter.id)}` : "Grid",
      kwh: meterKwh(day, meters, meter.id),
      fill: METER_FILL[String(meter.id)],
    })),
    ...(multi ? [{ label: "Grid · not assigned", kwh: day.unassigned_kwh, fill: METER_FILL.none }] : []),
  ].filter((part) => part.kwh >= 0.005);
  const parts = [
    ...(grid.length > 0 ? grid : [{ label: "Grid", kwh: 0, fill: METER_FILL.none }]),
    { label: "Solar", kwh: day.solar_kwh, fill: SOLAR_FILL },
    ...(solarOnly && day.battery_kwh <= 0 ? [] : [{ label: "Battery", kwh: day.battery_kwh, fill: BATTERY_FILL }]),
  ];
  const sum = parts.reduce((total, part) => total + part.kwh, 0);
  const total = sum > 0 ? sum : 1;
  return (
    <>
      <div className="mt-2 flex h-2 gap-px overflow-hidden rounded-full bg-muted" aria-hidden>
        {parts
          .filter((part) => part.kwh >= 0.005)
          .map((part) => (
            <div key={part.label} style={{ background: part.fill, width: `${(part.kwh / total) * 100}%` }} />
          ))}
      </div>
      <dl className="mt-2 flex flex-wrap gap-x-3 gap-y-1 text-xs tabular-nums text-muted-foreground">
        {parts.map((part) => (
          <div key={part.label} className="inline-flex items-center gap-1.5">
            <span className="size-2.5 rounded-xs" style={{ background: part.fill }} aria-hidden />
            <dt>{part.label}</dt>
            <dd className="font-medium text-foreground">{fmtUnits(part.kwh)}</dd>
          </div>
        ))}
      </dl>
    </>
  );
}

export function MeterSwitcher({
  meters,
  active,
  pending,
  error,
  onSwitch,
}: {
  meters: MeterInfo[];
  active: MeterNumber | null;
  pending: boolean;
  error: string | null;
  onSwitch: (meter: MeterNumber, at: string | null) => Promise<unknown>;
}) {
  const id = useId();
  const [target, setTarget] = useState<MeterNumber | null>(null);
  const [time, setTime] = useState("");
  const [openedAt, setOpenedAt] = useState("");

  const begin = (meter: MeterNumber) => {
    if (meter === active) return;
    const now = nowHHMM();
    setTarget(meter);
    setTime(now);
    setOpenedAt(now);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (target == null) return;
    try {
      await onSwitch(target, time && time !== openedAt ? time : null);
      setTarget(null);
    } catch {
      return;
    }
  };

  return (
    <div className="flex flex-col items-start gap-3 sm:items-end">
      <div className="flex flex-wrap items-center gap-2 text-xs">
        <span className="text-muted-foreground">Grid from</span>
        <ToggleGroup
          aria-label="Meter the changeover switch is on"
          value={active != null ? [String(active)] : []}
          onValueChange={(next) => {
            const meter = Number(next[0]);
            if (meters.some((option) => option.id === meter)) begin(meter);
          }}
          disabled={pending}
          spacing={0.5}
          className="rounded-md border border-border p-0.5"
        >
          {meters.map((meter) => (
            <ToggleGroupItem key={meter.id} value={String(meter.id)} size="sm" className="h-auto gap-1.5 rounded px-2.5 py-1 font-medium">
              <span className="size-2 rounded-full" style={{ background: METER_FILL[String(meter.id)] }} aria-hidden />
              {meterLabel(meters, meter.id)}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
      </div>
      {target != null ? (
        <form onSubmit={submit} className="w-full">
          <FieldGroup className="gap-3">
            <Field className="max-w-xs">
              <FieldLabel htmlFor={`${id}-switched`}>Switched to {meterLabel(meters, target)} at</FieldLabel>
              <Input autoComplete="off" id={`${id}-switched`} type="time" value={time} max={openedAt} onChange={(event) => setTime(event.target.value)} />
            </Field>
            <FormFooter unrestricted busy={pending} label="Save" message={null} error={error}>
              <Button type="button" variant="ghost" onClick={() => setTarget(null)}>
                Cancel
              </Button>
            </FormFooter>
          </FieldGroup>
        </form>
      ) : null}
      {error && target == null ? (
        <p role="alert" className="text-micro text-destructive">
          {error}
        </p>
      ) : null}
    </div>
  );
}

function PlanBand({
  summary,
  check,
  readOnly,
  pending,
  error,
  onSwitch,
}: {
  summary: EnergySummary;
  check: MeterCheck | null;
  readOnly: boolean;
  pending: boolean;
  error: string | null;
  onSwitch: (meter: MeterNumber, at: string | null) => Promise<unknown>;
}) {
  const { balance, bill, active_meter: active, configured_meters: meters } = summary;
  const used = (meter: MeterNumber) => (check ? check.meters.per_meter[String(meter)] : bill?.so_far.per_meter[String(meter)]) ?? 0;
  return (
    <div className="space-y-4 border-b px-4 sm:px-5 py-4">
      <div className="flex flex-wrap items-start justify-between gap-x-6 gap-y-3">
        <PlanHeadline
          meters={meters}
          balance={balance}
          active={active}
          since={summary.active_since}
          end={bill?.end ?? null}
          used={used}
          pending={pending}
          onSwitched={readOnly ? undefined : (meter) => void onSwitch(meter, null)}
        />
        {readOnly ? null : <MeterSwitcher meters={meters} active={active} pending={pending} error={error} onSwitch={onSwitch} />}
      </div>
      {bill ? <MeterBars meters={meters} bill={bill} used={used} balance={balance} active={active} /> : null}
    </div>
  );
}

function fmtOne(kwh: number): string {
  return Math.max(0, kwh).toFixed(1);
}

function sinceLabel(at: string): string {
  return new Date(at).toDateString() === new Date().toDateString() ? fmtTime(at) : dayMonth(at);
}

function roughWait(at: string): string {
  const hours = (Date.parse(at) - Date.now()) / 3_600_000;
  if (hours < 1.5) return "within the hour or so";
  if (hours < 36) return `about ${Math.round(hours)} hours`;
  return `about ${Math.round(hours / 24)} days`;
}

function PlanHeadline({
  meters,
  balance,
  active,
  since,
  end,
  used,
  pending,
  onSwitched,
}: {
  meters: MeterInfo[];
  balance: MeterBalance | null;
  active: MeterNumber | null;
  since: string | null;
  end: string | null;
  used: (meter: MeterNumber) => number;
  pending: boolean;
  onSwitched?: (meter: MeterNumber) => void;
}) {
  if (active == null) {
    return (
      <p className="text-sm text-muted-foreground">
        {onSwitched ? "Tap the meter the changeover switch is on" : "Say in Settings which meter the changeover switch is on"}, and this will say when to swap.
      </p>
    );
  }
  const name = (id: number) => meterLabel(meters, id);
  const onSince = since ? `On ${name(active)} since ${sinceLabel(since)}` : null;
  if (!balance || !end) {
    return (
      <div className="space-y-1">
        <p className="text-sm text-muted-foreground">A switch plan shows up once this bill has a few hours of data.</p>
        {onSince ? <p className="text-xs text-muted-foreground">{onSince}</p> : null}
      </div>
    );
  }
  const to = balance.switch_to;
  const due = to != null && balance.switch_at != null && new Date(balance.switch_at) <= new Date();
  const headline =
    to == null ? `Stay on ${name(active)} until the reading` : due ? `Switch to ${name(to)} now` : `Switch to ${name(to)} ${switchMoment(balance.switch_at!)}`;
  const finish = (id: number) => balance.per_meter[String(id)] ?? 0;
  const ends = meters.map((meter) => finish(meter.id));
  const even = Math.max(...ends) - Math.min(...ends) < 1;
  const others = meters.filter((meter) => meter.id !== active);
  const detail =
    to == null
      ? even
        ? `${meters.length === 2 ? "both meters" : "all meters"} end near ${unitsLabel(ends.reduce((total, kwh) => total + kwh, 0) / ends.length)} on ${dayMonth(end)}`
        : `${others.length === 1 ? `${name(others[0].id)} is` : "the other meters are"} already ahead, so ${name(active)} takes the rest of the bill`
      : due
        ? `${name(active)} has its share; ${name(to)} takes the rest, about ${unitsLabel(finish(to) - used(to))}`
        : `stay for ~${unitsLabel(finish(active) - used(active))} more (${roughWait(balance.switch_at!)}), then ${name(to)} takes the rest`;
  const subline = [onSince, detail].filter(Boolean).join(" · ");
  return (
    <div className="min-w-0 space-y-1" role="status">
      <p className="flex items-center gap-2 text-base font-semibold tabular-nums">
        <ArrowLeftRight className="size-4 shrink-0 text-muted-foreground" aria-hidden />
        {headline}
      </p>
      <p className="pl-6 text-xs tabular-nums text-muted-foreground">{subline.charAt(0).toUpperCase() + subline.slice(1)}</p>
      {due && to != null && onSwitched ? (
        <Button type="button" size="sm" variant="outline" className="mt-1 ml-6" disabled={pending} onClick={() => onSwitched(to)}>
          I've switched to {meterLabel(meters, to)}
        </Button>
      ) : null}
    </div>
  );
}

const BAR_ROW = "grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-1 sm:grid-cols-[8rem_minmax(0,1fr)_7.5rem]";

function MeterBars({
  meters,
  bill,
  used,
  balance,
  active,
}: {
  meters: MeterInfo[];
  bill: BillPeriod;
  used: (meter: MeterNumber) => number;
  balance: MeterBalance | null;
  active: MeterNumber | null;
}) {
  const finish = (meter: MeterNumber) => (balance ? (balance.per_meter[String(meter)] ?? 0) : null);
  const target = balance?.target_kwh ?? null;
  const scale = Math.max(1, target ?? 0, ...meters.map((meter) => Math.max(used(meter.id), finish(meter.id) ?? 0))) * 1.05;
  const share = (kwh: number) => Math.min(100, (Math.max(0, kwh) / scale) * 100);
  const pct = (kwh: number) => `${share(kwh)}%`;
  const endLabel = dayMonth(bill.end);

  return (
    <div className="space-y-2 text-sm tabular-nums">
      {target != null ? (
        <div className={BAR_ROW}>
          <span className="hidden sm:block" />
          <div className="relative col-span-2 h-4 sm:col-span-1">
            <span
              className={cn(
                "absolute bottom-0 whitespace-nowrap text-micro text-muted-foreground",
                share(target) > 85 ? "-translate-x-full" : share(target) > 15 && "-translate-x-1/2",
              )}
              style={{ left: pct(target) }}
            >
              even {fmtOne(target)} <InfoHint text="The mark where every meter ends up with the same units by the reading day." label="About even" />
            </span>
          </div>
        </div>
      ) : null}
      {meters.map(({ id: meter }) => {
        const fill = METER_FILL[String(meter)];
        const now = used(meter);
        const end = finish(meter);
        const name = meterLabel(meters, meter);
        const planned = end != null && end - now >= 0.05;
        const label = `${name}: ${unitsLabel(now)} so far${planned ? `, about ${unitsLabel(end)} by ${endLabel} on the plan` : ""}${
          target != null ? `; an even share is ${unitsLabel(target)}` : ""
        }`;
        return (
          <div key={meter} className={BAR_ROW}>
            <span className="order-1 inline-flex items-center gap-2 text-muted-foreground">
              <span className="size-2 shrink-0 rounded-full" style={{ background: fill }} aria-hidden />
              {name}
              {meter === active ? <span className="text-micro">· on now</span> : null}
            </span>
            <span className="order-2 text-right sm:order-3">
              <span className="font-semibold">{fmtOne(now)}</span>
              {planned ? <span className="text-xs text-muted-foreground"> → {fmtOne(end)}</span> : null}
            </span>
            <div className="relative order-3 col-span-2 h-2.5 rounded-full bg-muted sm:order-2 sm:col-span-1" role="img" aria-label={label}>
              {planned ? <div className="absolute inset-y-0 left-0 rounded-full border" style={{ width: pct(end), borderColor: fill }} /> : null}
              <div className="absolute inset-y-0 left-0 rounded-full" style={{ width: pct(now), background: fill }} />
              {target != null ? <div className="absolute -inset-y-1 w-px bg-foreground/60" style={{ left: pct(target) }} aria-hidden /> : null}
            </div>
          </div>
        );
      })}
    </div>
  );
}

function BillsColumn({
  summary,
  check,
  readOnly,
  onCheckReadings,
  billUnits,
}: {
  summary: EnergySummary;
  check: MeterCheck | null;
  readOnly: boolean;
  onCheckReadings: () => void;
  billUnits: { pending: boolean; error: string | null; onSave: (values: Record<number, number>) => Promise<unknown> };
}) {
  return (
    <div className="space-y-5 border-t px-4 sm:px-5 py-4 lg:border-t-0">
      {summary.bill ? (
        <CurrentBill period={summary.bill} meters={summary.configured_meters} check={check} onCheckReadings={readOnly ? undefined : onCheckReadings} />
      ) : (
        <p className="text-sm text-muted-foreground">Set the reading day {readOnly ? "in Settings" : "below"} to start counting this bill.</p>
      )}
      {summary.previous_bill ? <LastBill meters={summary.configured_meters} period={summary.previous_bill} firstDataDate={summary.first_data_date} billed={summary.previous_billed} readOnly={readOnly} className="border-t pt-4" {...billUnits} /> : null}
    </div>
  );
}

function SectionHeading({ title, period }: { title: string; period: BillPeriod }) {
  return (
    <p className="flex flex-wrap items-baseline justify-between gap-x-2 text-micro font-medium uppercase tracking-wide text-muted-foreground">
      <span>{title}</span>
      <span className="normal-case tracking-normal tabular-nums">
        {dayMonth(period.start)} → {dayMonth(period.end)}
      </span>
    </p>
  );
}

function CurrentBill({
  period,
  meters,
  check,
  onCheckReadings,
}: {
  period: BillPeriod;
  meters: MeterInfo[];
  check: MeterCheck | null;
  onCheckReadings?: () => void;
}) {
  const total = check ? meters.reduce((sum, meter) => sum + (check.meters.per_meter[String(meter.id)] ?? 0), 0) : period.so_far.grid_kwh;
  const forecastTotal = check ? check.forecastTotal : (period.projected?.grid_kwh ?? null);

  return (
    <div>
      <SectionHeading title="This bill" period={period} />
      <p className="mt-2 flex items-baseline gap-2 tabular-nums">
        <span className="text-2xl font-semibold">{fmtUnits(total)}</span>
        <span className="text-sm text-muted-foreground">units so far</span>
      </p>
      {forecastTotal != null && forecastTotal - total >= 0.05 ? (
        <p className="mt-0.5 text-xs tabular-nums text-muted-foreground">
          On pace for <span className="font-medium text-foreground">~{unitsLabel(forecastTotal)}</span> by {dayMonth(period.end)}
        </p>
      ) : null}
      {check ? (
        <>
          <p className="mt-2 flex flex-wrap items-center gap-x-1.5 gap-y-1 text-xs tabular-nums text-muted-foreground">
            <CircleCheck className="size-3.5 shrink-0 text-emerald-600 dark:text-emerald-400" aria-hidden />
            Checked with your {meters.length > 1 ? "meters" : "meter"} {readingMoment(check.meters.latest.at)}
            {onCheckReadings ? (
              <Button type="button" variant="link" size="sm" className="h-auto p-0 align-baseline" onClick={onCheckReadings}>
                Update
              </Button>
            ) : null}
          </p>
          <MetersVsLog period={period} configured={meters} meters={check.meters} />
        </>
      ) : (
        <p className="mt-2 flex flex-wrap items-center gap-x-1.5 gap-y-1 text-xs text-muted-foreground">
          Estimated from the inverter's log{onCheckReadings ? " ·" : ""}
          {onCheckReadings ? (
            <Button type="button" variant="link" size="sm" className="h-auto p-0 align-baseline" onClick={onCheckReadings}>
              Check against your {meters.length > 1 ? "meters" : "meter"}
            </Button>
          ) : null}
        </p>
      )}
    </div>
  );
}

function MetersVsLog({ period, configured, meters }: { period: BillPeriod; configured: MeterInfo[]; meters: MetersNow }) {
  const log = period.so_far;
  const multi = configured.length > 1;
  const rows = [
    ...configured.map((meter) => ({
      label: meterLabel(configured, meter.id),
      fill: METER_FILL[String(meter.id)],
      meter: meters.per_meter[String(meter.id)] ?? 0,
      log: meterKwh(log, configured, meter.id),
    })),
    ...(multi && log.unassigned_kwh >= 0.005 ? [{ label: "Not on a meter", fill: METER_FILL.none, meter: null, log: log.unassigned_kwh }] : []),
  ];
  const meterTotal = configured.reduce((total, meter) => total + (meters.per_meter[String(meter.id)] ?? 0), 0);
  const gap = meterTotal - log.grid_kwh;
  return (
    <div className="mt-3">
      <div className="overflow-x-auto">
      <table className="w-full text-xs tabular-nums">
        <thead className="text-muted-foreground">
          <tr>
            <th scope="col" className="pb-1 text-left font-normal">
              <span className="sr-only">Meter</span>
            </th>
            <th scope="col" className="pb-1 text-right font-normal">
              {multi ? "Meters" : "Meter"}
            </th>
            <th scope="col" className="pb-1 text-right font-normal">
              Inverter log
            </th>
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => (
            <tr key={row.label}>
              <th scope="row" className="py-0.5 text-left font-normal text-muted-foreground">
                <span className="inline-flex items-center gap-2">
                  <span className="size-2 shrink-0 rounded-full" style={{ background: row.fill }} aria-hidden />
                  {row.label}
                </span>
              </th>
              <td className="py-0.5 text-right font-medium">{row.meter != null ? fmtOne(row.meter) : "–"}</td>
              <td className="py-0.5 text-right">{fmtOne(row.log)}</td>
            </tr>
          ))}
          <tr className="border-t">
            <th scope="row" className="pt-1 text-left font-normal text-muted-foreground">
              Total
            </th>
            <td className="pt-1 text-right font-semibold">{fmtOne(meterTotal)}</td>
            <td className="pt-1 text-right font-semibold">{fmtOne(log.grid_kwh)}</td>
          </tr>
        </tbody>
      </table>
      </div>
      {Math.abs(gap) >= 0.05 && meterTotal > 0 ? (
        <p className="mt-1.5 text-xs tabular-nums text-muted-foreground">
          The inverter log is {unitsLabel(Math.abs(gap))} ({fmtNumber((Math.abs(gap) / meterTotal) * 100, 0)}%) {gap > 0 ? "under" : "over"} the
          {multi ? " meters" : " meter"}
        </p>
      ) : null}
    </div>
  );
}

export function LastBill({
  meters,
  period,
  firstDataDate,
  billed: bill,
  readOnly = false,
  className,
  pending,
  error,
  onSave,
}: {
  readOnly?: boolean;
  className?: string;
  meters: MeterInfo[];
  period: BillPeriod;
  firstDataDate: string | null;
  billed: BilledUnits | null;
  pending: boolean;
  error: string | null;
  onSave: (values: Record<number, number>) => Promise<unknown>;
}) {
  const id = useId();
  const late = lateStart(period, firstDataDate);
  const billed = bill ? Object.fromEntries(meters.map((meter) => [meter.id, bill.values[String(meter.id)] ?? 0])) : null;
  const counted = period.so_far.grid_kwh;
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState<Record<number, string>>({});
  const values = meters.map((meter) => ((draft[meter.id] ?? "").trim() === "" ? NaN : Number(draft[meter.id])));
  const ready = values.every((value) => Number.isFinite(value) && value >= 0);
  const missing = late ? 0 : period.days_total - period.days_with_data;
  const noData = late?.empty && !bill;

  const begin = () => {
    setDraft(Object.fromEntries(meters.map((meter) => [meter.id, billed ? String(billed[meter.id]) : ""])));
    setEditing(true);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!ready) return;
    try {
      await onSave(Object.fromEntries(meters.map((meter, index) => [meter.id, values[index]])));
      setEditing(false);
    } catch {
      return;
    }
  };

  const total = billed ? meters.reduce((sum, meter) => sum + billed[meter.id], 0) : counted;
  const off = billed && total > 0 ? (total - counted) / total : null;

  return (
    <div className={className}>
      <SectionHeading title="Last bill" period={period} />
      <p className="mt-1.5 flex flex-wrap items-baseline gap-x-3 gap-y-1 tabular-nums">
        {noData ? (
          <span className="text-sm text-muted-foreground">No data · this inverter was added on {dayMonth(firstDataDate ?? period.start)}</span>
        ) : (
          <span className="text-base font-semibold">{unitsLabel(total)}</span>
        )}
        {billed && meters.length > 1 ? (
          <span className="text-xs text-muted-foreground">
            {meters.map((meter) => `${meterLabel(meters, meter.id)} ${fmtUnits(billed[meter.id])}`).join(" · ")}
          </span>
        ) : null}
      </p>
      {editing ? (
        <form onSubmit={submit} className="mt-3">
          <FieldGroup className="gap-3">
            <FieldSet>
              <FieldLegend variant="label">Units on the bill</FieldLegend>
              <div className="grid grid-cols-[repeat(auto-fit,minmax(6.5rem,1fr))] gap-3">
                {meters.map((meter) => (
                  <Field key={meter.id}>
                    <FieldLabel htmlFor={`${id}-${meter.id}`}>{meterLabel(meters, meter.id)}</FieldLabel>
                    <Input
                      autoComplete="off"
                      id={`${id}-${meter.id}`}
                      type="number"
                      inputMode="decimal"
                      min={0}
                      step="any"
                      value={draft[meter.id] ?? ""}
                      onChange={(event) => setDraft({ ...draft, [meter.id]: event.target.value })}
                    />
                  </Field>
                ))}
              </div>
            </FieldSet>
            <FormFooter unrestricted busy={pending} label="Save" disabled={!ready} message={null} error={error}>
              <Button type="button" variant="ghost" onClick={() => setEditing(false)}>
                Cancel
              </Button>
            </FormFooter>
          </FieldGroup>
        </form>
      ) : (
        <p className="mt-1 flex flex-wrap items-center gap-x-1.5 gap-y-1 text-xs tabular-nums text-muted-foreground">
          {noData ? null : billed ? (
            <>
              From your bill · the app counted {fmtUnits(counted)}
              {off != null && Math.abs(off) >= 0.03 ? ` (${fmtNumber(Math.abs(off) * 100, 0)}% ${off > 0 ? "low" : "high"})` : ""}
            </>
          ) : (
            "Counted by the app · compare with your bill"
          )}
          {missing > 0 ? ` · ${missing} ${missing === 1 ? "day has" : "days have"} no data` : ""}
          {readOnly ? null : (
            <Button type="button" variant="link" size="sm" className="h-auto p-0 align-baseline" onClick={begin}>
              {billed ? "Edit" : "Enter the bill's units"}
            </Button>
          )}
        </p>
      )}
      {editing ? null : (
        <div className="mt-1 text-xs">
          <ErrorText error={error} />
        </div>
      )}
    </div>
  );
}

function switchMoment(at: string): string {
  const when = new Date(at);
  const today = new Date();
  const tomorrow = new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1);
  const day =
    when.toDateString() === today.toDateString()
      ? "today"
      : when.toDateString() === tomorrow.toDateString()
        ? "tomorrow"
        : when.toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" });
  return `${day} around ${fmtTime(at)}`;
}

export function unassignedWindow(billStart: string, assignments: MeterAssignment[]): { from: string; to: string } | null {
  const from = assignments.reduce((start, assignment) => (assignment.from <= start && assignment.to > start ? assignment.to : start), billStart);
  const to = assignments
    .map((assignment) => assignment.from)
    .filter((at) => at > from)
    .sort()[0];
  return to ? { from, to } : null;
}

interface AttentionItem {
  key: string;
  text: ReactNode;
  icon?: LucideIcon;
  actions: { label: string; onClick: () => void }[];
}

function AttentionStrip({
  summary,
  meters,
  check,
  readOnly,
  pending,
  error,
  onAssign,
  onQuickAssign,
  onCheckReadings,
}: {
  summary: EnergySummary;
  meters: MeterInfo[];
  check: MeterCheck | null;
  readOnly: boolean;
  pending: boolean;
  error: string | null;
  onAssign: () => void;
  onQuickAssign: (from: string, to: string, meter: MeterNumber) => void;
  onCheckReadings: () => void;
}) {
  const items: AttentionItem[] = [];
  const unassigned = meters.length > 1 ? (summary.bill?.so_far.unassigned_kwh ?? 0) : 0;
  const suspect = check?.suspect;
  if (unassigned >= 0.005) {
    const window = summary.bill ? unassignedWindow(summary.bill.start, summary.assignments) : null;
    items.push({
      key: "unassigned",
      text: (
        <>
          <span className="font-medium text-foreground">{unitsLabel(unassigned)}</span> in the log aren't on a meter yet
          {window ? ` (${readingMoment(window.from)} – ${readingMoment(window.to)})` : ""}
          {suspect ? ` — ${meterLabel(meters, suspect.meter)} rose ${unitsLabel(suspect.used)} this bill, so they're probably ${meterLabel(meters, suspect.meter)}'s` : ""}
        </>
      ),
      actions:
        suspect && window
          ? [
              { label: `Assign to ${meterLabel(meters, suspect.meter)}`, onClick: () => onQuickAssign(window.from, window.to, suspect.meter) },
              { label: "Other…", onClick: onAssign },
            ]
          : [{ label: "Assign", onClick: onAssign }],
    });
  } else if (suspect) {
    items.push({
      key: "suspect",
      text: `${meterLabel(meters, suspect.meter)} rose ${unitsLabel(suspect.used)} this bill but the log has almost nothing on it — the last-bill reading may be an estimate`,
      actions: [{ label: "Fix readings", onClick: onCheckReadings }],
    });
  }
  const periods = [
    { label: "this bill", period: summary.bill },
    { label: "last bill", period: summary.previous_bill },
  ].map(({ label, period }) => {
    const late = period ? lateStart(period, summary.first_data_date) : null;
    const hours = period && !late?.empty ? period.elapsed_hours - period.log_hours - (late?.preHours ?? 0) : 0;
    return { label, hours, late };
  });
  const gaps = periods.filter((gap) => gap.hours >= 1);
  const collecting = periods.find((entry) => entry.late && !entry.late.empty);
  if (collecting && summary.first_data_date) {
    items.push({ key: "collecting", text: `Collecting data since ${dayMonth(summary.first_data_date)}`, icon: Info, actions: [] });
  }
  if (gaps.length > 0) {
    items.push({
      key: "gaps",
      text: `The inverter's log is missing ${gaps.map((gap) => `${fmtNumber(gap.hours, 1)} h ${gap.label}`).join(" and ")} · real figures a little higher`,
      actions: [],
    });
  }
  if (items.length === 0) return null;

  return (
    <div className="space-y-1.5 border-t px-4 sm:px-5 py-3 text-xs tabular-nums text-muted-foreground">
      <ul className="space-y-1.5" aria-label="Needs attention">
        {items.map((item) => (
          <li key={item.key} className="flex items-start gap-2">
            {item.icon ? (
              <item.icon className="mt-0.5 size-3.5 shrink-0 text-muted-foreground" aria-hidden />
            ) : (
              <TriangleAlert className="mt-0.5 size-3.5 shrink-0 text-amber-600 dark:text-amber-400" aria-hidden />
            )}
            <span>
              {item.text}
              {(readOnly ? [] : item.actions).map((action) => (
                <span key={action.label}>
                  {" "}
                  <Button type="button" variant="link" size="sm" className="h-auto p-0 align-baseline" disabled={pending} onClick={action.onClick}>
                    {action.label}
                  </Button>
                </span>
              ))}
            </span>
          </li>
        ))}
      </ul>
      <ErrorText error={error} />
    </div>
  );
}

interface ChartRow {
  date: string;
  day: DayUnits;
  partial: boolean;
  month: string | null;
  kwh: Record<string, number>;
}

interface Segment {
  key: string;
  fill: string;
  label: string;
}

function segmentsOf(meters: MeterInfo[]): Segment[] {
  return [
    ...(meters.length > 1 ? [{ key: "none", fill: "none", label: "Not assigned" }] : []),
    ...[...meters].reverse().map((meter) => ({ key: String(meter.id), fill: String(meter.id), label: meterLabel(meters, meter.id) })),
  ];
}

function DayTick({ x, y, payload, rows, todayKey }: { x?: number | string; y?: number | string; payload?: { value: string }; rows: ChartRow[]; todayKey?: string }) {
  const row = rows.find((item) => item.date === payload?.value);
  if (!row || x == null || y == null) return null;
  const today = row.date === todayKey;
  return (
    <g transform={`translate(${x},${y})`}>
      <text dy={10} textAnchor="middle" fontSize={CHART_FONT} fill={today ? "var(--foreground)" : VIZ.ink} fontWeight={today ? 600 : 400}>
        {parseDay(row.date).getDate()}
      </text>
      {row.month ? (
        <text dy={22} textAnchor="middle" fontSize={CHART_FONT - 1} fill={VIZ.ink}>
          {row.month}
        </text>
      ) : null}
    </g>
  );
}

function RecentColumn({ days, meters, billStart }: { days: DayUnits[]; meters: MeterInfo[]; billStart: string | null }) {
  const segments = segmentsOf(meters);
  const peak = Math.max(0.5, ...days.map((day) => day.grid_kwh));
  const step = chartStep(peak);
  const top = Math.ceil(peak / step) * step;
  const ticks = Array.from({ length: Math.round(top / step) + 1 }, (_, index) => index * step);
  const todayKey = days[days.length - 1]?.date;
  const finished = days.filter((day) => day.house_kwh > 0 && day.date !== todayKey);
  const average = finished.length > 0 ? finished.reduce((total, day) => total + day.grid_kwh, 0) / finished.length : null;
  const billDay = billStart?.slice(0, 10) ?? null;
  const billInView = billDay != null && days.some((day) => day.date === billDay);
  const rows: ChartRow[] = days.map((day, index) => {
    const date = parseDay(day.date);
    const hasData = day.house_kwh > 0;
    return {
      date: day.date,
      day,
      partial: day.date === todayKey,
      month: index === 0 || date.getDate() === 1 ? date.toLocaleDateString("en-GB", { month: "short" }) : null,
      kwh: Object.fromEntries([
        ...meters.map((meter) => [String(meter.id), hasData ? meterKwh(day, meters, meter.id) : 0]),
        ["none", hasData && meters.length > 1 ? day.unassigned_kwh : 0],
      ]),
    };
  });
  const present = [...segments].reverse().filter((segment) => rows.some((row) => row.kwh[segment.key] >= 0.005));

  return (
    <div className="border-t px-4 sm:px-5 py-4 lg:border-t-0">
      <p className="flex items-baseline justify-between text-micro font-medium uppercase tracking-wide text-muted-foreground">
        <span>Last 14 days</span>
        {average != null ? <span className="normal-case tracking-normal tabular-nums">avg {unitsLabel(average)} a day</span> : null}
      </p>
      <div className="mt-3 h-48" role="img" aria-label={`Units taken from the grid each day for the last 14 days${average != null ? `, averaging ${unitsLabel(average)} a day` : ""}`}>
        <ResponsiveContainer width="100%" height="100%">
          <BarChart data={rows} margin={{ top: 4, right: 0, bottom: 0, left: 0 }} barCategoryGap={3}>
            <CartesianGrid vertical={false} stroke={VIZ.grid} />
            <XAxis
              dataKey="date"
              interval={0}
              height={40}
              tickLine={false}
              axisLine={false}
              tick={(props) => <DayTick {...props} rows={rows} todayKey={todayKey} />}
            />
            <YAxis
              orientation="right"
              domain={[0, top]}
              ticks={ticks}
              tickFormatter={(value: number) => fmtNumber(value, step < 1 ? 1 : 0)}
              tick={{ fontSize: CHART_FONT, fill: VIZ.ink }}
              tickLine={false}
              axisLine={false}
              width={24}
            />
            {billInView ? <ReferenceLine x={billDay} position="start" stroke={VIZ.contextStrong} strokeDasharray="3 3" /> : null}
            <Tooltip
              cursor={{ fill: VIZ.grid }}
              content={({ active, payload }) => {
                const row = payload?.[0]?.payload as ChartRow | undefined;
                if (!active || !row) return null;
                const { day } = row;
                const date = parseDay(day.date).toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" });
                const parts = segments.filter((segment) => row.kwh[segment.key] >= 0.005).reverse();
                return (
                  <ChartTooltipBox>
                    <p className="font-medium">
                      {date}
                      {row.partial ? " · so far" : ""}
                      {row.date === billDay ? " · new bill" : ""}
                    </p>
                    {day.house_kwh <= 0 ? (
                      <p className="text-muted-foreground">No data</p>
                    ) : (
                      <>
                        <p className="text-muted-foreground">
                          From the grid <span className="text-foreground">{unitsLabel(day.grid_kwh)}</span>
                        </p>
                        {parts.length > 1
                          ? parts.map((segment) => (
                              <p key={segment.key} className="flex items-center gap-1.5 text-muted-foreground">
                                <span className="size-2 rounded-xs" style={{ background: METER_FILL[segment.fill] }} aria-hidden />
                                {segment.label} <span className="text-foreground">{fmtUnits(row.kwh[segment.key])}</span>
                              </p>
                            ))
                          : null}
                      </>
                    )}
                  </ChartTooltipBox>
                );
              }}
            />
            {segments.map((segment) => (
              <Bar key={segment.key} dataKey={(row: ChartRow) => row.kwh[segment.key]} stackId="grid" fill={METER_FILL[segment.fill]} isAnimationActive={false}>
                {rows.map((row) => (
                  <Cell key={row.date} fillOpacity={row.partial ? 0.55 : 1} />
                ))}
              </Bar>
            ))}
          </BarChart>
        </ResponsiveContainer>
      </div>
      <div className="mt-2 flex flex-wrap gap-x-3 gap-y-1 text-micro text-muted-foreground">
        {present.map((segment) => (
          <Legend key={segment.key} fill={METER_FILL[segment.fill]} label={segment.label} />
        ))}
        {billInView ? (
          <span className="inline-flex items-center gap-1.5">
            <span className="h-2.5 border-l border-dashed border-muted-foreground/60" aria-hidden />
            New bill
          </span>
        ) : null}
      </div>
    </div>
  );
}

function Legend({ fill, label }: { fill: string; label: string }) {
  return (
    <span className="inline-flex items-center gap-1.5">
      <span className="size-2 rounded-xs" style={{ background: fill }} aria-hidden />
      {label}
    </span>
  );
}
