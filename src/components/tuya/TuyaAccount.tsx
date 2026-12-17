import { AlertCircle, CheckCircle2, Link2, Plus, Search, Trash2 } from "lucide-react";
import { useState } from "react";
import { SectionTitle } from "@/components/automation/shared";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { Input, Label, Select } from "@/components/ui/input";
import type { useTuya } from "@/hooks/useTuya";
import type { TuyaView } from "@/lib/types";

type Hook = ReturnType<typeof useTuya>;

export function TuyaAccountCard({ view, hook }: { view: TuyaView; hook: Hook }) {
  const [region, setRegion] = useState(view.region);
  const [accessId, setAccessId] = useState(view.access_id);
  const [secret, setSecret] = useState("");
  const [uid, setUid] = useState(view.uid);
  const { saveAccount, removeAccount, find } = hook;
  const ready = accessId.trim() !== "" && uid.trim() !== "" && (view.has_secret || secret.trim() !== "");
  const error = saveAccount.error ?? find.error ?? removeAccount.error;

  const save = () =>
    saveAccount.mutate({ region, accessId, accessSecret: secret.trim() === "" ? null : secret, uid }, { onSuccess: () => setSecret("") });
  const check = () => saveAccount.mutate({ region, accessId, accessSecret: secret.trim() === "" ? null : secret, uid }, {
    onSuccess: () => {
      setSecret("");
      find.mutate();
    },
  });

  return (
    <Card>
      <CardContent className="space-y-4 pt-4 sm:pt-5">
        <SectionTitle eyebrow="Tuya cloud" title="Link your Tuya / Smart Life account" />
        <p className="text-sm text-muted-foreground">
          Create a free cloud project at iot.tuya.com, then under <em>Devices → Link App Account</em> scan the QR code with the Tuya
          or Smart Life app. Copy the project's Access ID and Access Secret, and the linked account's UID, here. The data center
          must match the project (Pakistan accounts are usually on Central Europe).
        </p>
        <div className="grid gap-3 sm:grid-cols-2">
          <div className="space-y-1.5">
            <Label htmlFor="tuya-region">Data center</Label>
            <Select id="tuya-region" value={region} onChange={(event) => setRegion(event.target.value)}>
              {view.regions.map(({ key, label }) => (
                <option key={key} value={key}>
                  {label}
                </option>
              ))}
            </Select>
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="tuya-id">Access ID</Label>
            <Input id="tuya-id" value={accessId} onChange={(event) => setAccessId(event.target.value)} autoComplete="off" />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="tuya-secret">Access Secret</Label>
            <Input
              id="tuya-secret"
              type="password"
              value={secret}
              placeholder={view.has_secret ? "Saved in the keychain. Type to replace." : ""}
              onChange={(event) => setSecret(event.target.value)}
              autoComplete="off"
            />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="tuya-uid">Linked account UID</Label>
            <Input id="tuya-uid" value={uid} onChange={(event) => setUid(event.target.value)} autoComplete="off" />
          </div>
        </div>
        {error ? (
          <p className="flex items-center gap-1.5 text-sm text-destructive">
            <AlertCircle className="size-4 shrink-0" /> {String(error)}
          </p>
        ) : null}
        {find.isSuccess ? (
          <p className="flex items-center gap-1.5 text-sm text-success">
            <CheckCircle2 className="size-4 shrink-0" /> Connected. Found {find.data.length} device{find.data.length === 1 ? "" : "s"}.
          </p>
        ) : null}
        <div className="flex flex-wrap gap-2">
          <Button size="sm" onClick={check} disabled={!ready || saveAccount.isPending || find.isPending}>
            <Link2 /> Save and check connection
          </Button>
          <Button size="sm" variant="outline" onClick={save} disabled={!ready || saveAccount.isPending}>
            Save
          </Button>
          {view.has_secret ? (
            <Button size="sm" variant="ghost" onClick={() => removeAccount.mutate()} disabled={removeAccount.isPending}>
              <Trash2 /> Remove account
            </Button>
          ) : null}
        </div>
      </CardContent>
    </Card>
  );
}

export function AddTuyaDevice({ hook }: { hook: Hook }) {
  const { find, addDevice } = hook;
  const [watts, setWatts] = useState<Record<string, string>>({});
  const found = find.data?.filter((device) => !device.already_added);
  const error = find.error ?? addDevice.error;

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" variant="outline" onClick={() => find.mutate()} disabled={find.isPending}>
          <Search /> {find.isPending ? "Looking…" : "Find my Tuya devices"}
        </Button>
        {found && found.length === 0 ? <span className="text-sm text-muted-foreground">Nothing new to add.</span> : null}
      </div>
      {error ? (
        <p className="flex items-center gap-1.5 text-sm text-destructive">
          <AlertCircle className="size-4 shrink-0" /> {String(error)}
        </p>
      ) : null}
      {found?.map((device) => (
        <Card key={device.id}>
          <CardContent className="flex flex-wrap items-center gap-3 pt-4 sm:pt-5">
            <div className="min-w-0 flex-1">
              <p className="truncate text-sm font-medium">{device.name}</p>
              <p className="text-xs text-muted-foreground">
                {device.category || "device"} · {device.online ? "online" : "offline"}
              </p>
            </div>
            <Input
              className="w-28"
              inputMode="numeric"
              placeholder="Watts"
              aria-label={`Rated watts of ${device.name}`}
              value={watts[device.id] ?? ""}
              onChange={(event) => setWatts({ ...watts, [device.id]: event.target.value })}
            />
            <Button
              size="sm"
              disabled={addDevice.isPending}
              onClick={() => addDevice.mutate({ id: device.id, name: device.name, watts: Number(watts[device.id]) || null })}
            >
              <Plus /> Add
            </Button>
          </CardContent>
        </Card>
      ))}
    </div>
  );
}
