import { AlertCircle } from "lucide-react";
import { Skeleton } from "@/components/ui/skeleton";
import { AppliancesSettings } from "@/components/devices/AppliancesSettings";
import { Card, CardContent } from "@/components/ui/card";
import { WatchPowerLoadsSettings } from "@/components/devices/WatchPowerLoadsSettings";
import { useActiveDevice } from "@/hooks/useActiveDevice";
import { useCanEdit } from "@/hooks/useCanEdit";
import { useWatchpowerAppliances, useWatchpowerLoads } from "@/hooks/useSources";
import { WATCH_LOAD_NAMES } from "@/lib/watchLoads";

export function WatchPowerDevicesPage() {
  const canEdit = useCanEdit();
  const active = useActiveDevice();
  const sn = active.source === "watchpower" ? active.id : "";
  const { appliances, add, update, remove } = useWatchpowerAppliances();
  const watchLoads = useWatchpowerLoads(sn);
  const devices = appliances.data?.devices;
  const loads = watchLoads.loads.data;
  const busy = add.isPending || update.isPending || remove.isPending || watchLoads.save.isPending || watchLoads.remove.isPending;
  const error =
    add.error ?? update.error ?? remove.error ?? appliances.error ?? watchLoads.save.error ?? watchLoads.remove.error ?? watchLoads.loads.error;

  return (
    <div className="space-y-5">
      <div>
        <h1 className="text-xl font-bold tracking-tight sm:text-2xl">Devices</h1>
        <p className="text-sm text-muted-foreground">
          What you run on this inverter. The dashboard uses it to say when the spare sun can carry each load.
        </p>
      </div>

      {error ? (
        <p className="flex items-center gap-1.5 text-sm text-destructive">
          <AlertCircle className="size-4 shrink-0" /> {String(error)}
        </p>
      ) : null}

      {!devices || !loads ? (
        <Skeleton className="h-48 w-full" />
      ) : canEdit ? (
        <>
          <WatchPowerLoadsSettings
            loads={loads}
            busy={busy}
            onSave={(load) => watchLoads.save.mutateAsync(load)}
            onRemove={(kind) => watchLoads.remove.mutate(kind)}
          />
          <AppliancesSettings
            devices={devices}
            busy={busy}
            onAdd={(name, appliance) => add.mutateAsync({ name, appliance })}
            onSave={(device) => update.mutateAsync(device)}
            onRemove={(id) => remove.mutate(id)}
          />
        </>
      ) : (
        <Card>
          <CardContent className="space-y-3 pt-4 sm:pt-5">
            <p className="text-sm text-muted-foreground">Add or change loads and appliances in the desktop app.</p>
            {loads.length > 0 ? (
              <ul className="divide-y divide-border">
                {loads.map((load) => (
                  <li key={load.kind} className="py-2 text-sm">
                    <span className="font-medium">{WATCH_LOAD_NAMES[load.kind]}</span>{" "}
                    <span className="tabular-nums text-muted-foreground">
                      {Math.round(load.watts)} W · about {Math.round(load.minutes)} min
                    </span>
                  </li>
                ))}
              </ul>
            ) : null}
            {devices.length > 0 ? (
              <ul className="divide-y divide-border">
                {devices.map((device) => (
                  <li key={device.id} className="py-2 text-sm">
                    <span className="font-medium">{device.name}</span>{" "}
                    {device.spec.kind === "appliance" ? (
                      <span className="tabular-nums text-muted-foreground">about {Math.round(device.spec.watts)} W</span>
                    ) : null}
                  </li>
                ))}
              </ul>
            ) : null}
          </CardContent>
        </Card>
      )}
    </div>
  );
}
