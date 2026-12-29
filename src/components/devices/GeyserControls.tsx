import { useEffect, useState } from "react";
import { Check, Timer } from "lucide-react";
import { clock } from "@/components/automation/shared";
import { ElementLights } from "@/components/shared/LoadVisuals";
import { checkingLine, geyserHeadline, geyserLevels, geyserNow, geyserSource, heldOffText, minutesSince, quietReason } from "@/components/shared/loads";
import { choiceNumber, LimitChoices, type Choice, type ChoiceOption } from "@/components/timed/LimitChoices";
import { Button } from "@/components/ui/button";
import type { useAutomation } from "@/hooks/useAutomation";
import { useGoTo } from "@/hooks/useGoTo";
import { useInverterSettings } from "@/hooks/useInverterSettings";
import { useMacAway } from "@/hooks/useMacAway";
import { useNow } from "@/hooks/useNow";
import { geyserWarning } from "@/lib/outages";
import { isNight, leftText } from "@/lib/timed";
import type { AutomationConfig, GeyserCheck, LoadEdit, LoadsStatus } from "@/lib/types";
import { CorrectButton, CorrectionPanel } from "./Correction";
import { GeyserHeatTime } from "./GeyserHeatTime";

const CHECK_STATES: Record<GeyserCheck["state"], string> = {
  checking: "checking the load…",
  confirmed: "confirmed",
  not_confirmed: "not confirmed",
};

function checkText(check: GeyserCheck) {
  const when = check.checked_at ? ` ${clock(check.checked_at)}` : "";
  return `ESP32: ${check.action} at ${clock(check.sent_at)} · ${CHECK_STATES[check.state]}${when}. ${check.note}`;
}

type Automation = ReturnType<typeof useAutomation>;

const NIGHT_MINUTES = 15;
const DAY_MINUTES = 180;
const MIN_MINUTES = 5;

function otherMinutes(max: number): ChoiceOption {
  return { key: "other", label: "Other", input: { type: "number", label: "Run for minutes", suffix: "min", min: MIN_MINUTES, max, step: 1 } };
}

const DAY_RUNS: ChoiceOption[] = [
  { key: "hot", label: "Until hot" },
  { key: "15", label: "15 min" },
  { key: "30", label: "30 min" },
  { key: "60", label: "60 min" },
  otherMinutes(DAY_MINUTES),
];

const NIGHT_RUNS: ChoiceOption[] = [{ key: "15", label: "15 min" }, otherMinutes(NIGHT_MINUTES)];

function geyserEdit(state: LoadEdit["state"], watts: number | null = null): LoadEdit {
  return { load: "geyser", state, watts, kwh: null, soc: null };
}

