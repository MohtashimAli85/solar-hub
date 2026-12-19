import { CircleCheck, TriangleAlert } from "lucide-react";
import { useId, useState, type FormEvent, type ReactNode } from "react";
import { BillSetup } from "@/components/settings/BillSetup";
import { SettingsCard } from "@/components/settings/SettingsCard";
import { FormFooter } from "@/components/settings/SettingsForms";
import { InfoHint } from "@/components/shared/InfoHint";
import { Button } from "@/components/ui/button";
import { Field, FieldDescription, FieldGroup, FieldLabel, FieldSeparator } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { useActiveDevice } from "@/hooks/useActiveDevice";
import { useCanEdit } from "@/hooks/useCanEdit";
import { useEnergyUnits } from "@/hooks/useEnergyUnits";
import { useGoTo } from "@/hooks/useGoTo";
import { fmtNumber } from "@/lib/format";
import { METER_FILL, meterLabel } from "@/lib/meters";
import type { MeterInfo } from "@/lib/types";
import { dayMonth, meterCheck, ordinal, unitsLabel, type MeterCheck } from "@/lib/units";

const READING_DAYS = Array.from({ length: 28 }, (_, index) => index + 1);

export function SettingsSection({ title, hint, info, children }: { title: string; hint: string; info?: string; children: ReactNode }) {
  const id = useId();
  return (
    <section aria-labelledby={id} className="grid gap-3 @2xl/field-group:grid-cols-[14rem_minmax(0,1fr)] @2xl/field-group:gap-8">
      <div className="space-y-0.5">
        <h3 id={id} className="text-sm font-medium">
          {title}
          {info ? <> <InfoHint text={info} label={`About ${title}`} /></> : null}
        </h3>
        <FieldDescription>{hint}</FieldDescription>
      </div>
      <div className="min-w-0">{children}</div>
    </section>
  );
}

