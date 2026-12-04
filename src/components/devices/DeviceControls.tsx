import { useState } from "react";
import { Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import type { HouseholdDevice } from "@/lib/types";

export function DeviceControls({
  device,
  busy,
  onToggle,
  onRemove,
}: {
  device: HouseholdDevice;
  busy: boolean;
  onToggle?: (enabled: boolean) => void;
  onRemove: () => void;
}) {
  const [confirming, setConfirming] = useState(false);
  const label = device.name.toLowerCase();

  if (confirming) {
    return (
      <div role="alertdialog" aria-label={`Remove the ${label}?`} className="flex flex-wrap items-center justify-end gap-2 sm:shrink-0">
        <span className="text-sm">Remove?</span>
        <Button
          size="sm"
          variant="destructive"
          disabled={busy}
          onClick={() => {
            setConfirming(false);
            onRemove();
          }}
        >
          Remove
        </Button>
        <Button size="sm" variant="outline" onClick={() => setConfirming(false)}>
          Cancel
        </Button>
      </div>
    );
  }

  return (
    <div className="flex shrink-0 items-center gap-1">
      {onToggle ? (
        <Switch
          checked={device.enabled}
          disabled={busy}
          onCheckedChange={onToggle}
          aria-label={device.enabled ? `Stop planning the ${label}` : `Plan the ${label}`}
          title={device.enabled ? "Planned by the app" : "Off: the app leaves it alone"}
        />
      ) : null}
      <Button size="icon" variant="ghost" disabled={busy} aria-label={`Remove the ${label}`} onClick={() => setConfirming(true)}>
        <Trash2 />
      </Button>
    </div>
  );
}
