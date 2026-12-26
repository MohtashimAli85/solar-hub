import { AlertCircle, Copy, Plus } from "lucide-react";
import { useState } from "react";
import { SectionTitle } from "@/components/automation/shared";
import { GeyserControls } from "@/components/devices/GeyserControls";
import { LoadCard } from "@/components/devices/LoadCard";
import { LoadControls } from "@/components/devices/LoadControls";
import { LoadsOverview } from "@/components/devices/LoadsOverview";
import { OtherLoadsCard } from "@/components/devices/OtherLoadsCard";
import type { SetupState } from "@/components/devices/SetupAccordion";
import { GoToAnchor } from "@/components/layout/GoToAnchor";
import { MacSide } from "@/components/remote/MacSide";
import { geyserBadge, LOAD_ICONS, LOAD_NAMES, LOAD_ORDER, LOAD_PHASES, LOAD_SECTIONS, spareSummary, switchedOn, waterView } from "@/components/shared/loads";
import { InfoHint } from "@/components/shared/InfoHint";
import { Skeleton } from "@/components/ui/skeleton";
import { GeyserSettings, HotplateSettings, ScooterSettings } from "@/components/automation/LoadsSettings";
import { WaterTankSettings } from "@/components/automation/WaterTankSettings";
import { AppliancesSettings } from "@/components/devices/AppliancesSettings";
import { DeviceControls } from "@/components/devices/DeviceControls";
import { SystemSettings } from "@/components/devices/SystemSettings";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { useAutomation } from "@/hooks/useAutomation";
import { useHousehold } from "@/hooks/useHousehold";
import type { AutomationConfig, DeviceKind, LoadKind } from "@/lib/types";

const DEVICE_KINDS: Record<LoadKind, DeviceKind> = { water: "water_motor", geyser: "geyser", ev: "scooter", hotplate: "hotplate" };

const SETUP_FORMS = {
  geyser: GeyserSettings,
  water: WaterTankSettings,
  ev: ScooterSettings,
  hotplate: HotplateSettings,
};

