import { useId, useState, type FormEvent } from "react";
import { FormFooter } from "@/components/settings/SettingsForms";
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { useEnergyUnits } from "@/hooks/useEnergyUnits";
import { meterLabel } from "@/lib/meters";
import type { BillEntry, MeterInfo } from "@/lib/types";

const MAX_METERS = 4;
const NEW_METER = "new";

const number = (text: string): number | null => (text.trim() === "" || !Number.isFinite(Number(text)) ? null : Number(text));

function historyOf(text: string): number[] | null {
  const parts = text.split(/[\s,;]+/).filter(Boolean);
  const values = parts.map(Number);
  return values.every((value) => Number.isFinite(value) && value >= 0) ? values : null;
}

function nextMeterId(meters: MeterInfo[]): number | null {
  const free = Array.from({ length: MAX_METERS }, (_, index) => index + 1).find((id) => !meters.some((meter) => meter.id === id));
  return free ?? null;
}

const EMPTY = { date: "", previous: "", present: "", units: "", total: "", fpa: "", fpaUnits: "", history: "", name: "" };

/** One form that sets a meter up from its printed bill: readings, units, history and rates. */
export function BillSetup({ sn }: { sn?: string }) {
  const id = useId();
  const { summary, saveBill } = useEnergyUnits(sn);
  const [draft, setDraft] = useState(EMPTY);
  const [meter, setMeter] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const meters = summary?.configured_meters ?? [];
  const spare = nextMeterId(meters);
  const choice = meter ?? String(meters[0]?.id ?? 1);
  const adding = choice === NEW_METER;
  const meterId = adding ? spare : Number(choice);

  const previous = number(draft.previous);
  const present = number(draft.present);
  const history = historyOf(draft.history);
  const ready = draft.date !== "" && previous != null && present != null && present >= previous && history != null && meterId != null;
  const set = (key: keyof typeof EMPTY) => (event: { target: { value: string } }) => {
    setDone(null);
    setDraft({ ...draft, [key]: event.target.value });
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!ready || meterId == null || previous == null || present == null || history == null) return;
    const total = number(draft.total);
    const entry: BillEntry = {
      meter: meterId,
      name: draft.name.trim() || null,
      reading_date: draft.date,
      previous_reading: previous,
      present_reading: present,
      units: number(draft.units),
      total,
      fpa: number(draft.fpa),
      fpa_units: number(draft.fpaUnits) ?? number(draft.units) ?? Math.round(present - previous),
      history,
    };
    saveBill.mutate(entry, {
      onSuccess: () => {
        setDraft(EMPTY);
        setMeter(null);
        setDone(
          total != null
            ? "Saved. Readings are set from this bill and forecasts are tuned to it."
            : "Saved. Readings are set from this bill. Add its charges next time to tune the forecasts.",
        );
      },
    });
  };

  const input = (key: keyof typeof EMPTY, label: string, props: { placeholder?: string; type?: string; optional?: boolean } = {}) => (
    <Field>
      <FieldLabel htmlFor={`${id}-${key}`}>
        {label}
        {props.optional ? <span className="font-normal text-muted-foreground"> (optional)</span> : null}
      </FieldLabel>
      <Input
        id={`${id}-${key}`}
        autoComplete="off"
        type={props.type ?? "number"}
        inputMode={props.type ? undefined : "decimal"}
        step="any"
        min={props.type ? undefined : 0}
        placeholder={props.placeholder}
        value={draft[key]}
        disabled={saveBill.isPending}
        onChange={set(key)}
      />
    </Field>
  );

  return (
    <form onSubmit={submit}>
      <FieldGroup className="gap-4">
        {meters.length > 1 || spare != null ? (
          <Field className="max-w-xs">
            <FieldLabel htmlFor={`${id}-meter`}>Meter</FieldLabel>
            <Select value={choice} onValueChange={(next) => next && setMeter(next)} disabled={saveBill.isPending}>
              <SelectTrigger id={`${id}-meter`} className="h-9 w-full pointer-coarse:h-11">
                <SelectValue>{adding ? "A new meter" : meterLabel(meters, Number(choice))}</SelectValue>
              </SelectTrigger>
              <SelectContent>
                {meters.map((item) => (
                  <SelectItem key={item.id} value={String(item.id)}>
                    {meterLabel(meters, item.id)}
                  </SelectItem>
                ))}
                {spare != null ? <SelectItem value={NEW_METER}>A new meter</SelectItem> : null}
              </SelectContent>
            </Select>
          </Field>
        ) : null}
        {adding ? input("name", "Meter name", { type: "text", optional: true, placeholder: `Meter ${spare}` }) : null}
        <div className="grid gap-3 @md/field-group:grid-cols-3">
          {input("date", "Reading date", { type: "date" })}
          {input("previous", "Previous reading")}
          {input("present", "Present reading")}
        </div>
        <div className="grid gap-3 @md/field-group:grid-cols-4">
          {input("units", "Units", { optional: true, placeholder: present != null && previous != null ? String(Math.round(present - previous)) : "" })}
          {input("total", "Grand total (Rs)", { optional: true })}
          {input("fpa", "FPA / FFCA (Rs)", { optional: true })}
          {input("fpaUnits", "FPA / FFCA units", { optional: true, placeholder: draft.units || "this bill's units" })}
        </div>
        <Field>
          <FieldLabel htmlFor={`${id}-history`}>
            Units of earlier months<span className="font-normal text-muted-foreground"> (optional)</span>
          </FieldLabel>
          <Input
            id={`${id}-history`}
            autoComplete="off"
            placeholder="28 88 67 78 108 168 184 176 215 91 209 61"
            value={draft.history}
            disabled={saveBill.isPending}
            onChange={set("history")}
          />
          <FieldDescription>
            From the bill's history table, oldest first, ending with last month. This tells the app whether the meter is still on protected rates.
          </FieldDescription>
        </Field>
        {history == null ? <p className="text-sm text-destructive">Use plain numbers for the earlier months, separated by spaces.</p> : null}
        {present != null && previous != null && present < previous ? (
          <p className="text-sm text-destructive">The present reading can't be lower than the previous one.</p>
        ) : null}
        <FormFooter unrestricted busy={saveBill.isPending} label="Set up from bill" disabled={!ready} message={done} error={saveBill.error ? String(saveBill.error) : null} />
      </FieldGroup>
    </form>
  );
}
