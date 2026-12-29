import { useEffect, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input, Label } from "@/components/ui/input";
import { getWhatsAppConfig, saveWhatsAppConfig, sendTestWhatsApp, type WhatsAppBridgeConfig } from "@/lib/tauri";

export function WhatsAppCard() {
  const [config, setConfig] = useState<WhatsAppBridgeConfig>({ url: "", token: "" });
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    getWhatsAppConfig().then(setConfig).catch(() => {});
  }, []);

  const save = async (test: boolean) => {
    setBusy(true);
    try {
      await saveWhatsAppConfig(config);
      if (test) await sendTestWhatsApp();
      toast.success(test ? "Test message sent to the group" : "Saved");
    } catch (error) {
      toast.error(String(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle>WhatsApp group alerts</CardTitle>
        <CardDescription>
          Posts the same alerts (grid off/back, low battery, faults...) to a WhatsApp group through the whatsapp-bridge
          program running on your own phone (Termux) or computer. Paste the access token it printed on first start.
          Leave the token empty to turn off.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <div className="grid gap-3 sm:grid-cols-2">
          <div className="space-y-1.5">
            <Label htmlFor="wa-url">Bridge address</Label>
            <Input
              id="wa-url"
              placeholder="http://127.0.0.1:8787"
              value={config.url}
              onChange={(event) => setConfig({ ...config, url: event.target.value })}
            />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="wa-token">Access token</Label>
            <Input
              id="wa-token"
              type="password"
              autoComplete="off"
              autoCapitalize="off"
              spellCheck={false}
              placeholder="paste token"
              value={config.token}
              onChange={(event) => setConfig({ ...config, token: event.target.value })}
            />
          </div>
        </div>
        <div className="flex gap-2">
          <Button disabled={busy} onClick={() => save(false)}>
            Save
          </Button>
          <Button variant="outline" disabled={busy} onClick={() => save(true)}>
            Save &amp; send test
          </Button>
        </div>
      </CardContent>
    </Card>
  );
}