function ReadingPicker({
  day,
  time,
  pending,
  error,
  onSave,
}: {
  day: number;
  time: string;
  pending: boolean;
  error: string | null;
  onSave: (day: number, time: string) => void;
}) {
  const id = useId();
  const [draftDay, setDraftDay] = useState(day);
  const [draftTime, setDraftTime] = useState(time);
  const [shown, setShown] = useState({ day, time });
  if (day !== shown.day || time !== shown.time) {
    setShown({ day, time });
    setDraftDay(day);
    setDraftTime(time);
  }
  const dirty = draftDay !== day || draftTime !== time;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (dirty && draftTime) onSave(draftDay, draftTime);
  };
  return (
    <form onSubmit={submit}>
      <FieldGroup className="gap-4">
        <div className="grid max-w-md grid-cols-2 gap-3">
          <Field>
            <FieldLabel htmlFor={`${id}-day`}>Day of the month</FieldLabel>
            <Select value={String(draftDay)} onValueChange={(next) => next && setDraftDay(Number(next))} disabled={pending}>
              <SelectTrigger id={`${id}-day`} className="h-9 w-full pointer-coarse:h-11">
                <SelectValue>{ordinal(draftDay)}</SelectValue>
              </SelectTrigger>
              <SelectContent>
                {READING_DAYS.map((option) => (
                  <SelectItem key={option} value={String(option)}>
                    {ordinal(option)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </Field>
          <Field>
            <FieldLabel htmlFor={`${id}-time`}>Time</FieldLabel>
            <Input id={`${id}-time`} type="time" value={draftTime} disabled={pending} onChange={(event) => setDraftTime(event.target.value)} />
          </Field>
        </div>
        {dirty || error ? (
          <FormFooter unrestricted busy={pending} label="Save" disabled={!dirty || !draftTime} message={null} error={error}>
            <Button type="button" variant="ghost" disabled={pending} onClick={() => {
                setDraftDay(day);
                setDraftTime(time);
              }}>
              Cancel
            </Button>
          </FormFooter>
        ) : null}
      </FieldGroup>
    </form>
  );
}

function StandbyField({
  watts,
  pending,
  error,
  onSave,
}: {
  watts: number;
  pending: boolean;
  error: string | null;
  onSave: (watts: number) => void;
}) {
  const id = useId();
  const [draft, setDraft] = useState(String(watts));
  const [shown, setShown] = useState(watts);
  if (watts !== shown) {
    setShown(watts);
    setDraft(String(watts));
  }
  const value = Number(draft);
  const valid = draft.trim() !== "" && Number.isFinite(value);
  const dirty = draft !== String(watts);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!valid) {
      setDraft(String(watts));
      return;
    }
    if (value !== watts) onSave(value);
  };
  return (
    <form onSubmit={submit}>
      <FieldGroup className="gap-4">
        <Field className="max-w-xs">
          <FieldLabel htmlFor={id}>Draw in watts</FieldLabel>
          <Input id={id} type="number" inputMode="decimal" min={0} max={100} step={1} value={draft} disabled={pending} onChange={(event) => setDraft(event.target.value)} />
        </Field>
        {dirty || error ? (
          <FormFooter unrestricted busy={pending} label="Save" disabled={!dirty || !valid} message={null} error={error}>
            <Button type="button" variant="ghost" disabled={pending} onClick={() => setDraft(String(watts))}>
              Cancel
            </Button>
          </FormFooter>
        ) : null}
      </FieldGroup>
    </form>
  );
}

const MAX_METERS = 4;

export const METER_COUNT_ID = "meter-count";

function MeterAlertField({
  units,
  multi,
  pending,
  error,
  onSave,
}: {
  units: number | null;
  multi: boolean;
  pending: boolean;
  error: string | null;
  onSave: (units: number | null) => void;
}) {
  const id = useId();
  const text = (value: number | null) => (value == null ? "" : String(value));
  const [draft, setDraft] = useState(text(units));
  const [shown, setShown] = useState(units);
  if (units !== shown) {
    setShown(units);
    setDraft(text(units));
  }
  const dirty = draft !== text(units);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (draft.trim() === "") {
      if (units != null) onSave(null);
      return;
    }
    const value = Math.round(Number(draft));
    if (!Number.isFinite(value) || value < 1) {
      setDraft(text(units));
      return;
    }
    if (value !== units) onSave(value);
  };
  return (
    <form onSubmit={submit}>
      <FieldGroup className="gap-4">
        <Field className="max-w-xs">
          <FieldLabel htmlFor={id}>Alert at (units this bill)</FieldLabel>
          <Input
            id={id}
            type="number"
            inputMode="numeric"
            placeholder="Off"
            min={1}
            max={5000}
            step={1}
            value={draft}
            disabled={pending}
            onChange={(event) => setDraft(event.target.value)}
          />
          <FieldDescription>
            {units == null
              ? "Off. Enter units to get a notification."
              : multi
                ? "Notifies once when the meter in use passes this, and names the meter to switch to."
                : "Notifies once when the meter passes this."}{" "}
            Leave it empty for no alert.
          </FieldDescription>
        </Field>
        {dirty || error ? (
          <FormFooter unrestricted busy={pending} label="Save" disabled={!dirty} message={null} error={error}>
            <Button type="button" variant="ghost" disabled={pending} onClick={() => setDraft(text(units))}>
              Cancel
            </Button>
          </FormFooter>
        ) : null}
      </FieldGroup>
    </form>
  );
}

