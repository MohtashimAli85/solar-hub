import { useState } from "react";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Switch } from "@/components/ui/switch";

interface AlertsBridge {
  isOn(): boolean;
  setOn(on: boolean): void;
}

const bridge = (window as unknown as { SolarHubAlerts?: AlertsBridge })
  .SolarHubAlerts;

export const phoneAlertsAvailable = bridge !== undefined;

export function PhoneAlertsCard() {
  const [on, setOn] = useState(() => bridge?.isOn() ?? false);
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
          Notifies this phone when solar starts or stops, the grid drops or
          comes back, the battery is low or full, the house draws more than the
          inverter or the sun can give, the inverter goes offline or reports a
          fault, or a meter passes its alert units (set under Units, Meter
          readings &amp; settings). Reads WatchPower every 2 minutes, even with
          the app closed.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <label className="flex items-center gap-3 text-sm">
          <Switch
            checked={on}
            onCheckedChange={change}
            aria-label="Phone alerts"
          />
          {on ? "On" : "Off"}
        </label>
      </CardContent>
    </Card>
  );
}