export function DevicesPage({ onOpenAutomation, onOpenSettings }: { onOpenAutomation: () => void; onOpenSettings: () => void }) {
  const automation = useAutomation();
  const { household, add, update, remove, copyFromProduction } = useHousehold();
  const [openSetups, setOpenSetups] = useState<LoadKind[]>([]);
  const config = automation.config;
  const status = automation.status;
  const devices = household.data?.devices;
  const busy = add.isPending || update.isPending || remove.isPending || copyFromProduction.isPending;
  const error = add.error ?? update.error ?? remove.error ?? copyFromProduction.error ?? household.error;
  const formProps = (config: AutomationConfig) => ({
    config,
    saving: automation.saveConfig.isPending,
    onSave: (next: AutomationConfig) => automation.saveConfig.mutate(next),
  });
  const setup = (kind: LoadKind): SetupState => ({
    open: openSetups.includes(kind),
    onOpenChange: (open) => setOpenSetups((current) => (open ? [...new Set([...current, kind])] : current.filter((entry) => entry !== kind))),
  });
  const find = (kind: LoadKind) => devices?.find((device) => device.spec.kind === DEVICE_KINDS[kind]);
  const missing = LOAD_ORDER.filter((kind) => !find(kind));
  const header = status && config ? spareSummary(status.loads, status.water, config) : "";

  const loadCard = (kind: LoadKind, config: AutomationConfig) => {
    const device = find(kind);
    if (!device) return null;
    const planned = switchedOn(config)[kind];
    const Setup = SETUP_FORMS[kind];
    const badge = !planned || !status
      ? undefined
      : kind === "geyser"
        ? geyserBadge(status.loads.geyser)
        : kind === "water"
          ? waterView(status.loads, status.water).badge
          : LOAD_PHASES[status.loads[kind].phase];
    return (
      <LoadCard
        key={kind}
        anchor={LOAD_SECTIONS[kind]}
        icon={LOAD_ICONS[kind]}
        name={LOAD_NAMES[kind]}
        badge={badge}
        controls={
          <DeviceControls device={device} busy={busy} onToggle={(enabled) => update.mutate({ ...device, enabled })} onRemove={() => remove.mutate(device.id)} />
        }
        setup={<Setup {...formProps(config)} {...setup(kind)} />}
      >
        {!planned ? (
          <p className="text-sm text-muted-foreground">Not planned: the app leaves it alone. Switch it on above to plan it.</p>
        ) : !status ? (
          automation.statusFailed ? (
            <p className="text-sm text-muted-foreground">Couldn't load its state. It will retry on its own.</p>
          ) : (
            <Skeleton className={kind === "geyser" ? "h-40 w-full" : "h-14 w-full"} />
          )
        ) : kind === "geyser" ? (
          <GeyserControls loads={status.loads} config={config} automation={automation} />
        ) : (
          <LoadControls kind={kind} loads={status.loads} water={status.water} config={config} automation={automation} />
        )}
      </LoadCard>
    );
  };

  return (
    <MacSide className="space-y-5">
      <div>
        <h1 className="text-xl font-bold tracking-tight sm:text-2xl">Devices</h1>
        <p className="text-sm text-muted-foreground">
          Switch loads, tell the app what's really on, and set them up. A load you remove or switch off is left alone.
        </p>
      </div>

      {error ? (
        <p className="flex items-center gap-1.5 text-sm text-destructive">
          <AlertCircle className="size-4 shrink-0" /> {String(error)}
        </p>
      ) : null}

      {!devices || !config ? (
        <div className="space-y-3">
          {LOAD_ORDER.map((kind) => (
            <Skeleton key={kind} className="h-40 w-full" />
          ))}
        </div>
      ) : (
        <>
          {household.data?.can_copy_from_production ? (
            <Card>
              <CardContent className="flex flex-wrap items-center justify-between gap-3 pt-4 sm:pt-5">
                <p className="text-sm">
                  This is the dev app, with no loads yet. Copy the devices from the installed Solar Hub? It only reads them.
                </p>
                <Button size="sm" onClick={() => copyFromProduction.mutate()} disabled={busy}>
                  <Copy /> Copy devices
                </Button>
              </CardContent>
            </Card>
          ) : null}

          <GoToAnchor id="devices.loads">
            <section className="space-y-3">
              <SectionTitle eyebrow="Loads" title="What's on, and what the app plans" />
              {header ? (
                <p className="text-xs tabular-nums text-muted-foreground">
                  {header} <InfoHint text="Spare is the sun power left after the house and the loads already on are covered." label="About spare sun" />
                </p>
              ) : null}
              {status && missing.length < LOAD_ORDER.length ? (
                <LoadsOverview
                  status={status}
                  asking={automation.checking}
                  onAsk={() => automation.checkNow.mutate()}
                  onOpenAutomation={onOpenAutomation}
                  onOpenSettings={onOpenSettings}
                />
              ) : null}
              {missing.length === LOAD_ORDER.length ? (
                <p className="text-sm text-muted-foreground">
                  Nothing is switched on yet. Add what you have, then fill in what it needs, like the geyser's ESP32 address or the
                  scooter's Bluetooth name.
                </p>
              ) : null}
              {LOAD_ORDER.map((kind) => loadCard(kind, config))}
              {status ? (
                <OtherLoadsCard
                  loads={status.loads}
                  onName={(name) => automation.loadName.mutate(name)}
                  pending={automation.loadName.isPending}
                  error={automation.loadName.error ? String(automation.loadName.error) : null}
                />
              ) : null}
              {missing.length > 0 ? (
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-sm text-muted-foreground">Add</span>
                  {missing.map((kind) => (
                    <Button key={kind} size="sm" variant="outline" disabled={busy} onClick={() => add.mutate({ kind: DEVICE_KINDS[kind], name: "" })}>
                      <Plus /> {kind === "water" ? "Water motor" : LOAD_NAMES[kind]}
                    </Button>
                  ))}
                </div>
              ) : null}
            </section>
          </GoToAnchor>

          <GoToAnchor id="devices.appliances">
            <AppliancesSettings
              devices={devices}
              busy={busy}
              nameHint="You can also name one above while it's on, and the app learns how long it runs."
              onAdd={(name, appliance) => add.mutateAsync({ kind: "appliance", name, appliance })}
              onSave={(device) => update.mutateAsync(device)}
              onRemove={(id) => remove.mutate(id)}
            />
          </GoToAnchor>

          <section className="space-y-3">
            <SectionTitle eyebrow="System" title="Inverter and battery" />
            <GoToAnchor id="devices.system">
              <SystemSettings {...formProps(config)} />
            </GoToAnchor>
          </section>
        </>
      )}
    </MacSide>
  );
}
