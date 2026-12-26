import { ChevronRight, Plug, Sun, Zap, type LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { InfoHint } from "@/components/shared/InfoHint";
import {
  checkingLine,
  geyserBadge,
  geyserHeadline,
  geyserNow,
  heldOffText,
  LOAD_ICONS,
  LOAD_NAMES,
  LOAD_ORDER,
  LOAD_PHASES,
  LOAD_SECTIONS,
  otherLoadsLine,
  scooterLine,
  spareSummary,
  switchedOn,
  waterView,
  type BadgeSpec,
} from "@/components/shared/loads";
import { badgeVariants } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useGoTo } from "@/hooks/useGoTo";
import { useGoToTarget } from "@/hooks/useGoToTarget";
import { useNow } from "@/hooks/useNow";
import { leftText, minutesLeft, untilText } from "@/lib/timed";
import type { GoToTarget } from "@/lib/goto";
import { OUTPUT_MODES, type AutomationConfig, type InverterSettings, type LoadKind, type LoadsStatus, type TimedControl, type WaterStatus } from "@/lib/types";
import { fmtNumber } from "@/lib/format";

interface RowContent {
  badge: BadgeSpec;
  line: string;
  detail?: string | null;
}

function StatusRow({ icon: Icon, name, content, target }: { icon: LucideIcon; name: string; content: RowContent | ReactNode; target: GoToTarget }) {
  const goTo = useGoTo();
  const row = content && typeof content === "object" && "badge" in content ? content : null;
  return (
    <li>
      <Button
        variant="ghost"
        className="h-auto w-full items-start justify-start gap-3 whitespace-normal rounded-none px-4 py-2.5 text-left font-normal sm:px-5 pointer-coarse:h-auto"
        onClick={() => void goTo(target)}
      >
        <Icon className="mt-0.5 text-muted-foreground" aria-hidden />
        <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1 @md:grid @md:grid-cols-[7.5rem_5.5rem_minmax(0,1fr)] @md:items-start">
          <span className="text-sm font-semibold">{name}</span>
          {row ? (
            <>
              <span className={badgeVariants({ variant: row.badge.variant, className: "justify-center" })}>{row.badge.label}</span>
              <span className="min-w-0 basis-full">
                <span className="block break-words text-sm">{row.line}</span>
                {row.detail ? <span className="block whitespace-pre-line break-words text-xs text-muted-foreground">{row.detail}</span> : null}
              </span>
            </>
          ) : (
            <span className="basis-full @md:col-span-2">{content as ReactNode}</span>
          )}
        </span>
        <ChevronRight className="mt-0.5 text-muted-foreground" aria-hidden />
      </Button>
    </li>
  );
}

interface Timing {
  timed: TimedControl[];
  updatedAt: number;
  now: number;
}

function timeLeft(run: TimedControl, { updatedAt, now }: Timing): string | null {
  const left = minutesLeft(run, updatedAt, now);
  return left == null ? null : leftText(left);
}

function modeName(value: string | number | null | undefined): string | undefined {
  return OUTPUT_MODES.find((entry) => entry.value === String(value))?.label;
}

function gridRunLine(run: TimedControl, timing: Timing): string {
  if (run.state === "failed") return "Timed grid charging failed";
  if (run.paused) return "Grid charging paused: the grid is off";
  if (run.state === "ending") return "Stopping grid charging";
  const target = run.soc != null ? ` to ${Math.round(run.soc)}%` : "";
  return [`Charging from the grid${target}`, timeLeft(run, timing)].filter(Boolean).join(", ");
}

function holdLine(run: TimedControl): string {
  const mode = modeName(run.value) ?? run.value;
  return run.state === "failed" ? `Couldn't keep ${mode}` : `${mode} ${untilText(run) || "held"}`;
}

function inverterContent(settings: InverterSettings | null, failed: boolean, config: AutomationConfig | undefined, chargeAmps: number | null, timing: Timing): RowContent | ReactNode {
  if (!settings) {
    return failed ? <span className="text-sm text-muted-foreground">Not read yet</span> : <Skeleton className="h-5 w-3/4" />;
  }
  const run = (control: TimedControl["control"]) => timing.timed.find((entry) => entry.control === control);
  const grid = run("grid_charge");
  const hold = run("output_mode");
  const smartRun = run("smart_load");
  const smartLeft = smartRun && (smartRun.state === "running" || smartRun.state === "starting") ? timeLeft(smartRun, timing) : null;
  const smartLoad = settings.smart_load == null ? "not supported" : settings.smart_load === 1 ? (smartLeft ? "on" : "on, heavy loads cut") : "off";
  const charger = settings.charger_source_priority_value;
  const stops = config ? (config.grid_charge_enabled ? `, stops at ${config.grid_charge_max_soc}%` : ", won't stop by itself") : "";
  const amps = chargeAmps != null ? ` · ${fmtNumber(chargeAmps, 1)} A` : "";
  const charging = charger == null ? "not read yet" : charger === 1 ? `on${stops}${amps}` : "off";
  return {
    badge: { label: modeName(settings.output_source_priority_value) ?? "–", variant: "secondary" },
    line: [`Smart load ${smartLoad}`, smartLeft].filter(Boolean).join(", "),
    detail: [grid ? gridRunLine(grid, timing) : `Grid charging ${charging}`, hold ? holdLine(hold) : null].filter(Boolean).join("\n"),
  } satisfies RowContent;
}

