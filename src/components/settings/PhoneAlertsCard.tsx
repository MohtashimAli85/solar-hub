import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Switch } from "@/components/ui/switch";
import { useLink } from "@/hooks/useLink";
import { getAutomationConfig } from "@/lib/tauri";

interface AlertsBridge {
  isOn(): boolean;
  setOn(on: boolean): void;
  canDrawOverlays(): boolean;
  requestOverlayPermission(): void;
}

const bridge = (window as unknown as { SolarHubAlerts?: AlertsBridge }).SolarHubAlerts;

export const phoneAlertsAvailable = bridge !== undefined;

export function PhoneAlertsCard() {
  const [on, setOn] = useState(() => bridge?.isOn() ?? false);
  const [canOverlay, setCanOverlay] = useState(() => bridge?.canDrawOverlays?.() ?? true);
  const onItsOwn = useLink().mode === "local";
  const { data: config } = useQuery({ queryKey: ["automation", "config"], queryFn: getAutomationConfig });
  const notificationsOn = config?.notifications_enabled ?? true;
  const active = on && notificationsOn;

  useEffect(() => {
    const recheck = () => setCanOverlay(bridge?.canDrawOverlays?.() ?? true);
    window.addEventListener("focus", recheck);
    document.addEventListener("visibilitychange", recheck);
    return () => {
      window.removeEventListener("focus", recheck);
      document.removeEventListener("visibilitychange", recheck);
    };
  }, []);

  if (!bridge) return null;

  const change = (next: boolean) => {
    bridge.setOn(next);
    setOn(next);
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle>Phone alerts</CardTitle>
        <CardDescription>
          Notifies this phone when solar starts or stops, the grid drops or comes back, the battery is low or full, the
          house draws more than the inverter or the sun can give, the inverter goes offline or reports a fault, or a
          meter passes its alert units (set under Units, Meter readings &amp; settings). Reads WatchPower every 2
          minutes, even with the app closed.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <label className="flex items-center gap-3 text-sm">
          <Switch checked={active} onCheckedChange={change} disabled={!notificationsOn} aria-label="Phone alerts" />
          {active ? "On" : "Off"}
        </label>
        {notificationsOn ? null : <p className="mt-2 text-sm text-muted-foreground">Turn on notifications first.</p>}
        {onItsOwn && !canOverlay ? (
          <div className="mt-4 flex flex-wrap items-center gap-3">
            <p className="text-sm text-muted-foreground">
              To restart by itself after a reboot, allow Display over other apps.
            </p>
            <Button variant="outline" size="sm" onClick={() => bridge.requestOverlayPermission()}>
              Allow
            </Button>
          </div>
        ) : null}
      </CardContent>
    </Card>
  );
}
