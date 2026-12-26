import { useState } from "react";
import { SwitchRow } from "@/components/inverter/SwitchRow";
import { LimitChoices, type Choice, type ChoiceOption } from "@/components/timed/LimitChoices";
import { LimitForm } from "@/components/timed/LimitForm";
import { TimedRun } from "@/components/timed/TimedRun";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { useNow } from "@/hooks/useNow";
import type { Timed } from "@/hooks/useTimed";
import { clockTime, leftText, minutesLeft } from "@/lib/timed";
import type { InverterSettings } from "@/lib/types";
import { cn } from "@/lib/utils";

const ONE_HOUR: Choice = { key: "60", text: "" };

const DURATIONS: ChoiceOption[] = [
  { key: "30", label: "30 min" },
  { key: "60", label: "1 h" },
  { key: "180", label: "3 h" },
];

export function SmartLoadRow({
  settings,
  pending,
  disabled,
  timed,
  updatedAt,
  blocked,
  onSet,
}: {
  settings: InverterSettings | null;
  pending: boolean;
  disabled?: boolean;
  timed?: Timed;
  updatedAt: number;
  blocked?: string;
  onSet: (enabled: boolean) => void;
}) {
  const now = useNow(5_000);
  const [choice, setChoice] = useState(ONE_HOUR);
  const [editing, setEditing] = useState(false);
  const [cancelled, setCancelled] = useState(false);
  const unsupported = settings?.smart_load == null;
  const on = settings?.smart_load === 1;
  const run = timed?.run ?? null;
  const canTime = Boolean(timed?.supported) && blocked == null && !unsupported;
  const left = run ? minutesLeft(run, updatedAt, now) : null;

  const toggle = (next: boolean) => {
    if (disabled || pending) return;
    setEditing(false);
    timed?.reset();
    onSet(next);
  };
  const open = () => {
    timed?.reset();
    setChoice(ONE_HOUR);
    setEditing(true);
  };
  const close = () => {
    setCancelled(true);
    setEditing(false);
    timed?.reset();
  };
  const duration = DURATIONS.find((option) => option.key === choice.key)?.label;
  const form = (value: string, label: string, submitLabel: string) =>
    timed ? (
      <LimitForm
        label="How long smart load is kept"
        submitLabel={submitLabel}
        busy={timed.busy}
        disabled={disabled || pending}
        error={timed.error}
        onSubmit={() => void timed.start({ value, minutes: Number(choice.key), soc: null }).then((ok) => ok && setEditing(false))}
        onCancel={close}
      >
        <LimitChoices label={label} options={DURATIONS} choice={choice} onChange={setChoice} disabled={timed.busy} />
      </LimitForm>
    ) : null;

  return (
    <div className={cn("space-y-2.5 rounded-lg border border-border px-3 py-2.5", (disabled || pending) && "opacity-60")}>
      <SwitchRow
        className="w-full"
        title="Smart load"
        state={on ? "on — heavy loads cut" : "off — everything runs"}
        description={unsupported ? "Not supported by this device" : "On cuts heavy and non-UPS loads to protect the battery. Off lets everything run."}
        control={<Switch aria-label="Smart load" checked={on} disabled={disabled || pending || unsupported || timed?.busy} onCheckedChange={toggle} />}
      />
      {run && timed ? (
        <div className="border-t border-border pt-2.5">
          {editing ? (
            form(run.value, `Keep it ${run.value} for, counted from now`, "Save")
          ) : (
            <TimedRun
              run={run}
              title={run.state === "failed" ? "Timed smart load failed" : `Smart load ${run.value}${run.ends_at ? ` until ${clockTime(run.ends_at)}` : ""}`}
              facts={[(run.state === "running" || run.state === "starting") && left != null ? leftText(left) : null]}
              busy={timed.busy}
              disabled={blocked}
              error={timed.error}
              onChange={open}
              onStop={timed.stop}
            />
          )}
        </div>
      ) : canTime ? (
        editing ? (
          <div className="border-t border-border pt-2.5">
            {form("on", "For how long", `${on ? "Keep heavy loads cut" : "Cut heavy loads"} for ${duration}`)}
          </div>
        ) : (
          <div>
            <Button size="sm" variant="outline" autoFocus={cancelled} disabled={disabled || pending || timed?.busy} onClick={open}>
              Keep it for…
            </Button>
            {timed?.error ? (
              <p role="alert" className="break-words text-sm text-destructive">
                {timed.error}
              </p>
            ) : null}
          </div>
        )
      ) : null}
    </div>
  );
}
