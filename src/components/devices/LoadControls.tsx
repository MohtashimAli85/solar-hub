import { useState } from "react";
import { Check, PlugZap, RefreshCw, type LucideIcon } from "lucide-react";
import { clock } from "@/components/automation/shared";
import { MeterBar, type Meter } from "@/components/shared/LoadVisuals";
import { durationText, LOAD_NAMES, minutesSince, scooterLine, waterView } from "@/components/shared/loads";
import { Button } from "@/components/ui/button";
import type { useAutomation } from "@/hooks/useAutomation";
import type { AutomationConfig, LoadEdit, LoadKind, LoadsStatus, SocBasis, WaterStatus } from "@/lib/types";
import { CorrectButton, CorrectionPanel } from "./Correction";

type Automation = ReturnType<typeof useAutomation>;
type SimpleKind = Exclude<LoadKind, "geyser">;

const SOC_BASIS: Record<SocBasis, string> = {
  read: "read",
  live: "read live",
  estimated: "estimated",
  full: "charger finished",
  set: "set by you",
};

const HOTPLATE_LEVELS = [200, 400, 800, 1000, 1200, 1400, 1600, 1800, 2000];

interface Option {
  value: string;
  label: string;
}

interface Action {
  label: string;
  icon?: LucideIcon;
  run: () => void;
  busy?: boolean;
}

interface Content {
  line: string;
  meter?: Meter;
  actions: Action[];
  options: Option[];
}

const STATE_OPTIONS: Record<SimpleKind, Option[]> = {
  water: [
    { value: "on", label: "Motor on" },
    { value: "off", label: "Not filled yet" },
    { value: "done", label: "Filled today" },
  ],
  hotplate: [
    ...HOTPLATE_LEVELS.map((watts) => ({ value: `on:${watts}`, label: `On at ${watts} W` })),
    { value: "done", label: "Cooked today" },
    { value: "off", label: "Not cooked today" },
  ],
  ev: [
    { value: "on", label: "Charging" },
    { value: "off", label: "Not charging" },
  ],
};

function toEdit(load: LoadKind, value: string): LoadEdit {
  const [state, watts] = value.split(":");
  return { load, state: state as LoadEdit["state"], watts: watts ? Number(watts) : null, kwh: null, soc: null };
}

function waterContent(loads: LoadsStatus, water: WaterStatus, config: AutomationConfig, automation: Automation): Content {
  const view = waterView(loads, water);
  const running = loads.water_running_since;
  return {
    line: view.line,
    meter: running
      ? {
          name: "Motor run",
          value: minutesSince(running),
          max: config.water_run_minutes,
          label: `${durationText(minutesSince(running))} of ${config.water_run_minutes} min`,
        }
      : undefined,
    actions:
      !view.done && water.phase !== "off"
        ? [{ label: "Filled", icon: Check, run: () => automation.waterDone.mutate(), busy: automation.waterDone.isPending }]
        : [],
    options: STATE_OPTIONS.water,
  };
}

function hotplateContent(loads: LoadsStatus, config: AutomationConfig, automation: Automation): Content {
  const hotplate = loads.hotplate;
  const busy = automation.hotplateFinish.isPending || automation.hotplateSkip.isPending;
  const cooking = hotplate.phase === "running" || hotplate.phase === "stop";
  const skippable = hotplate.cooking_day && (hotplate.phase === "ready" || hotplate.phase === "waiting");
  return {
    line: hotplate.note ?? "–",
    meter:
      hotplate.running_since && hotplate.running_w != null
        ? {
            name: "Cooking session",
            value: minutesSince(hotplate.running_since),
            max: config.hotplate_hours * 60,
            label: `${durationText(minutesSince(hotplate.running_since))} · about ${hotplate.running_w.toFixed(0)} W`,
          }
        : undefined,
    actions: [
      ...(cooking ? [{ label: "Done cooking", icon: Check, run: () => automation.hotplateFinish.mutate(), busy }] : []),
      ...(skippable ? [{ label: "Not cooking today", run: () => automation.hotplateSkip.mutate(), busy }] : []),
    ],
    options: STATE_OPTIONS.hotplate,
  };
}

function scooterContent(loads: LoadsStatus, config: AutomationConfig, automation: Automation): Content {
  const ev = loads.ev;
  const reading = automation.scooterRead.isPending || ev.reading;
  const canSkip = ev.phase === "ready" || ev.phase === "waiting" || ev.phase === "stop";
  const read = (label: string): Action => ({ label: reading ? "Reading…" : label, icon: RefreshCw, run: () => automation.scooterRead.mutate(true), busy: reading });
  const actions: Action[] =
    ev.phase === "off"
      ? []
      : ev.phase === "ready"
        ? [{ label: "Plugged in", icon: PlugZap, run: () => automation.loadEdit.mutate(toEdit("ev", "on")) }, read("Read its % now")]
        : [read("Read now")];
  if (canSkip && !automation.scooterSkip.isPending) actions.push({ label: "Not today", run: () => automation.scooterSkip.mutate() });
  return {
    line: scooterLine(ev),
    meter:
      ev.soc != null
        ? {
            name: "Scooter battery",
            value: ev.soc,
            max: 100,
            marker: config.ev_no_charge_above_pct,
            label: `${ev.soc.toFixed(0)}%${ev.soc_basis ? ` · ${SOC_BASIS[ev.soc_basis]}` : ""}${ev.soc_at ? ` ${clock(ev.soc_at)}` : ""}`,
          }
        : undefined,
    actions,
    options: STATE_OPTIONS.ev,
  };
}

export function LoadControls({
  kind,
  loads,
  water,
  config,
  automation,
}: {
  kind: SimpleKind;
  loads: LoadsStatus;
  water: WaterStatus;
  config: AutomationConfig;
  automation: Automation;
}) {
  const [correcting, setCorrecting] = useState(false);
  const content =
    kind === "water"
      ? waterContent(loads, water, config, automation)
      : kind === "hotplate"
        ? hotplateContent(loads, config, automation)
        : scooterContent(loads, config, automation);

  return (
    <div className="space-y-3">
      <div className="flex flex-col gap-3 @3xl:flex-row @3xl:items-start @3xl:justify-between @3xl:gap-6">
        <div className="min-w-0 space-y-2">
          <p className="break-words text-sm">{content.line}</p>
          {content.meter ? <MeterBar meter={content.meter} /> : null}
        </div>
        <div className="flex shrink-0 flex-wrap items-center gap-2 @3xl:justify-end">
          {content.actions.map((action) => (
            <Button key={action.label} size="sm" variant="outline" onClick={action.run} disabled={action.busy}>
              {action.icon ? <action.icon className={action.busy ? "animate-spin motion-reduce:animate-none" : undefined} /> : null} {action.label}
            </Button>
          ))}
          {correcting ? null : (
            <CorrectButton label={`App is wrong about the ${LOAD_NAMES[kind].toLowerCase()}? Correct it`} onClick={() => setCorrecting(true)} />
          )}
        </div>
      </div>
      {correcting ? (
        <CorrectionPanel
          question="What's true now?"
          hint="This only updates the app. Nothing is pressed."
          disabled={automation.loadCorrect.isPending}
          choices={content.options.map((option) => ({ label: option.label, run: () => automation.loadCorrect.mutateAsync(toEdit(kind, option.value)) }))}
          onClose={() => setCorrecting(false)}
        />
      ) : null}
    </div>
  );
}
