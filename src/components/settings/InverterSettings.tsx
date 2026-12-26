import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ConfirmRemove } from "@/components/settings/ConfirmRemove";
import { MeterEntries } from "@/components/settings/MeterEntries";
import { MeterSettingsCard } from "@/components/settings/MeterSettings";
import { SettingsCard, SettingsGroup } from "@/components/settings/SettingsCard";
import { Field, FormFooter } from "@/components/settings/SettingsForms";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { useActiveDevice } from "@/hooks/useActiveDevice";
import { useCanEdit } from "@/hooks/useCanEdit";
import { useGoTo } from "@/hooks/useGoTo";
import { SOURCES_KEY, useSaveWatchpowerPanelWatts, useSources, useWatchpowerOutlook } from "@/hooks/useSources";
import { hideWatchpowerDevice } from "@/lib/tauri";

const HOME_INVERTER_NAME = "Home inverter";

export function useHomeInverterName() {
  const sources = useSources();
  return sources.data?.find((source) => source.kind === "solar_of_things")?.devices[0]?.name ?? HOME_INVERTER_NAME;
}

export function ThisInverterSection() {
  const active = useActiveDevice();
  const homeName = useHomeInverterName();
  const watchpower = active.source === "watchpower";
  const name = watchpower ? active.name : homeName;

  return (
    <SettingsGroup
      eyebrow="Selected inverter"
      title={`This inverter: ${name}`}
      aside={<Badge variant="secondary">{watchpower ? "WatchPower" : "Solar of Things"}</Badge>}
      description={`These settings belong to ${name} only. Pick another inverter from Device to see theirs.`}
    >
      {watchpower ? <PanelSizeCard key={active.id} sn={active.id} /> : <HomePanelSizeCard />}
      <MeterSettingsCard entries={watchpower ? undefined : <MeterEntries />} />
      {watchpower ? <RemoveInverterCard key={active.id} sn={active.id} name={name} /> : null}
    </SettingsGroup>
  );
}

function HomePanelSizeCard() {
  const goTo = useGoTo();
  return (
    <SettingsCard
      anchor="settings.panel-size"
      title="Panel size"
      description="The size of the solar panels is kept with what the system can do, on the Devices page."
    >
      <Button variant="outline" onClick={() => void goTo({ tab: "devices", section: "devices.system" })}>
        Open panel size
      </Button>
    </SettingsCard>
  );
}

function PanelSizeCard({ sn }: { sn: string }) {
  const canEdit = useCanEdit();
  const outlook = useWatchpowerOutlook(sn);
  const save = useSaveWatchpowerPanelWatts(sn);
  const [draft, setDraft] = useState<string | null>(null);
  const saved = outlook.data?.panel_watts ?? null;
  const text = draft ?? (saved != null ? String(saved) : "");
  const watts = Number(text);
  const valid = text.trim() !== "" && Number.isFinite(watts) && watts > 0 && watts <= 100_000;

  return (
    <SettingsCard
      anchor="settings.panel-size"
      title="Panel size"
      description="The total size of the solar panels, to show how much sun to expect."
    >
      {outlook.data ? (
        <form
          className="space-y-5"
          onSubmit={(event) => {
            event.preventDefault();
            if (!valid) return;
            save.mutate(Math.round(watts), { onSuccess: () => setDraft(null) });
          }}
        >
          <fieldset disabled={!canEdit || save.isPending} className="max-w-xs disabled:opacity-70">
            <Field id="panel-watts" label="Solar panels (W)" help="The total of all panels, e.g. 10 × 550 W = 5500 W.">
              <Input
                id="panel-watts"
                type="number"
                inputMode="numeric"
                min={1}
                max={100000}
                placeholder="5500"
                value={text}
                onChange={(event) => setDraft(event.target.value)}
              />
            </Field>
          </fieldset>
          <FormFooter
            busy={save.isPending}
            label="Save"
            disabled={!valid || draft === null}
            message={save.isSuccess && draft === null ? "Saved." : null}
            error={save.error ? String(save.error) : null}
          />
        </form>
      ) : (
        <Skeleton className="h-24 w-full" />
      )}
    </SettingsCard>
  );
}

function RemoveInverterCard({ sn, name }: { sn: string; name: string }) {
  const canEdit = useCanEdit();
  const queryClient = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (!canEdit) return null;

  const remove = async () => {
    setBusy(true);
    setError(null);
    try {
      await hideWatchpowerDevice(sn);
      await queryClient.invalidateQueries({ queryKey: SOURCES_KEY });
      await queryClient.invalidateQueries({ queryKey: ["watchpower"] });
    } catch (caught) {
      setError(String(caught));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SettingsCard
      anchor="settings.remove-inverter"
      title="Remove this inverter"
      description="It leaves Device and stops being recorded here. It stays on your WatchPower account."
    >
      <div className="space-y-2">
        <ConfirmRemove
          label="Remove inverter"
          busy={busy}
          onConfirm={() => void remove()}
          question={`Remove ${name} from Solar Hub? It disappears from Device and stops being recorded here. It stays on your WatchPower account, and you can show it again from the WatchPower card under Whole app.`}
        />
        {error ? <p className="text-sm break-words text-destructive">{error}</p> : null}
      </div>
    </SettingsCard>
  );
}