function MeterSetup({
  meters,
  pending,
  error,
  onSave,
}: {
  meters: MeterInfo[];
  pending: boolean;
  error: string | null;
  onSave: (meters: MeterInfo[]) => Promise<unknown>;
}) {
  const id = useId();
  const initial = () => meters.map((meter) => meter.name ?? "");
  const [names, setNames] = useState(initial);
  const [shown, setShown] = useState(meters);
  if (meters !== shown) {
    setShown(meters);
    setNames(initial());
  }
  const draft: MeterInfo[] = names.map((name, index) => ({ id: index + 1, name: name.trim() === "" ? null : name.trim() }));
  const changed = draft.length !== meters.length || draft.some((meter, index) => meter.id !== meters[index].id || meter.name !== meters[index].name);
  const removed = meters.filter((meter) => meter.id > draft.length);

  const setCount = (count: number) => setNames(Array.from({ length: count }, (_, index) => names[index] ?? ""));

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (changed) void onSave(draft).catch(() => undefined);
  };

  return (
    <form onSubmit={submit}>
      <FieldGroup className="gap-4">
        <Field>
          <FieldLabel id={`${id}-count`}>How many meters</FieldLabel>
          <ToggleGroup
            aria-labelledby={`${id}-count`}
            variant="outline"
            size="lg"
            spacing={0}
            value={[String(names.length)]}
            disabled={pending}
            onValueChange={(next) => {
              const count = Number(next[0]);
              if (Number.isInteger(count) && count >= 1) setCount(count);
            }}
          >
            {Array.from({ length: MAX_METERS }, (_, index) => index + 1).map((count) => (
              <ToggleGroupItem key={count} id={count === names.length ? METER_COUNT_ID : undefined} value={String(count)} className="min-w-11">
                {count}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        </Field>
        <div className="grid gap-3 @md/field-group:grid-cols-2">
          {names.map((name, index) => (
            <Field key={index}>
              <FieldLabel htmlFor={`${id}-name-${index}`}>
                <span className="size-2 shrink-0 rounded-full" style={{ background: METER_FILL[String(index + 1)] }} aria-hidden />
                Meter {index + 1} name
              </FieldLabel>
              <Input
                id={`${id}-name-${index}`}
                type="text"
                maxLength={24}
                placeholder={`Meter ${index + 1}`}
                value={name}
                disabled={pending}
                onChange={(event) => setNames(names.map((current, at) => (at === index ? event.target.value : current)))}
              />
            </Field>
          ))}
        </div>
        {removed.length > 0 ? (
          <FieldDescription>{removed.length === 1 ? `${meterLabel(meters, removed[0].id)}'s` : "Their"} past units stay in the records.</FieldDescription>
        ) : null}
        {changed || error ? (
          <FormFooter busy={pending} label="Save meters" disabled={!changed} message={null} error={error}>
            <Button type="button" variant="ghost" disabled={pending} onClick={() => setNames(initial())}>
              Cancel
            </Button>
          </FormFooter>
        ) : null}
      </FieldGroup>
    </form>
  );
}

function CalibrationHint({
  meters,
  check,
  gapHours,
  pending,
  onUse,
  onFixReadings,
}: {
  meters: MeterInfo[];
  check: MeterCheck | null;
  gapHours: number;
  pending: boolean;
  onUse: (watts: number) => void;
  onFixReadings: () => void;
}) {
  if (!check) {
    return <p className="max-w-md leading-snug">Enter {meters.length > 1 ? "meter readings" : "a meter reading"} and the app will tell you whether this needs changing.</p>;
  }
  if (check.suspect) {
    return (
      <p className="flex max-w-md items-start gap-1.5 leading-snug">
        <TriangleAlert className="mt-0.5 size-3.5 shrink-0 text-amber-600 dark:text-amber-400" aria-hidden />
        <span>
          Leave this as it is for now — {meterLabel(meters, check.suspect.meter)}'s readings don't line up with the log yet.{" "}
          <Button type="button" variant="link" size="sm" className="h-auto p-0 align-baseline" onClick={onFixReadings}>
            Check the readings
          </Button>
        </span>
      </p>
    );
  }
  if (Math.abs(check.meters.factor - 1) < 0.03) {
    return (
      <p className="flex items-center gap-1.5">
        <CircleCheck className="size-3.5 shrink-0 text-emerald-600 dark:text-emerald-400" aria-hidden />
        {meters.length > 1 ? "The app matches your meters." : "The app matches your meter."}
      </p>
    );
  }
  if (check.suggestedWatts == null) {
    return <p className="max-w-md leading-snug">The app is off from your {meters.length > 1 ? "meters" : "meter"}, but it's too early to tell why. Check again after a few more days.</p>;
  }
  const more = check.extraKwh > 0;
  return (
    <div className="max-w-md space-y-2 leading-snug">
      <p>
        Your {meters.length > 1 ? "meters show" : "meter shows"} <span className="font-medium text-foreground">{unitsLabel(Math.abs(check.extraKwh))}</span> {more ? "more" : "fewer"}{" "}
        than the app counted since {dayMonth(check.meters.start.at)}. About{" "}
        <span className="font-medium text-foreground">{check.suggestedWatts} W</span> would close the gap
        {gapHours >= 1 ? ` — some of it may be the ${fmtNumber(gapHours, 1)} h missing from the log` : ""}.
      </p>
      <Button type="button" variant="outline" size="sm" disabled={pending} onClick={() => onUse(check.suggestedWatts!)}>
        Use {check.suggestedWatts} W
      </Button>
    </div>
  );
}

function MeterSettings({ sn }: { sn?: string }) {
  const canEdit = useCanEdit();
  const goTo = useGoTo();
  const { summary, saveReading, saveStandby, saveMeterAlert, saveMeters } = useEnergyUnits(sn);

  if (!summary) return <Skeleton className="h-48 w-full" />;
  if (!summary.configured) {
    return (
      <p className="text-sm text-muted-foreground">
        {sn ? "Add your WatchPower login above to count units." : "Add your Solar of Things login above to count units."}
      </p>
    );
  }

  const check = meterCheck(summary);
  const meters = summary.configured_meters;
  const multi = meters.length > 1;

  return (
    <FieldGroup className="gap-6">
      <SettingsSection
        title="Set up from a bill"
        hint="Type in a printed bill and the app sets up the rest."
        info="Fills in the reading day, the meter's readings and units, and tunes the bill forecast to the charges on the bill. Enter the latest bill; older months can come from its history table."
      >
        <BillSetup sn={sn} />
      </SettingsSection>
      <FieldSeparator />
      <SettingsSection title="Reading day" hint="When the meters are read each month.">
        <ReadingPicker
          day={summary.bill_reading_day}
          time={summary.bill_reading_time}
          pending={saveReading.isPending}
          error={saveReading.error ? String(saveReading.error) : null}
          onSave={(day, time) => saveReading.mutate({ day, time })}
        />
      </SettingsSection>
      {canEdit ? (
        <>
          <FieldSeparator />
          <SettingsSection title="Meters" hint="How many there are, and what to call them.">
            <MeterSetup
              meters={meters}
              pending={saveMeters.isPending}
              error={saveMeters.error ? String(saveMeters.error) : null}
              onSave={(next) => saveMeters.mutateAsync(next)}
            />
          </SettingsSection>
          <FieldSeparator />
          <SettingsSection title="Meter alert" hint={multi ? "Get told when to switch meters." : "Get told when the meter nears its limit."}>
            <MeterAlertField
              units={summary.meter_alert_units}
              multi={multi}
              pending={saveMeterAlert.isPending}
              error={saveMeterAlert.error ? String(saveMeterAlert.error) : null}
              onSave={(units) => saveMeterAlert.mutate(units)}
            />
          </SettingsSection>
        </>
      ) : null}
      <FieldSeparator />
      <SettingsSection title="Inverter's own draw" hint="Grid power its log doesn't show." info="Power the inverter itself takes from the grid, even with no load. Its log doesn't show it.">
        <div className="space-y-4">
          <StandbyField
            watts={summary.standby_w}
            pending={saveStandby.isPending}
            error={saveStandby.error ? String(saveStandby.error) : null}
            onSave={(watts) => saveStandby.mutate(watts)}
          />
          <CalibrationHint
            meters={meters}
            check={check}
            gapHours={summary.bill ? summary.bill.elapsed_hours - summary.bill.log_hours : 0}
            pending={saveStandby.isPending}
            onUse={(watts) => saveStandby.mutate(watts)}
            onFixReadings={() => void goTo({ tab: "dashboard", section: "dashboard.units.readings" })}
          />
        </div>
      </SettingsSection>
      <FieldDescription className="max-w-3xl">
        {sn
          ? "Counted from the inverter's log: the house load that solar didn't cover while the grid was on, plus the inverter's own draw from the grid. Loads not wired through the inverter aren't counted."
          : "Counted from the inverter's 5-minute log: the house load that solar and the battery didn't cover while the grid was on, plus the inverter's own draw from the grid. Loads not wired through the inverter, and grid charging of the battery, aren't counted."}{" "}
        Meter readings rescale the counts to match what the meters really show.
      </FieldDescription>
    </FieldGroup>
  );
}

export function MeterSettingsCard() {
  const active = useActiveDevice();
  const canEdit = useCanEdit();
  const focusCount = () => {
    if (canEdit) document.getElementById(METER_COUNT_ID)?.focus({ preventScroll: true });
  };
  return (
    <SettingsCard
      anchor="settings.meters"
      onReveal={focusCount}
      title="Electricity meters"
      description="How many meters you have, the day they are read, and when to be warned."
    >
      <MeterSettings sn={active.source === "watchpower" ? active.id : undefined} />
    </SettingsCard>
  );
}