function loadContent(kind: LoadKind, loads: LoadsStatus, water: WaterStatus, now: number): RowContent {
  switch (kind) {
    case "water": {
      const view = waterView(loads, water);
      return { badge: view.badge, line: view.line };
    }
    case "geyser": {
      const geyser = loads.geyser;
      const detail = heldOffText(geyser.held_off_until) ?? (geyser.check?.state === "checking" ? checkingLine(geyser.check) : geyser.note);
      const left = geyser.run_until ? (new Date(geyser.run_until).getTime() - now) / 60_000 : null;
      const line = [geyserHeadline(geyserNow(geyser), geyser.check), left != null && left > 0 ? leftText(left) : null].filter(Boolean).join(", ");
      return { badge: geyserBadge(geyser), line, detail };
    }
    case "ev": {
      const ev = loads.ev;
      return { badge: LOAD_PHASES[ev.phase], line: scooterLine(ev), detail: ev.soc != null ? `Battery ${ev.soc.toFixed(0)}%` : null };
    }
    case "hotplate":
      return { badge: LOAD_PHASES[loads.hotplate.phase], line: loads.hotplate.note ?? "–" };
  }
}

export function NowCard({
  settings,
  settingsFailed,
  chargeAmps,
  config,
  water,
  loads,
  failed,
  timed,
  updatedAt,
}: {
  settings: InverterSettings | null;
  settingsFailed: boolean;
  chargeAmps: number | null;
  config: AutomationConfig | undefined;
  water: WaterStatus | undefined;
  loads: LoadsStatus | undefined;
  failed: boolean;
  timed: TimedControl[] | undefined;
  updatedAt: number;
}) {
  const now = useNow(5_000);
  const goTo = useGoTo();
  const anchor = useGoToTarget<HTMLElement>("dashboard.loads");
  const ready = water && loads;
  const header = ready ? spareSummary(loads, water, config) : "";
  const kinds = LOAD_ORDER.filter((kind) => switchedOn(config)[kind]);
  const others = ready ? otherLoadsLine(loads) : null;

  return (
    <section
      ref={anchor}
      data-tour={failed && !ready ? undefined : "loads"}
      aria-busy={ready || failed ? undefined : true}
      className="@container overflow-hidden rounded-xl border border-border bg-card"
    >
      <div className="space-y-1 border-b border-border px-4 py-3 sm:px-5">
        <h3 className="inline-flex items-center gap-2 text-label font-semibold uppercase tracking-wide text-muted-foreground">
          <Sun className="size-4" aria-hidden /> Right now
        </h3>
        {header ? (
          <p className="text-xs tabular-nums text-muted-foreground">
            {header} <InfoHint text="Spare is the sun power left after the house and the loads already on are covered." label="About spare sun" />
          </p>
        ) : null}
      </div>
      <ul className="divide-y divide-border">
        <StatusRow
          icon={Zap}
          name="Inverter"
          content={inverterContent(settings, settingsFailed, config, chargeAmps, { timed: timed ?? [], updatedAt, now })}
          target={{ tab: "inverter", section: "inverter.controls" }}
        />
        {ready
          ? kinds.map((kind) => (
              <StatusRow
                key={kind}
                icon={LOAD_ICONS[kind]}
                name={LOAD_NAMES[kind]}
                content={loadContent(kind, loads, water, now)}
                target={{ tab: "devices", section: LOAD_SECTIONS[kind] }}
              />
            ))
          : null}
        {others ? (
          <StatusRow
            icon={Plug}
            name="Something else"
            content={<span className="block break-words text-sm">{others}</span>}
            target={{ tab: "devices", section: "devices.others" }}
          />
        ) : null}
      </ul>
      {!ready ? (
        failed ? (
          <p className="border-t border-border px-4 py-3 text-sm text-muted-foreground sm:px-5">Couldn't load the loads. It will retry on its own.</p>
        ) : (
          <div className="divide-y divide-border border-t border-border">
            {kinds.map((kind) => (
              <div key={kind} className="px-4 py-2.5 sm:px-5">
                <Skeleton className="h-9 w-full" />
              </div>
            ))}
          </div>
        )
      ) : kinds.length === 0 ? (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border px-4 py-3 sm:px-5">
          <p className="text-sm text-muted-foreground">No loads planned yet.</p>
          <Button size="sm" variant="outline" onClick={() => void goTo({ tab: "devices", section: "devices.loads" })}>
            Add loads in Devices
          </Button>
        </div>
      ) : null}
    </section>
  );
}
