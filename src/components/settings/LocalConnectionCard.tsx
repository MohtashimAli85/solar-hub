import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Save } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input, Label } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { useCanEdit } from "@/hooks/useCanEdit";
import { getLocalStatus, saveLocalSettings } from "@/lib/tauri";

const KEY = ["local", "status"] as const;

export function LocalConnectionCard() {
  const canEdit = useCanEdit();
  const queryClient = useQueryClient();
  const status = useQuery({ queryKey: KEY, queryFn: getLocalStatus, refetchInterval: 3_000 });
  const [ip, setIp] = useState<string | null>(null);
  const [key, setKey] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const data = status.data;
  const ipValue = ip ?? data?.dongle_ip ?? "";

  const save = async (enabled: boolean) => {
    setBusy(true);
    setError(null);
    try {
      queryClient.setQueryData(KEY, await saveLocalSettings(enabled, ipValue.trim(), key ?? undefined));
      setIp(null);
      setKey(null);
    } catch (caught) {
      setError(String(caught));
    } finally {
      setBusy(false);
    }
  };

  const badge =
    data?.phase === "live" ? <Badge variant="success">Live</Badge>
    : data?.phase === "connecting" || data?.phase === "retrying" ? <Badge variant="warning">{data.phase === "connecting" ? "Connecting" : "Retrying"}</Badge>
    : <Badge variant="secondary">Off</Badge>;

  return (
    <Card>
      <CardHeader>
        <div className="flex items-center justify-between gap-3">
          <CardTitle>Live local connection</CardTitle>
          <div className="flex items-center gap-3">
            {badge}
            <Switch checked={data?.enabled ?? false} disabled={!canEdit || busy || !data} onCheckedChange={save} aria-label="Live local connection" />
          </div>
        </div>
        <CardDescription>
          Reads the inverter straight over your home network, every couple of seconds, instead of waiting for the 5-minute cloud update.
          The inverter's Wi-Fi module serves one connection, so the Solar Hub apps on your home network pick one device to connect to it and share the reading with the rest. Turn this on in every app; any number of devices can watch in real time. WatchPower keeps working, and Solar Hub falls back to it if the link drops.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        <div className="space-y-1.5">
          <Label htmlFor="dongle-ip">Inverter Wi-Fi module address</Label>
          <div className="flex gap-2">
            <Input id="dongle-ip" value={ipValue} placeholder="192.168.100.120 (leave empty to search)" disabled={!canEdit} onChange={(event) => setIp(event.target.value)} />
            <Button variant="outline" disabled={!canEdit || busy || ip === null && key === null} onClick={() => save(data?.enabled ?? false)}>
              <Save className="h-4 w-4" /> Save
            </Button>
          </div>
        </div>
        <div className="space-y-1.5">
          <Label htmlFor="share-key">Household key (optional)</Label>
          <Input id="share-key" type="password" autoComplete="off" value={key ?? ""} placeholder={data?.keyed ? "Set — type a new one to change, save empty to clear" : "Same on every device; stops strangers on your Wi-Fi faking readings"} disabled={!canEdit} onChange={(event) => setKey(event.target.value)} />
        </div>
        {data?.enabled && data.role !== "off" ? (
          <p className="text-xs text-muted-foreground">
            {data.role === "leader" ? "This device is connected to the inverter and sharing the reading with the others." : "Following the reading shared by another device on your network."}
          </p>
        ) : null}
        {data?.collector_pn ? <p className="text-xs text-muted-foreground">Connected to module {data.collector_pn}{data.found_ip ? ` at ${data.found_ip}` : ""}.</p> : null}
        {data?.error || error ? <p className="text-xs text-destructive">{error ?? data?.error}</p> : null}
      </CardContent>
    </Card>
  );
}
