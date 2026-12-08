import { ArrowLeftRight, BatteryWarning, Bot, CircleCheck, CloudOff, Droplets, Flame, MessageCircleQuestion, type LucideIcon } from "lucide-react";
import { clock } from "@/components/automation/shared";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import type { BatteryFeed } from "@/lib/batteryReading";
import { fmtTime } from "@/lib/format";
import { meterLabel } from "@/lib/meters";
import { isDesktop } from "@/lib/transport";
import { useAutomation } from "@/hooks/useAutomation";
import { useEnergyUnits } from "@/hooks/useEnergyUnits";
import { useGoTo } from "@/hooks/useGoTo";
import type { EnergySummary, LoadEdit } from "@/lib/types";

interface Action {
  label: string;
  primary?: boolean;
  run: () => void;
}

interface Need {
  key: string;
  icon: LucideIcon;
  text: string;
  rank: number;
  actions: Action[];
}

const SWITCH_WINDOW_HOURS = 24;

function waterEdit(state: LoadEdit["state"]): LoadEdit {
  return { load: "water", state, watts: null, kwh: null, soc: null };
}

function switchDay(at: Date): string {
  const today = new Date();
  const tomorrow = new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1);
  if (at.toDateString() === today.toDateString()) return "today";
  if (at.toDateString() === tomorrow.toDateString()) return "tomorrow";
  return at.toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" });
}

function meterSwitch(summary: EnergySummary | undefined): { text: string; due: boolean } | null {
  if (!summary) return null;
  const { balance, bill, active_meter: active, configured_meters: meters } = summary;
  if (active == null || !balance || !bill?.end || balance.switch_to == null || !balance.switch_at) return null;
  const at = new Date(balance.switch_at);
  const hours = (at.getTime() - Date.now()) / 3_600_000;
  if (Number.isNaN(hours) || hours > SWITCH_WINDOW_HOURS) return null;
  const name = meterLabel(meters, balance.switch_to);
  const due = hours <= 0;
  return { due, text: due ? `Switch to ${name} now` : `Switch to ${name} ${switchDay(at)} around ${fmtTime(balance.switch_at)}` };
}

export function NeedsYouCard({
  automation,
  battery,
  inverterLoading,
  inverterOnline,
  onItsOwn,
}: {
  automation: ReturnType<typeof useAutomation>;
  battery: BatteryFeed & { isLoading: boolean };
  inverterLoading: boolean;
  inverterOnline: boolean;
  onItsOwn: boolean;
}) {
  const goTo = useGoTo();
  const energy = useEnergyUnits();
  const status = automation.status;
  const loads = status?.loads;
  const loading = battery.isLoading || inverterLoading || energy.isLoading || (!onItsOwn && !status && !automation.statusFailed);

  if (loading) {
    return (
      <Card aria-busy="true" aria-label="Needs you" data-tour="needs">
        <CardContent className="py-4 sm:py-5">
          <Skeleton className="h-10 w-full" />
        </CardContent>
      </Card>
    );
  }

  const needs: Need[] = [];
  const answering = automation.loadEdit.isPending || automation.questionAnswer.isPending || automation.geyserCloudy.isPending;

  if (loads?.question) {
    needs.push({
      key: "question",
      icon: MessageCircleQuestion,
      text: loads.question.text,
      rank: 0,
      actions: [
        { label: "Yes", primary: true, run: () => automation.questionAnswer.mutate(true) },
        { label: "No", run: () => automation.questionAnswer.mutate(false) },
      ],
    });
  }
  if (loads?.geyser.asking_since) {
    needs.push({
      key: "geyser-cloudy",
      icon: Flame,
      text: "Cloudy today: do you need the geyser?",
      rank: 0,
      actions: [
        { label: "On now", primary: true, run: () => automation.geyserCloudy.mutate(true) },
        { label: "Not today", run: () => automation.geyserCloudy.mutate(false) },
      ],
    });
  }
  if (loads?.tank_question) {
    needs.push({
      key: "tank",
      icon: Droplets,
      text: `The motor stopped at ${clock(loads.tank_question)}. Is the tank filled?`,
      rank: 0,
      actions: [
        { label: "Yes", primary: true, run: () => automation.loadEdit.mutate(waterEdit("done")) },
        { label: "No", run: () => automation.loadEdit.mutate(waterEdit("off")) },
      ],
    });
  }

  const meter = meterSwitch(energy.summary);
  if (meter) {
    needs.push({
      key: "meter-switch",
      icon: ArrowLeftRight,
      text: meter.text,
      rank: meter.due ? 1 : 5,
      actions: [{ label: "Show", run: () => void goTo({ tab: "dashboard", section: "dashboard.units" }) }],
    });
  }

  const reading = battery.reading;
  if (battery.source === "ble" && reading && (reading.freshness === "unavailable" || reading.freshness === "stale")) {
    needs.push({
      key: "battery-offline",
      icon: BatteryWarning,
      text: "Battery not connected — check Bluetooth is on",
      rank: 2,
      actions: [{ label: "Check", run: () => void goTo({ tab: "settings", section: "settings.battery" }) }],
    });
  }

  if (!inverterOnline) {
    needs.push({
      key: "inverter-offline",
      icon: CloudOff,
      text: "Can't reach the inverter cloud — check the internet and the login",
      rank: 3,
      actions: [{ label: "Check login", run: () => void goTo({ tab: "settings", section: "settings.solar-of-things" }) }],
    });
  }

  if (isDesktop && status?.ai_configured === false) {
    needs.push({
      key: "no-ai",
      icon: Bot,
      text: "Automation is off until you add an AI provider",
      rank: 4,
      actions: [{ label: "Add one", run: () => void goTo({ tab: "settings", section: "settings.ai" }) }],
    });
  }

  needs.sort((a, b) => a.rank - b.rank);

  if (needs.length === 0) {
    return (
      <Card role="status" aria-label="Needs you" data-tour="needs">
        <CardContent className="flex items-center gap-2.5 py-4 text-sm text-muted-foreground sm:py-5">
          <CircleCheck className="size-4 shrink-0" aria-hidden />
          All good — nothing needs you right now
        </CardContent>
      </Card>
    );
  }

  return (
    <Card aria-label="Needs you" className="@container" data-tour="needs">
      <CardHeader className="flex-row items-center gap-2 pb-3 sm:pb-3">
        <CardTitle>Needs you</CardTitle>
        <Badge variant="secondary">{needs.length}</Badge>
      </CardHeader>
      <CardContent>
        <ul className="divide-y divide-border border-y border-border">
          {needs.map((need) => (
            <li key={need.key} className="flex flex-col gap-2 py-3 @md:flex-row @md:items-center @md:justify-between @md:gap-4">
              <p className="flex min-w-0 items-start gap-2.5 text-sm font-medium">
                <need.icon className="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-hidden />
                <span className="min-w-0">{need.text}</span>
              </p>
              <div className="flex flex-wrap gap-2 pl-6.5 @md:shrink-0 @md:pl-0">
                {need.actions.map((action) => (
                  <Button
                    key={action.label}
                    size="sm"
                    variant={action.primary ? "default" : "outline"}
                    disabled={answering}
                    onClick={action.run}
                  >
                    {action.label}
                  </Button>
                ))}
              </div>
            </li>
          ))}
        </ul>
      </CardContent>
    </Card>
  );
}
