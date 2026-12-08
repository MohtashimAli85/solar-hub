import { Circle, CircleCheck } from "lucide-react";
import type { Tab } from "@/components/layout/AppNav";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Progress } from "@/components/ui/progress";
import { useAppSettings } from "@/hooks/useAppSettings";
import { useActiveDevice } from "@/hooks/useActiveDevice";
import { useAutomation } from "@/hooks/useAutomation";
import { useBattery } from "@/hooks/useBattery";
import { useCanEdit } from "@/hooks/useCanEdit";
import { useEnergyUnits } from "@/hooks/useEnergyUnits";
import { useGoTo } from "@/hooks/useGoTo";
import { useLink } from "@/hooks/useLink";
import { useSetupChecklistHidden } from "@/hooks/useSetupChecklistHidden";
import { useSources, useWatchpowerOutlook } from "@/hooks/useSources";
import { isDesktop } from "@/lib/transport";

interface Step {
  key: string;
  label: string;
  done: boolean;
  tab: Tab;
  section: string;
  optional?: boolean;
}

export function SetupChecklist() {
  const canEdit = useCanEdit();
  const active = useActiveDevice();
  if (!canEdit) return null;
  if (active.source === "watchpower") return <WatchpowerChecklist key={active.id} sn={active.id} />;
  return <Checklist />;
}

function WatchpowerChecklist({ sn }: { sn: string }) {
  const { hidden, hide } = useSetupChecklistHidden(sn);
  const appSettings = useAppSettings().settings.data;
  const energy = useEnergyUnits(sn).summary;
  const outlook = useWatchpowerOutlook(sn).data;
  if (hidden || !appSettings || !energy || !outlook) return null;

  const steps: Step[] = [
    {
      key: "panels",
      label: "Enter the size of the solar panels",
      done: outlook.panel_watts != null,
      tab: "settings",
      section: "settings.panel-size",
    },
    {
      key: "location",
      label: "Set where the panels are",
      done: appSettings.latitude != null && appSettings.longitude != null,
      tab: "settings",
      section: "settings.location",
    },
    {
      key: "meters",
      label: "Enter your meter readings",
      done: energy.readings.length > 0,
      tab: "settings",
      section: "settings.meters",
    },
  ];

  return <ChecklistCard steps={steps} onHide={hide} />;
}

function Checklist() {
  const onItsOwn = useLink().mode === "local";
  const automation = useAutomation({ enabled: !onItsOwn });
  const batterySource = useBattery().setup?.source ?? null;
  const { hidden, hide } = useSetupChecklistHidden();
  const sources = useSources();
  const appSettings = useAppSettings().settings.data;
  const energy = useEnergyUnits().summary;
  const status = automation.status;
  const config = automation.config;

  const watchAi = isDesktop && !onItsOwn;
  const ready =
    sources.data && appSettings && energy && batterySource != null && (!watchAi || status) && (onItsOwn || config);
  if (hidden || !ready) return null;

  const steps: Step[] = [
    {
      key: "login",
      label: "Sign in to the inverter cloud",
      done: sources.data.some((source) => source.configured),
      tab: "settings",
      section: sources.data.some((source) => source.kind === "watchpower" && source.configured)
        ? "settings.watchpower"
        : "settings.solar-of-things",
    },
    {
      key: "location",
      label: "Set where the panels are",
      done: appSettings.latitude != null && appSettings.longitude != null,
      tab: "settings",
      section: "settings.location",
    },
    {
      key: "battery",
      label: "Choose where the battery numbers come from",
      done: batterySource !== "unset",
      tab: "settings",
      section: "settings.battery",
    },
  ];
  if (watchAi) {
    steps.push({
      key: "ai",
      label: "Add an AI provider",
      done: status?.ai_configured !== false,
      tab: "settings",
      section: "settings.ai",
    });
  }
  steps.push({
    key: "meters",
    label: "Enter your meter readings",
    done: energy.readings.length > 0,
    tab: "settings",
    section: "settings.meters",
  });
  if (!onItsOwn && config?.geyser_enabled) {
    steps.push({
      key: "geyser",
      label: "Connect the geyser switch",
      done: config.geyser_esp32_host.trim() !== "",
      tab: "devices",
      section: "devices.geyser",
      optional: true,
    });
  }

  return <ChecklistCard steps={steps} onHide={hide} />;
}

function ChecklistCard({ steps, onHide }: { steps: Step[]; onHide: () => void }) {
  const goTo = useGoTo();
  const required = steps.filter((step) => !step.optional);
  const finished = required.filter((step) => step.done).length;
  if (finished === required.length) return null;

  return (
    <Card aria-label="Finish setting up" className="@container">
      <CardHeader className="flex-row items-center justify-between gap-2 pb-3 sm:pb-3">
        <div className="flex flex-wrap items-center gap-2">
          <CardTitle>Finish setting up</CardTitle>
          <Badge variant="secondary">
            {finished} of {required.length} done
          </Badge>
        </div>
        <Button size="sm" variant="ghost" onClick={onHide}>
          Hide
        </Button>
      </CardHeader>
      <CardContent className="space-y-3">
        <Progress value={(finished / required.length) * 100} aria-label="Setup progress" />
        <ul className="divide-y divide-border border-t border-border">
          {steps.map((step) => (
            <li key={step.key} className="flex items-center justify-between gap-3 py-2.5">
              <p className={`flex min-w-0 items-start gap-2.5 text-sm ${step.done ? "text-muted-foreground" : "font-medium"}`}>
                {step.done ? (
                  <CircleCheck className="mt-0.5 size-4 shrink-0" aria-hidden />
                ) : (
                  <Circle className="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-hidden />
                )}
                <span className="min-w-0">
                  <span className="sr-only">{step.done ? "Done: " : "Not done: "}</span>
                  {step.label}
                  {step.optional ? <span className="text-muted-foreground"> (optional)</span> : null}
                </span>
              </p>
              {step.done ? null : (
                <Button
                  size="sm"
                  variant="outline"
                  className="shrink-0"
                  onClick={() => void goTo({ tab: step.tab, section: step.section })}
                >
                  Go
                </Button>
              )}
            </li>
          ))}
        </ul>
      </CardContent>
    </Card>
  );
}
