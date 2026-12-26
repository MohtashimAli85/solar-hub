import { useState } from "react";
import { Pencil, Plus } from "lucide-react";
import { SectionTitle } from "@/components/automation/shared";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader } from "@/components/ui/card";
import { Input, Label } from "@/components/ui/input";
import type { ApplianceSpec, HouseholdDevice } from "@/lib/types";
import { DeviceControls } from "./DeviceControls";

type Draft = { name: string; watts: string; minutes: string };

const EMPTY: Draft = { name: "", watts: "", minutes: "" };

function toSpec(draft: Draft): ApplianceSpec | string {
  const watts = Number(draft.watts);
  if (draft.name.trim() === "") return "Give it a name, like kettle or iron.";
  if (!Number.isFinite(watts) || watts < 10 || watts > 10_000) return "Power should be 10–10,000 W.";
  if (draft.minutes.trim() === "") return { watts, minutes: null };
  const minutes = Number(draft.minutes);
  if (!Number.isFinite(minutes) || minutes <= 0 || minutes > 600) return "Minutes should be 1–600, or empty.";
  return { watts, minutes };
}

function ApplianceFields({ idPrefix, draft, onChange }: { idPrefix: string; draft: Draft; onChange: (draft: Draft) => void }) {
  return (
    <div className="grid gap-3 sm:grid-cols-[2fr_1fr_1fr]">
      <div className="space-y-1.5">
        <Label htmlFor={`${idPrefix}-name`}>Name</Label>
        <Input
          id={`${idPrefix}-name`}
          value={draft.name}
          placeholder="Kettle"
          autoComplete="off"
          autoCorrect="off"
          spellCheck={false}
          onChange={(event) => onChange({ ...draft, name: event.target.value })}
        />
      </div>
      <div className="space-y-1.5">
        <Label htmlFor={`${idPrefix}-watts`}>Power (W)</Label>
        <Input
          id={`${idPrefix}-watts`}
          type="number"
          inputMode="numeric"
          autoComplete="off"
          value={draft.watts}
          placeholder="1500"
          onChange={(event) => onChange({ ...draft, watts: event.target.value })}
        />
      </div>
      <div className="space-y-1.5">
        <Label htmlFor={`${idPrefix}-minutes`}>Runs for (min)</Label>
        <Input
          id={`${idPrefix}-minutes`}
          type="number"
          inputMode="numeric"
          autoComplete="off"
          value={draft.minutes}
          placeholder="Optional"
          onChange={(event) => onChange({ ...draft, minutes: event.target.value })}
        />
      </div>
    </div>
  );
}

function ApplianceRow({
  device,
  busy,
  onSave,
  onRemove,
}: {
  device: HouseholdDevice & { spec: { kind: "appliance" } & ApplianceSpec };
  busy: boolean;
  onSave: (device: HouseholdDevice) => Promise<unknown>;
  onRemove: () => void;
}) {
  const [draft, setDraft] = useState<Draft | null>(null);
  const [problem, setProblem] = useState<string | null>(null);

  if (draft) {
    const save = async () => {
      const spec = toSpec(draft);
      if (typeof spec === "string") {
        setProblem(spec);
        return;
      }
      try {
        await onSave({ ...device, name: draft.name.trim(), spec: { kind: "appliance", ...spec } });
        setDraft(null);
        setProblem(null);
      } catch (error) {
        setProblem(String(error));
      }
    };
    return (
      <li className="space-y-3 py-3">
        <ApplianceFields idPrefix={`appliance-${device.id}`} draft={draft} onChange={setDraft} />
        {problem ? <p className="text-sm text-destructive">{problem}</p> : null}
        <div className="flex gap-2">
          <Button size="sm" onClick={() => void save()} disabled={busy}>
            Save
          </Button>
          <Button
            size="sm"
            variant="outline"
            onClick={() => {
              setDraft(null);
              setProblem(null);
            }}
          >
            Cancel
          </Button>
        </div>
      </li>
    );
  }

  return (
    <li className="flex items-center justify-between gap-3 py-2 text-sm">
      <span className="min-w-0">
        <span className="font-medium">{device.name}</span>{" "}
        <span className="tabular-nums text-muted-foreground">
          about {Math.round(device.spec.watts)} W
          {device.spec.minutes != null ? ` · runs about ${Math.round(device.spec.minutes)} min` : ""}
        </span>
      </span>
      <span className="flex items-center gap-1">
        <Button
          size="icon"
          variant="ghost"
          disabled={busy}
          aria-label={`Edit the ${device.name.toLowerCase()}`}
          onClick={() =>
            setDraft({
              name: device.name,
              watts: String(Math.round(device.spec.watts)),
              minutes: device.spec.minutes != null ? String(Math.round(device.spec.minutes)) : "",
            })
          }
        >
          <Pencil />
        </Button>
        <DeviceControls device={device} busy={busy} onRemove={onRemove} />
      </span>
    </li>
  );
}

export function AppliancesSettings({
  devices,
  busy,
  onAdd,
  onSave,
  onRemove,
  nameHint = "You can also name one from the dashboard while it's on, and the app learns how long it runs.",
}: {
  devices: HouseholdDevice[];
  busy: boolean;
  onAdd: (name: string, spec: ApplianceSpec) => Promise<unknown>;
  onSave: (device: HouseholdDevice) => Promise<unknown>;
  onRemove: (id: string) => void;
  nameHint?: string;
}) {
  const [draft, setDraft] = useState<Draft>(EMPTY);
  const [problem, setProblem] = useState<string | null>(null);
  const appliances = devices.filter(
    (device): device is HouseholdDevice & { spec: { kind: "appliance" } & ApplianceSpec } => device.spec.kind === "appliance",
  );

  const add = async () => {
    const spec = toSpec(draft);
    if (typeof spec === "string") {
      setProblem(spec);
      return;
    }
    try {
      await onAdd(draft.name.trim(), spec);
      setDraft(EMPTY);
      setProblem(null);
    } catch (error) {
      setProblem(String(error));
    }
  };

  return (
    <Card>
      <CardHeader>
        <SectionTitle eyebrow="Other appliances" title="Known by their size" />
      </CardHeader>
      <CardContent className="space-y-4">
        <p className="text-sm text-muted-foreground">
          Things the app doesn't plan, like a kettle or an iron. Knowing their size stops the app taking them for the geyser or
          hotplate. {nameHint}
        </p>
        {appliances.length > 0 ? (
          <ul className="divide-y divide-border">
            {appliances.map((device) => (
              <ApplianceRow key={device.id} device={device} busy={busy} onSave={onSave} onRemove={() => onRemove(device.id)} />
            ))}
          </ul>
        ) : null}
        <div className="space-y-3 rounded-lg border border-dashed border-border p-3">
          <ApplianceFields idPrefix="new-appliance" draft={draft} onChange={setDraft} />
          {problem ? <p className="text-sm text-destructive">{problem}</p> : null}
          <Button size="sm" variant="outline" onClick={() => void add()} disabled={busy}>
            <Plus /> Add appliance
          </Button>
        </div>
      </CardContent>
    </Card>
  );
}
