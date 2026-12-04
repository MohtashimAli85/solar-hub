import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Save, Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input, Label } from "@/components/ui/input";
import { HOME_DEVICE, setActiveDevice } from "@/hooks/useActiveDevice";
import { useCanEdit } from "@/hooks/useCanEdit";
import { SOURCES_KEY, useSources } from "@/hooks/useSources";
import { findWatchpowerDevices, getWatchpowerAccount, hideWatchpowerDevice, removeWatchpowerAccount, saveWatchpowerAccount, showWatchpowerDevice } from "@/lib/tauri";
import type { WatchPowerDevice } from "@/lib/types";
import { ConfirmRemove } from "./ConfirmRemove";

const ACCOUNT_KEY = ["watchpower", "account"] as const;

export function WatchPowerAccountCard() {
  const canEdit = useCanEdit();
  const queryClient = useQueryClient();
  const account = useQuery({ queryKey: ACCOUNT_KEY, queryFn: getWatchpowerAccount });
  const [user, setUser] = useState<string | null>(null);
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [devices, setDevices] = useState<WatchPowerDevice[] | null>(null);

  const sources = useSources();
  const watchpower = sources.data?.find((source) => source.kind === "watchpower");
  const shown = watchpower?.devices ?? [];
  const hidden = watchpower?.hidden_devices ?? [];
  const userValue = user ?? account.data?.user ?? "";
  const hasPassword = account.data?.has_password ?? false;

  const run = async (task: () => Promise<void>) => {
    setBusy(true);
    setMessage(null);
    setError(null);
    try {
      await task();
    } catch (caught) {
      setError(String(caught));
    } finally {
      setBusy(false);
    }
  };

  const refreshSources = async () => {
    queryClient.setQueryData(ACCOUNT_KEY, await getWatchpowerAccount());
    await queryClient.invalidateQueries({ queryKey: SOURCES_KEY });
    await queryClient.invalidateQueries({ queryKey: ["watchpower"] });
  };

  const check = () =>
    run(async () => {
      const found = await findWatchpowerDevices(userValue, password || null);
      setDevices(found);
      setMessage(found.length === 0 ? "Login works, but the account has no inverters." : null);
    });

  const save = () =>
    run(async () => {
      await saveWatchpowerAccount(userValue, password || null);
      setPassword("");
      await refreshSources();
      setMessage("Saved. Pick a WatchPower inverter from Device at the top of the page.");
    });

  const remove = () =>
    run(async () => {
      await removeWatchpowerAccount();
      setUser(null);
      setPassword("");
      setDevices(null);
      setActiveDevice(HOME_DEVICE);
      await refreshSources();
      setMessage("WatchPower account removed.");
    });

  const hide = (sn: string) =>
    run(async () => {
      await hideWatchpowerDevice(sn);
      await refreshSources();
    });

  const showAgain = (sn: string) =>
    run(async () => {
      await showWatchpowerDevice(sn);
      await refreshSources();
    });

  return (
    <Card>
      <CardHeader>
        <CardTitle>WatchPower</CardTitle>
        <CardDescription>
          Read-only. Its inverters get their own dashboard, picked from Device at the top of the page. Solar Hub never
          changes a WatchPower setting, and the automation keeps running on Solar of Things. The password is kept in the
          computer's password store, never in a file.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <fieldset disabled={!canEdit || busy} className="grid gap-4 disabled:opacity-70 sm:grid-cols-2">
          <div className="space-y-1.5">
            <Label>Username</Label>
            <Input value={userValue} onChange={(event) => setUser(event.target.value)} />
          </div>
          <div className="space-y-1.5">
            <Label>Password</Label>
            <Input
              type="password"
              placeholder={hasPassword ? "Saved — leave blank to keep" : "Same as in the WatchPower app"}
              value={password}
              onChange={(event) => setPassword(event.target.value)}
            />
          </div>
        </fieldset>
        {canEdit ? (
          <div className="flex flex-wrap gap-2">
            <Button onClick={save} disabled={busy || !userValue}>
              <Save /> Save
            </Button>
            <Button variant="outline" onClick={check} disabled={busy || !userValue || (!password && !hasPassword)}>
              <Search /> Check login
            </Button>
            {account.data?.user ? (
              <ConfirmRemove
                label="Remove account"
                busy={busy}
                onConfirm={remove}
                question="Remove the WatchPower account? Solar Hub forgets the username, password, panel sizes and hidden inverters. Recorded history and unit records stay on this device. Nothing changes in WatchPower itself."
              />
            ) : null}
          </div>
        ) : (
          <p className="text-sm text-muted-foreground">This can only be changed in the desktop app.</p>
        )}
        {devices && devices.length > 0 ? (
          <ul className="space-y-1 text-sm">
            {devices.map((device) => (
              <li key={`${device.pn}-${device.sn}`} className="flex flex-wrap justify-between gap-2 rounded-md bg-muted px-3 py-2">
                <span className="font-medium">{device.alias || device.sn}</span>
                <span className="text-muted-foreground tabular-nums">
                  {device.status_name} · serial {device.sn}
                </span>
              </li>
            ))}
          </ul>
        ) : null}
        {canEdit && shown.length > 0 ? (
          <ul className="space-y-1 text-sm">
            {shown.map((device) => (
              <li key={device.id} className="flex flex-wrap items-center justify-between gap-2 rounded-md bg-muted px-3 py-2">
                <span className="font-medium">{device.name}</span>
                <ConfirmRemove
                  label="Remove"
                  size="sm"
                  busy={busy}
                  onConfirm={() => hide(device.id)}
                  question={`Remove ${device.name} from Solar Hub? It disappears from Device and stops being recorded here. It stays on your WatchPower account, and you can show it again from this card.`}
                />
              </li>
            ))}
          </ul>
        ) : null}
        {canEdit && hidden.length > 0 ? (
          <ul className="space-y-1 text-sm">
            {hidden.map((device) => (
              <li key={device.id} className="flex flex-wrap items-center justify-between gap-2 rounded-md bg-muted px-3 py-2">
                <span>
                  <span className="text-muted-foreground">Hidden inverter: </span>
                  <span className="font-medium">{device.name}</span>
                </span>
                <Button variant="outline" size="sm" onClick={() => showAgain(device.id)} disabled={busy}>
                  Show again
                </Button>
              </li>
            ))}
          </ul>
        ) : null}
        {message ? <p className="text-sm text-muted-foreground">{message}</p> : null}
        {error ? <p className="text-sm break-words text-destructive">{error}</p> : null}
      </CardContent>
    </Card>
  );
}
