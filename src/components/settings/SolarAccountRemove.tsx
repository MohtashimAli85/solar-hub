import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { HOME_DEVICE, setActiveDevice } from "@/hooks/useActiveDevice";
import { APP_SETTINGS_KEY } from "@/hooks/useAppSettings";
import { useCanEdit } from "@/hooks/useCanEdit";
import { SOURCES_KEY, useSources } from "@/hooks/useSources";
import { removeSolarAccount } from "@/lib/tauri";
import { isDesktop } from "@/lib/transport";
import { ConfirmRemove } from "./ConfirmRemove";

export function SolarAccountRemove() {
  const canEdit = useCanEdit();
  const queryClient = useQueryClient();
  const sources = useSources();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const solar = sources.data?.find((source) => source.kind === "solar_of_things");
  const first = sources.data?.find((source) => source.kind === "watchpower")?.devices[0];
  if (!canEdit || !solar?.configured) return null;

  const remove = async () => {
    setBusy(true);
    setError(null);
    try {
      queryClient.setQueryData(APP_SETTINGS_KEY, await removeSolarAccount());
      setActiveDevice(first ? { source: "watchpower", id: first.id, name: first.name } : HOME_DEVICE);
      await queryClient.invalidateQueries({ queryKey: SOURCES_KEY });
      await queryClient.invalidateQueries({ queryKey: ["watchpower"] });
    } catch (caught) {
      setError(String(caught));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="mt-4 space-y-2">
      <ConfirmRemove
        label="Remove account"
        busy={busy}
        onConfirm={() => void remove()}
        question={`Remove the Solar of Things login? Solar Hub forgets the user ID, station, device and password.${
          isDesktop ? " The automation stops until you add it again." : ""
        } Past records stay. Location, time zone and AI providers are kept.`}
      />
      {error ? <p className="text-sm break-words text-destructive">{error}</p> : null}
    </div>
  );
}
