import { AlertCircle } from "lucide-react";
import { Skeleton } from "@/components/automation/shared";
import { AppliancesSettings } from "@/components/devices/AppliancesSettings";
import { Card, CardContent } from "@/components/ui/card";
import { useCanEdit } from "@/hooks/useCanEdit";
import { useWatchpowerAppliances } from "@/hooks/useSources";

export function WatchPowerDevicesPage() {
  const canEdit = useCanEdit();
  const { appliances, add, update, remove } = useWatchpowerAppliances();
  const devices = appliances.data?.devices;
  const busy = add.isPending || update.isPending || remove.isPending;
  const error = add.error ?? update.error ?? remove.error ?? appliances.error;

  return (
    <div className="space-y-5">
      <div>
        <h1 className="text-xl font-bold tracking-tight sm:text-2xl">Devices</h1>
        <p className="text-sm text-muted-foreground">
          The appliances in your house. The dashboard uses them to say what can run on the spare sun.
        </p>
      </div>

      {error ? (
        <p className="flex items-center gap-1.5 text-sm text-destructive">
          <AlertCircle className="size-4 shrink-0" /> {String(error)}
        </p>
      ) : null}

      {!devices ? (
        <Skeleton className="h-48 w-full" />
      ) : canEdit ? (
        <AppliancesSettings
          devices={devices}
          busy={busy}
          onAdd={(name, appliance) => add.mutateAsync({ name, appliance })}
          onSave={(device) => update.mutateAsync(device)}
          onRemove={(id) => remove.mutate(id)}
        />
      ) : (
        <Card>
          <CardContent className="space-y-3 pt-4 sm:pt-5">
            <p className="text-sm text-muted-foreground">Add or change appliances in the desktop app.</p>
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
