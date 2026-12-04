import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Save, Search, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input, Label } from "@/components/ui/input";
import { HOME_DEVICE, setActiveDevice } from "@/hooks/useActiveDevice";
import { useCanEdit } from "@/hooks/useCanEdit";
import { SOURCES_KEY } from "@/hooks/useSources";
import { findWatchpowerDevices, getWatchpowerAccount, saveWatchpowerAccount } from "@/lib/tauri";
import type { WatchPowerDevice } from "@/lib/types";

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
      await saveWatchpowerAccount("", "");
      setUser(null);
      setPassword("");
      setDevices(null);
      setActiveDevice(HOME_DEVICE);
      await refreshSources();
      setMessage("WatchPower login removed.");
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
              <Button variant="ghost" onClick={remove} disabled={busy}>
                <Trash2 /> Remove
              </Button>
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
        {message ? <p className="text-sm text-muted-foreground">{message}</p> : null}
        {error ? <p className="text-sm break-words text-destructive">{error}</p> : null}
      </CardContent>
    </Card>
  );
}
