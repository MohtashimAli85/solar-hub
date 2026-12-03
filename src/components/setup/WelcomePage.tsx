import { useState } from "react";
import { ArrowLeft, ArrowRight } from "lucide-react";
import { WatchPowerAccountCard } from "@/components/settings/WatchPowerAccountCard";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";

export function WelcomePage({ onSetUpSolarOfThings }: { onSetUpSolarOfThings: () => void }) {
  const [watchpower, setWatchpower] = useState(false);

  if (watchpower) {
    return (
      <div className="mx-auto max-w-2xl space-y-4">
        <Button variant="ghost" size="sm" onClick={() => setWatchpower(false)}>
          <ArrowLeft /> Back
        </Button>
        <p className="text-sm text-muted-foreground">
          Use the same username and password as the WatchPower phone app. Once it's saved, your inverter's dashboard opens.
        </p>
        <WatchPowerAccountCard />
      </div>
    );
  }

  return (
    <div className="mx-auto max-w-2xl space-y-5">
      <div>
        <h1 className="text-xl font-bold tracking-tight sm:text-2xl">Welcome to Solar Hub</h1>
        <p className="text-sm text-muted-foreground sm:text-base">Which app do you use to see your inverter?</p>
      </div>
      <div className="grid gap-4 sm:grid-cols-2">
        <Card>
          <CardHeader>
            <CardTitle>WatchPower</CardTitle>
            <CardDescription>
              See your inverter's solar, load, grid and history. Solar Hub only reads it and never changes a setting.
            </CardDescription>
          </CardHeader>
          <CardContent>
            <Button onClick={() => setWatchpower(true)}>
              Add WatchPower login <ArrowRight />
            </Button>
          </CardContent>
        </Card>
        <Card>
          <CardHeader>
            <CardTitle>Solar of Things</CardTitle>
            <CardDescription>
              The full app: inverter, Bluetooth battery and the automation that switches modes and plans loads.
            </CardDescription>
          </CardHeader>
          <CardContent>
            <Button variant="outline" onClick={onSetUpSolarOfThings}>
              Open Settings <ArrowRight />
            </Button>
          </CardContent>
        </Card>
      </div>
    </div>
  );
}
