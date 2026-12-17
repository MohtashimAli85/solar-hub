import { useState } from "react";
import { Pencil, Plus } from "lucide-react";
import { SectionTitle } from "@/components/automation/shared";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader } from "@/components/ui/card";
import { Input, Label } from "@/components/ui/input";
import type { HouseholdDevice, LoadKind, WatchLoad } from "@/lib/types";
import { WATCH_LOAD_DEFAULTS, WATCH_LOAD_KINDS, WATCH_LOAD_NAMES } from "@/lib/watchLoads";
import { DeviceControls } from "./DeviceControls";

type Draft = { watts: string; minutes: string };

function toDraft(load: Pick<WatchLoad, "watts" | "minutes">): Draft {
  return { watts: String(Math.round(load.watts)), minutes: String(Math.round(load.minutes)) };
}

function toLoad(kind: LoadKind, enabled: boolean, draft: Draft): WatchLoad | string {
  const watts = Number(draft.watts);
  const minutes = Number(draft.minutes);
  if (draft.watts.trim() === "" || !Number.isFinite(watts) || watts < 10 || watts > 10_000) return "Power should be 10–10,000 W.";
  if (draft.minutes.trim() === "" || !Number.isFinite(minutes) || minutes < 5 || minutes > 600) return "Run time should be 5–600 minutes.";
  return { kind, watts, minutes, enabled };
}

function LoadFields({ idPrefix, draft, onChange }: { idPrefix: string; draft: Draft; onChange: (draft: Draft) => void }) {
  return (
    <div className="grid gap-3 sm:grid-cols-2">
      <div className="space-y-1.5">
        <Label htmlFor={`${idPrefix}-watts`}>Power (W)</Label>
        <Input
          id={`${idPrefix}-watts`}
          type="number"
          inputMode="numeric"
          autoComplete="off"
          value={draft.watts}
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
          onChange={(event) => onChange({ ...draft, minutes: event.target.value })}
        />
      </div>
    </div>
  );
}

function LoadEditor({
  kind,
  enabled,
  initial,
  submit,
  busy,
  onSave,
  onCancel,
}: {
  kind: LoadKind;
  enabled: boolean;
  initial: Draft;
  submit: string;
  busy: boolean;
  onSave: (load: WatchLoad) => Promise<unknown>;
  onCancel: () => void;
}) {
  const [draft, setDraft] = useState<Draft>(initial);
  const [problem, setProblem] = useState<string | null>(null);

  const save = async () => {
    const load = toLoad(kind, enabled, draft);
    if (typeof load === "string") {
      setProblem(load);
      return;
    }
    try {
      await onSave(load);
    } catch (error) {
      setProblem(String(error));
    }
  };

  return (
    <div className="space-y-3">
      <LoadFields idPrefix={`watch-load-${kind}`} draft={draft} onChange={setDraft} />
      {problem ? <p className="text-sm text-destructive">{problem}</p> : null}
      <div className="flex gap-2">
        <Button size="sm" onClick={() => void save()} disabled={busy}>
          {submit}
        </Button>
        <Button size="sm" variant="outline" onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </div>
  );
}

function LoadRow({
  load,
  busy,
  onSave,
  onRemove,
}: {
  load: WatchLoad;
  busy: boolean;
  onSave: (load: WatchLoad) => Promise<unknown>;
  onRemove: () => void;
}) {
  const [editing, setEditing] = useState(false);
  const name = WATCH_LOAD_NAMES[load.kind];
  const device: HouseholdDevice = {
    id: load.kind,
    name,
    enabled: load.enabled,
    spec: { kind: "appliance", watts: load.watts, minutes: load.minutes },
  };

  if (editing) {
    return (
      <li className="space-y-3 py-3">
        <p className="text-sm font-medium">{name}</p>
        <LoadEditor
          kind={load.kind}
          enabled={load.enabled}
          initial={toDraft(load)}
          submit="Save"
          busy={busy}
          onSave={async (next) => {
            await onSave(next);
            setEditing(false);
          }}
          onCancel={() => setEditing(false)}
        />
      </li>
    );
  }

  return (
    <li className="flex items-center justify-between gap-3 py-2 text-sm">
      <span className="min-w-0">
        <span className="font-medium">{name}</span>{" "}
        <span className="tabular-nums text-muted-foreground">
          {Math.round(load.watts)} W · about {Math.round(load.minutes)} min
          {load.enabled ? "" : " · off"}
        </span>
      </span>
      <span className="flex shrink-0 items-center gap-1">
        <Button size="icon" variant="ghost" disabled={busy} aria-label={`Edit the ${name.toLowerCase()}`} onClick={() => setEditing(true)}>
          <Pencil />
        </Button>
        <DeviceControls device={device} busy={busy} onToggle={(enabled) => void onSave({ ...load, enabled })} onRemove={onRemove} />
      </span>
    </li>
  );
}

export function WatchPowerLoadsSettings({
  loads,
  busy,
  onSave,
  onRemove,
}: {
  loads: WatchLoad[];
  busy: boolean;
  onSave: (load: WatchLoad) => Promise<unknown>;
  onRemove: (kind: LoadKind) => void;
}) {
  const [adding, setAdding] = useState<LoadKind | null>(null);
  const missing = WATCH_LOAD_KINDS.filter((kind) => !loads.some((load) => load.kind === kind));

  return (
    <Card>
      <CardHeader>
        <SectionTitle eyebrow="Solar loads" title="Run on the spare sun" />
      </CardHeader>
      <CardContent className="space-y-4">
        <p className="text-sm text-muted-foreground">
          Add what you run by hand. The dashboard says when the sun has enough to spare for each, and reminds you. Solar Hub
          only advises: it never switches anything on this inverter.
        </p>
        {loads.length > 0 ? (
          <ul className="divide-y divide-border">
            {loads.map((load) => (
              <LoadRow key={load.kind} load={load} busy={busy} onSave={onSave} onRemove={() => onRemove(load.kind)} />
            ))}
          </ul>
        ) : null}
        {adding ? (
          <div className="space-y-3 rounded-lg border border-dashed border-border p-3">
            <p className="text-sm font-medium">{WATCH_LOAD_NAMES[adding]}</p>
            <LoadEditor
              key={adding}
              kind={adding}
              enabled
              initial={toDraft(WATCH_LOAD_DEFAULTS[adding])}
              submit="Add"
              busy={busy}
              onSave={async (load) => {
                await onSave(load);
                setAdding(null);
              }}
              onCancel={() => setAdding(null)}
            />
          </div>
        ) : missing.length > 0 ? (
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-sm text-muted-foreground">Add</span>
            {missing.map((kind) => (
              <Button key={kind} size="sm" variant="outline" disabled={busy} onClick={() => setAdding(kind)}>
                <Plus /> {WATCH_LOAD_NAMES[kind]}
              </Button>
            ))}
          </div>
        ) : null}
      </CardContent>
    </Card>
  );
}
