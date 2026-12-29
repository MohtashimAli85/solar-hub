import { useState } from "react";
import { choiceNumber, LimitChoices, type Choice, type ChoiceOption } from "@/components/timed/LimitChoices";
import { LimitForm } from "@/components/timed/LimitForm";
import { useComputerName } from "@/hooks/useComputerName";
import { useNow } from "@/hooks/useNow";
import { chargeWarning } from "@/lib/outages";
import { isDesktop, isPhoneOnItsOwn } from "@/lib/transport";
import type { UsualOutage } from "@/lib/types";

const SOC_PICKS = [50, 80, 100];
const MINUTE_PICKS = [60, 120, 180, 300];

function socChoice(wanted: number, present: number | null): Choice {
  const target = present != null && wanted <= present ? SOC_PICKS.find((pick) => pick > present) : wanted;
  if (target == null) return { key: "other", text: "" };
  return SOC_PICKS.includes(target) ? { key: String(target), text: "" } : { key: "other", text: String(target) };
}

function minuteChoice(minutes: number): Choice {
  return MINUTE_PICKS.includes(minutes) ? { key: String(minutes), text: "" } : { key: "other", text: String(Math.round((minutes / 60) * 100) / 100) };
}

export function GridChargeLimits({
  soc,
  initialSoc,
  initialMinutes,
  changing,
  busy,
  error,
  onSubmit,
  onCancel,
  outages,
}: {
  soc: number | null;
  initialSoc: number;
  initialMinutes: number;
  changing: boolean;
  busy: boolean;
  error: string | null;
  onSubmit: (limits: { soc: number | null; minutes: number }) => void;
  onCancel: () => void;
  outages?: UsualOutage[];
}) {
  const computer = useComputerName();
  const [target, setTarget] = useState(() => socChoice(initialSoc, soc));
  const [duration, setDuration] = useState(() => minuteChoice(initialMinutes));
  const full = soc != null && soc >= 100;
  const lowest = soc != null ? Math.floor(soc) + 1 : 1;
  const stopAt = full ? null : choiceNumber(target, lowest, 100);
  const hours = duration.key === "other" ? choiceNumber(duration, 0.1, 24) : null;
  const minutes = duration.key !== "other" ? Number(duration.key) : hours != null ? Math.round(hours * 60) : null;
  const host = isPhoneOnItsOwn() ? "this phone" : computer({ determiner: isDesktop ? "this" : "the" });
  const warning = chargeWarning(outages, useNow(30_000), minutes);
  const socOptions: ChoiceOption[] = [
    ...SOC_PICKS.map((pick) => ({ key: String(pick), label: `${pick}%`, disabled: soc != null && pick <= soc })),
    { key: "other", label: "Other", input: { type: "number", label: "Stop at battery percent", suffix: "%", min: lowest, max: 100, step: 1 } },
  ];
  const timeOptions: ChoiceOption[] = [
    ...MINUTE_PICKS.map((pick) => ({ key: String(pick), label: `${pick / 60} h` })),
    { key: "other", label: "Other", input: { type: "number", label: "Stop after hours", suffix: "hours", min: 0.1, max: 24, step: "any" } },
  ];

  return (
    <LimitForm
      label="Limits for charging from the grid"
      submitLabel={changing ? "Save" : "Start"}
      busy={busy}
      disabled={(!full && stopAt == null) || minutes == null}
      error={error}
      onSubmit={() => minutes != null && onSubmit({ soc: stopAt, minutes })}
      onCancel={onCancel}
    >
      {full ? (
        <p className="text-sm">The battery is full.</p>
      ) : (
        <div className="space-y-1.5">
          <LimitChoices label="Stop at" options={socOptions} choice={target} onChange={setTarget} disabled={busy} />
          {target.key === "other" && stopAt == null ? <p className="text-xs text-muted-foreground">Enter a % from {lowest} to 100.</p> : null}
        </div>
      )}
      <div className="space-y-1.5">
        <LimitChoices label={`${full ? "Stop after" : "or after"}${changing ? ", counted from now" : ""}`} options={timeOptions} choice={duration} onChange={setDuration} disabled={busy} />
        {duration.key === "other" && minutes == null ? <p className="text-xs text-muted-foreground">Enter hours, up to 24.</p> : null}
      </div>
      {warning ? <p className="break-words text-sm">{warning}</p> : null}
      <p className="text-xs text-muted-foreground">
        {full ? "" : "Stops at whichever comes first. "}Solar Hub has to stay open on {host} to stop it.
      </p>
    </LimitForm>
  );
}
