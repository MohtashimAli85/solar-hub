import { useEffect, useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { useBatterySetup } from "@/hooks/useBattery";

type Permission = "battery" | "notifications" | "overlay" | "bluetooth";

interface PermissionsBridge {
  permissions(): string;
  grant(permission: Permission): void;
}

const bridge = (window as unknown as { SolarHubAlerts?: Partial<PermissionsBridge> }).SolarHubAlerts;

const ROWS: { permission: Permission; name: string; why: string }[] = [
  { permission: "battery", name: "No battery restrictions", why: "Without it Android can stop the app at night, and geyser runs are missed." },
  { permission: "notifications", name: "Notifications", why: "For questions you can answer and problems that need you." },
  { permission: "overlay", name: "Display over other apps", why: "Lets the app start again by itself after a restart." },
  { permission: "bluetooth", name: "Nearby devices", why: "To read the battery over Bluetooth." },
];

function read(): Record<Permission, boolean> | null {
  try {
    return JSON.parse(bridge?.permissions?.() ?? "null") as Record<Permission, boolean> | null;
  } catch {
    return null;
  }
}

export function PhonePermissionsCard() {
  const [granted, setGranted] = useState(read);
  const source = useBatterySetup().data?.source;

  useEffect(() => {
    const recheck = () => setGranted(read());
    window.addEventListener("focus", recheck);
    document.addEventListener("visibilitychange", recheck);
    return () => {
      window.removeEventListener("focus", recheck);
      document.removeEventListener("visibilitychange", recheck);
    };
  }, []);

  if (!granted) return null;
  const rows = ROWS.filter((row) => row.permission !== "bluetooth" || source === "ble");

  return (
    <Card>
      <CardHeader>
        <CardTitle>Keep this phone running</CardTitle>
        <CardDescription>What Android has to allow for this phone to run the automation on its own. Leave it plugged in on the home Wi-Fi.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        {rows.map(({ permission, name, why }) => (
          <div key={permission} className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
            <div className="min-w-0 flex-1 basis-48">
              <p className="text-sm font-medium">{name}</p>
              <p className="text-xs text-muted-foreground">{why}</p>
            </div>
            {granted[permission] ? (
              <Badge variant="success">Allowed</Badge>
            ) : (
              <Button size="sm" variant="outline" aria-label={`Allow: ${name}`} onClick={() => bridge?.grant?.(permission)}>
                Allow
              </Button>
            )}
          </div>
        ))}
      </CardContent>
    </Card>
  );
}
