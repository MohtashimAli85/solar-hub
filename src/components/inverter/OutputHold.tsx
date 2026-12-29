import { useState } from "react";
import { choiceNumber, LimitChoices, type Choice, type ChoiceOption } from "@/components/timed/LimitChoices";
import { LimitForm } from "@/components/timed/LimitForm";
import { TimedRun } from "@/components/timed/TimedRun";
import { Button } from "@/components/ui/button";
import { useNow } from "@/hooks/useNow";
import type { Timed } from "@/hooks/useTimed";
import { lowBatteryWarning, sbgWarning } from "@/lib/outages";
import { leftText, minutesLeft, untilText } from "@/lib/timed";
import { OUTPUT_MODES, type UsualOutage } from "@/lib/types";

const NO_LIMIT: Choice = { key: "none", text: "" };
const SBG = "1";

function modeLabel(value: string): string {
  return OUTPUT_MODES.find((mode) => mode.value === value)?.label ?? value;
}

function minutesUntil(time: string): number | null {
  const [hours, minutes] = time.split(":").map(Number);
  if (!Number.isFinite(hours) || !Number.isFinite(minutes)) return null;
  const now = new Date();
  const at = new Date(now);
  at.setHours(hours, minutes, 0, 0);
  if (at <= now) at.setDate(at.getDate() + 1);
  return Math.max(1, Math.round((at.getTime() - now.getTime()) / 60_000));
}

export function OutputHold({
  timed,
  updatedAt,
  mode,
  soc: battery,
  floor,
  blocked,
  disabled,
  outages,
  drainPerHour,
}: {
  timed: Timed;
  updatedAt: number;
  mode: string | null;
  soc: number | null;
  floor: number | null;
  blocked?: string;
  disabled?: boolean;
  outages?: UsualOutage[];
  drainPerHour: number;
}) {
  const now = useNow(5_000);
  const [editing, setEditing] = useState(false);
  const [cancelled, setCancelled] = useState(false);
  const [choice, setChoice] = useState(NO_LIMIT);
  const run = timed.run;
  if (!timed.supported) return null;
  const value = run?.value ?? mode;
  if (value == null || (!run && blocked)) return null;
  const label = modeLabel(value);

  const open = () => {
    timed.reset();
    setChoice(run ? { key: "60", text: "" } : NO_LIMIT);
    setEditing(true);
  };
  const close = () => {
    setCancelled(true);
    setEditing(false);
    timed.reset();
  };

  const minutes = choice.key === "time" ? minutesUntil(choice.text) : choice.key === "60" || choice.key === "180" ? Number(choice.key) : null;
  const present = battery != null ? Math.round(battery) : null;
  const falling = value === SBG;
  const least = falling ? Math.max(Math.ceil(floor ?? 0), 1) : 1;
  const lowest = falling && present != null ? Math.max(present - 10, least) : null;
  const atFloor = falling && present != null && lowest != null && lowest >= present;
  const full = !falling && present != null && present >= 100;
  const initial = falling ? (lowest != null && !atFloor ? String(lowest) : "") : full ? "" : "100";
  const soc = choice.key === "soc" ? choiceNumber({ key: "other", text: choice.text }, 1, 100) : null;
  const options: ChoiceOption[] = [
    ...(run ? [] : [{ key: "none", label: "Until the automation changes it" }]),
    { key: "60", label: "1 h" },
    { key: "180", label: "3 h" },
    { key: "time", label: "Until a time", input: { type: "time", label: "Keep it until" } },
    { key: "soc", label: "Until a battery %", input: { type: "number", label: "Keep it until the battery percent", initial, suffix: present != null ? `% (now ${present}%)` : "%", min: least, max: 100, step: 1 } },
  ];

  if (editing) {
    const warning = falling ? sbgWarning(outages, now, { soc, minutes }) : null;
    return (
      <div className="rounded-lg border border-border px-3 py-2.5">
        <LimitForm
          label={`Keep ${label} for a while`}
          submitLabel={`Keep ${label}`}
          busy={timed.busy}
          disabled={minutes == null && soc == null}
          error={timed.error}
          onSubmit={() => void timed.start({ value, minutes, soc }).then((ok) => ok && setEditing(false))}
          onCancel={close}
        >
          <LimitChoices label={run ? `Keep ${label}, counted from now` : `Keep ${label}`} options={options} choice={choice} onChange={setChoice} disabled={timed.busy} />
          {choice.key === "soc" && (atFloor || full) ? (
            <p className="text-xs text-muted-foreground">{full ? "The battery is full." : "The battery is already at your minimum."}</p>
          ) : null}
          {warning ? <p className="break-words text-sm">{warning}</p> : null}
        </LimitForm>
      </div>
    );
  }

  if (run) {
    const left = minutesLeft(run, updatedAt, now);
    return (
      <div className="rounded-lg border border-border px-3 py-2.5">
        <TimedRun
          run={run}
          title={run.state === "failed" ? `Couldn't keep ${label}` : `${label} ${untilText(run) || "held"}`}
          facts={[(run.state === "running" || run.state === "starting") && !run.ends_at && left != null ? leftText(left) : null]}
          stopLabel="Hand back now"
          busy={timed.busy}
          disabled={blocked}
          error={timed.error}
          onChange={open}
          onStop={timed.stop}
        />
      </div>
    );
  }

  const warning = falling ? lowBatteryWarning(outages, now, present, drainPerHour) : null;

  return (
    <div>
      {warning ? <p className="mb-2 break-words text-sm">{warning}</p> : null}
      <Button size="sm" variant="outline" autoFocus={cancelled} disabled={disabled} onClick={open}>
        Keep it for…
      </Button>
      {timed.error ? (
        <p role="alert" className="break-words text-sm text-destructive">
          {timed.error}
        </p>
      ) : null}
    </div>
  );
}