export function GeyserControls({
  loads,
  config,
  automation,
}: {
  loads: LoadsStatus;
  config: AutomationConfig;
  automation: Automation;
}) {
  const goTo = useGoTo();
  const away = useMacAway();
  const [heatTimeOpen, setHeatTimeOpen] = useState(false);
  const [correcting, setCorrecting] = useState(false);
  const geyser = loads.geyser;
  const now = geyserNow(geyser);
  const levels = geyserLevels(config);
  const canSwitch = Boolean(config.geyser_esp32_host);
  const pressing = geyser.check?.state === "checking" ? geyser.check : null;
  const needsAnswer = geyser.needs_answer ?? false;
  const quiet = quietReason(automation.status);
  const heldOff = heldOffText(geyser.held_off_until);
  const source = geyserSource(now);
  const pending = automation.geyserDone.isPending || automation.geyserCloudy.isPending;
  const sending = automation.geyserSwitch.isPending;
  const blocked = away
    ? away.reason
    : pressing
    ? "Wait for the check to finish."
    : now.kind === "unsure"
      ? "The app isn't sure. Say what the geyser is doing first."
      : null;
  const switchError = automation.geyserSwitch.error ? String(automation.geyserSwitch.error) : null;
  const result = geyser.check && !pressing ? checkText(geyser.check) : null;
  const onNow = geyser.asking_since != null && !quiet;
  const hotEnough = !onNow && now.kind !== "unsure" && geyser.phase !== "off" && geyser.phase !== "done";
  const known = !pressing && now.kind !== "unsure";
  const delivered = geyser.delivered_kwh.toFixed(1);
  const notToday = (geyser.asking_since != null || geyser.rainy_plan) && !quiet;

  const say = (state: LoadEdit["state"], watts: number | null = null) => async () => {
    await automation.geyserTruth.mutateAsync(geyserEdit(state, watts));
    moved();
  };
  const truth = (
    <CorrectionPanel
      question="What is the geyser really doing?"
      hint={needsAnswer ? "The app isn't sure. This only updates the app. Nothing is pressed." : "This only updates the app. Nothing is pressed."}
      choices={[
        { label: "It's off", run: say("off") },
        ...levels.map((watts) => ({ label: `It's on at ${watts} W`, run: say("on", watts) })),
        ...(geyser.now ? [{ label: "It's on, but the water is hot", run: say("hot", now.watts ?? levels[0]) }] : []),
      ]}
      onClose={needsAnswer ? undefined : () => setCorrecting(false)}
    />
  );
  const clockNow = useNow(5_000);
  const night = isNight(automation.status, clockNow);
  const timedRuns = automation.status?.timed_defaults != null;
  const runs = night ? NIGHT_RUNS : DAY_RUNS;
  const [picked, setPicked] = useState<Choice | null>(null);
  const runFor = picked && runs.some((run) => run.key === picked.key) ? picked : { key: night ? "15" : "hot", text: "" };
  const runMax = night ? NIGHT_MINUTES : DAY_MINUTES;
  const runMinutes = !timedRuns || runFor.key === "hot" ? null : choiceNumber(runFor, MIN_MINUTES, runMax);
  const badRun = timedRuns && runFor.key !== "hot" && runMinutes == null;
  const left = geyser.run_until ? (new Date(geyser.run_until).getTime() - clockNow) / 60_000 : null;
  const smartLoadCuts = useInverterSettings().settings?.smart_load === 1;
  const heatLeft = levels.length ? ((geyser.need_kwh - geyser.delivered_kwh) / levels[0]) * 1000 * 60 : null;
  const warning = blocked == null && !smartLoadCuts ? geyserWarning(automation.status?.usual_outages, clockNow, runFor.key === "hot" ? heatLeft : runMinutes) : null;
  const [dismissed, setDismissed] = useState<string | null>(null);
  const refusal = geyser.last_refusal;
  const superseded = refusal != null && geyser.check != null && new Date(geyser.check.sent_at) > new Date(refusal.at);
  const refused = refusal && refusal.at !== dismissed && !superseded && minutesSince(refusal.at) < 60 ? refusal : null;
  const mark = [geyser.check?.sent_at, geyser.check?.state, now.kind, now.watts, refusal?.at].join("|");
  const resetSwitch = automation.geyserSwitch.reset;
  useEffect(() => resetSwitch(), [mark, resetSwitch]);
  const moved = () => {
    resetSwitch();
    setDismissed(refusal?.at ?? null);
  };
  const press = (watts: number | null) => {
    setDismissed(refusal?.at ?? null);
    automation.geyserSwitch.mutate({ watts, minutes: watts == null || runMinutes == null ? null : Math.round(runMinutes) });
  };
  const switches = [{ label: "Off", watts: null }, ...levels.map((watts) => ({ label: `${watts} W`, watts }))];

  return (
    <div className="space-y-4">
      {needsAnswer ? truth : null}
      <div className="grid gap-4 @3xl:grid-cols-2 @3xl:items-start">
        <div className="min-w-0 space-y-2">
          <div>
            <p className="text-2xl font-bold tracking-tight tabular-nums">{geyserHeadline(now, geyser.check)}</p>
            {pressing ? (
              <p className="text-sm text-muted-foreground" role="status">{checkingLine(pressing)}</p>
            ) : source ? (
              <p className="text-sm text-muted-foreground">{source}</p>
            ) : null}
          </div>
          {left != null && left > 0 ? <p className="text-sm font-medium tabular-nums">{leftText(left)}</p> : null}
          {heldOff ? (
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <p className="text-sm">{heldOff}</p>
              <Button size="sm" variant="outline" disabled={automation.geyserResume.isPending} onClick={() => automation.geyserResume.mutate()}>
                Allow it now
              </Button>
            </div>
          ) : null}
          {!pressing && !heldOff && geyser.note ? <p className="break-words text-sm">{geyser.note}</p> : null}
          {result ? <p className="break-words text-xs text-muted-foreground">{result}</p> : null}
          {geyser.phase !== "off" && !pressing && delivered !== "0.0" ? (
            <p className="text-xs text-muted-foreground">{delivered} kWh so far today</p>
          ) : null}
          {geyser.elements || canSwitch ? (
            <ElementLights
              elements={geyser.elements ?? { low: "off", high: "off", unsure: true, why: "the app doesn't know yet", at: null }}
              levels={[config.geyser_low_watts, config.geyser_high_watts]}
            />
          ) : null}
          <div className="flex flex-wrap gap-2 pt-1">
            {onNow ? (
              <Button size="sm" variant="outline" disabled={pending} onClick={() => automation.geyserCloudy.mutate(true)}>
                <Check /> On now
              </Button>
            ) : null}
            {hotEnough ? (
              <Button size="sm" variant="outline" disabled={pending} onClick={() => automation.geyserDone.mutate()}>
                <Check /> Hot enough
              </Button>
            ) : null}
            {notToday ? (
              <Button size="sm" variant="outline" disabled={pending} onClick={() => automation.geyserCloudy.mutate(false)}>
                Not today
              </Button>
            ) : null}
            <Button size="sm" variant="ghost" aria-expanded={heatTimeOpen} onClick={() => setHeatTimeOpen((value) => !value)}>
              <Timer /> Heating time
            </Button>
          </div>
        </div>
        <div className="min-w-0 space-y-3">
          {canSwitch ? (
            <div className="space-y-3 rounded-lg border border-border p-3">
              {timedRuns ? (
                <div className="space-y-1.5">
                  <LimitChoices label="Run for" options={runs} choice={runFor} onChange={setPicked} disabled={blocked != null || sending} />
                  {badRun ? <p className="text-xs text-muted-foreground">Enter minutes, from {MIN_MINUTES} to {runMax}.</p> : null}
                </div>
              ) : null}
              <div className="space-y-2">
                <div>
                  <p className="text-sm font-medium">Switch to</p>
                  <p className="text-micro text-muted-foreground">
                    {blocked ??
                      [
                        night
                          ? `Presses the remote. At night it runs for ${NIGHT_MINUTES} minutes${timedRuns ? " at most" : ""} and may use the battery.`
                          : "Presses the remote.",
                        runMinutes != null && now.kind === "on" && levels.some((watts) => watts === now.watts) ? `${now.watts} W sets the time without a press.` : null,
                      ]
                        .filter(Boolean)
                        .join(" ")}
                  </p>
                </div>
                {refused ? (
                  <p role="alert" className="break-words text-sm text-destructive">
                    {clock(refused.at)}: {refused.text}
                  </p>
                ) : null}
                <div role="group" aria-label="Switch the geyser to" className="flex flex-wrap gap-2">
                  {switches.map((option) => {
                    const selected = known && (option.watts == null ? now.kind === "off" : now.kind === "on" && now.watts === option.watts);
                    return (
                      <Button
                        key={option.label}
                        size="sm"
                        variant={selected ? "default" : "outline"}
                        aria-pressed={selected}
                        className="tabular-nums"
                        disabled={blocked != null || sending || (badRun && option.watts != null)}
                        onClick={() => press(option.watts)}
                      >
                        {option.label}
                      </Button>
                    );
                  })}
                </div>
                {warning ? <p className="break-words text-sm">{warning}</p> : null}
                {switchError ? (
                  <p role="alert" className="break-words text-sm text-destructive">
                    {switchError}
                  </p>
                ) : null}
              </div>
            </div>
          ) : (
            <p className="text-sm text-muted-foreground">
              Switch it from here once the ESP32 remote is ready.{" "}
              <Button
                variant="link"
                size="sm"
                className="h-auto p-0 align-baseline text-sm pointer-coarse:h-auto"
                onClick={() => void goTo({ tab: "devices", section: "devices.geyser.setup" })}
              >
                Set up
              </Button>
            </p>
          )}
          {needsAnswer ? null : correcting ? truth : <CorrectButton onClick={() => setCorrecting(true)} />}
        </div>
      </div>
      {heatTimeOpen ? (
        <GeyserHeatTime litres={config.geyser_tank_litres} levels={levels} runningW={geyser.running_w} onClose={() => setHeatTimeOpen(false)} />
      ) : null}
    </div>
  );
}
