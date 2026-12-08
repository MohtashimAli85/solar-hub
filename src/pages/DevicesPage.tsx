import { AlertCircle, Copy, Plus } from "lucide-react";
import type { ReactNode } from "react";
import { SectionTitle } from "@/components/automation/shared";
import { GoToAnchor } from "@/components/layout/GoToAnchor";
import { Skeleton } from "@/components/ui/skeleton";
import { GeyserSettings, HotplateSettings, ScooterSettings, type SettingsProps } from "@/components/automation/LoadsSettings";
import { WaterTankSettings } from "@/components/automation/WaterTankSettings";
import { AppliancesSettings } from "@/components/devices/AppliancesSettings";
import { DeviceControls } from "@/components/devices/DeviceControls";
import { SystemSettings } from "@/components/devices/SystemSettings";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { useAutomation } from "@/hooks/useAutomation";
import { useHousehold } from "@/hooks/useHousehold";
import type { DeviceKind, HouseholdDevice } from "@/lib/types";

type LoadKind = Extract<DeviceKind, "geyser" | "water_motor" | "scooter" | "hotplate">;

const LOADS: { kind: LoadKind; label: string; anchor: string; form: (props: SettingsProps) => ReactNode }[] = [
  { kind: "geyser", label: "Geyser", anchor: "devices.geyser", form: (props) => <GeyserSettings {...props} /> },
  { kind: "water_motor", label: "Water motor", anchor: "devices.water-motor", form: (props) => <WaterTankSettings {...props} /> },
  { kind: "scooter", label: "Scooter", anchor: "devices.scooter", form: (props) => <ScooterSettings {...props} /> },
  { kind: "hotplate", label: "Hotplate", anchor: "devices.hotplate", form: (props) => <HotplateSettings {...props} /> },
];

export function DevicesPage() {
  const automation = useAutomation();
  const { household, add, update, remove, copyFromProduction } = useHousehold();
  const config = automation.config;
  const devices = household.data?.devices;
  const busy = add.isPending || update.isPending || remove.isPending || copyFromProduction.isPending;
  const error = add.error ?? update.error ?? remove.error ?? copyFromProduction.error ?? household.error;
  const formProps = (config: NonNullable<typeof automation.config>) => ({
    config,
    saving: automation.saveConfig.isPending,
    onSave: (next: typeof config) => automation.saveConfig.mutate(next),
  });
  const find = (kind: DeviceKind) => devices?.find((device) => device.spec.kind === kind);
  const missing = LOADS.filter(({ kind }) => !find(kind));

  const controls = (device: HouseholdDevice) => (
    <DeviceControls
      device={device}
      busy={busy}
      onToggle={(enabled) => update.mutate({ ...device, enabled })}
      onRemove={() => remove.mutate(device.id)}
    />
  );

  return (
    <div className="space-y-5">
      <div>
        <h1 className="text-xl font-bold tracking-tight sm:text-2xl">Devices</h1>
        <p className="text-sm text-muted-foreground">
          Everything in the house the app knows about. The automation plans with these; a load you remove or switch off is left
          alone.
        </p>
      </div>

      {error ? (
        <p className="flex items-center gap-1.5 text-sm text-destructive">
          <AlertCircle className="size-4 shrink-0" /> {String(error)}
        </p>
      ) : null}

      {!devices || !config ? (
        <Skeleton className="h-48 w-full" />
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

          <section className="space-y-3">
            <SectionTitle eyebrow="System" title="Inverter and battery" />
            <GoToAnchor id="devices.system">
              <SystemSettings {...formProps(config)} />
            </GoToAnchor>
          </section>

          <section className="space-y-3">
            <SectionTitle eyebrow="Loads" title="What the app plans on the sun" />
            {missing.length === LOADS.length ? (
              <p className="text-sm text-muted-foreground">
                Nothing is switched on yet. Add what you have, then fill in what it needs, like the geyser's ESP32 address or the
                scooter's Bluetooth name.
              </p>
            ) : null}
            {LOADS.map(({ kind, anchor, form }) => {
              const device = find(kind);
              return device ? (
                <GoToAnchor key={kind} id={anchor}>
                  {form({ ...formProps(config), actions: controls(device) })}
                </GoToAnchor>
              ) : null;
            })}
            {missing.length > 0 ? (
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-sm text-muted-foreground">Add</span>
                {missing.map(({ kind, label }) => (
                  <Button key={kind} size="sm" variant="outline" disabled={busy} onClick={() => add.mutate({ kind, name: "" })}>
                    <Plus /> {label}
                  </Button>
                ))}
              </div>
            ) : null}
          </section>

          <GoToAnchor id="devices.appliances">
            <AppliancesSettings
              devices={devices}
              busy={busy}
              onAdd={(name, appliance) => add.mutateAsync({ kind: "appliance", name, appliance })}
              onSave={(device) => update.mutateAsync(device)}
              onRemove={(id) => remove.mutate(id)}
            />
          </GoToAnchor>
        </>
      )}
    </div>
  );
}
