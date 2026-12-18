import { SectionTitle } from "@/components/automation/shared";
import { Skeleton } from "@/components/ui/skeleton";
import { AddTuyaDevice, TuyaAccountCard } from "@/components/tuya/TuyaAccount";
import { TuyaDeviceCard, TuyaSensorCard } from "@/components/tuya/TuyaDeviceCard";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { Input, Label } from "@/components/ui/input";
import { useTuya } from "@/hooks/useTuya";

export function SwitchesPage() {
  const hook = useTuya();
  const { tuya, configured, states, log } = hook;
  const view = tuya.data;
  const [price, setPrice] = useState<string | null>(null);

  return (
    <div className="space-y-5">
      <div>
        <h1 className="text-xl font-bold tracking-tight sm:text-2xl">Smart switches</h1>
        <p className="text-sm text-muted-foreground">
          Tuya breakers and plugs: see their state, switch them, and schedule them, optionally only when the sun can carry them.
          Schedules run while Solar Hub is open.
        </p>
      </div>

      {!view && tuya.error ? (
        <Card>
          <CardContent className="space-y-2 pt-4 sm:pt-5">
            <p className="text-sm text-destructive">Couldn't load switches: {String(tuya.error)}</p>
            <Button size="sm" variant="outline" onClick={() => void tuya.refetch()}>
              Try again
            </Button>
          </CardContent>
        </Card>
      ) : !view ? (
        <Skeleton className="h-48 w-full" />
      ) : (
        <>
          {view.devices.map((device) => {
            const state = states.data?.find((entry) => entry.id === device.id);
            return device.switch_code === "" ? (
              <TuyaSensorCard key={device.id} device={device} state={state} hook={hook} />
            ) : (
              <TuyaDeviceCard key={device.id} device={device} state={state} hook={hook} />
            );
          })}

          {configured ? (
            <section className="space-y-3">
              <SectionTitle eyebrow="Smart Life" title="Scenes and cost" />
              <Card>
                <CardContent className="space-y-4 pt-4 sm:pt-5">
                  <div className="flex flex-wrap items-end gap-3">
                    <div className="space-y-1.5">
                      <Label htmlFor="tuya-price">Price per kWh</Label>
                      <Input
                        id="tuya-price"
                        className="w-32"
                        inputMode="decimal"
                        placeholder="none"
                        value={price ?? view.price_per_kwh?.toString() ?? ""}
                        onChange={(event) => setPrice(event.target.value)}
                      />
                    </div>
                    <Button size="sm" disabled={hook.setPrice.isPending || price === null} onClick={() => hook.setPrice.mutate(Number(price) || null)}>
                      Save
                    </Button>
                  </div>
                  <div className="space-y-2">
                    <p className="text-sm text-muted-foreground">Load the daily energy Tuya already recorded (the Smart Life charts) for the past 30 days.</p>
                    <Button size="sm" variant="outline" disabled={hook.importEnergy.isPending} onClick={() => hook.importEnergy.mutate()}>
                      Import from Smart Life
                    </Button>
                    {hook.importEnergy.isSuccess ? <p className="text-sm text-muted-foreground">Imported {hook.importEnergy.data} days.</p> : null}
                    {hook.importEnergy.error ? <p className="text-sm text-destructive">{String(hook.importEnergy.error)}</p> : null}
                  </div>
                  <div className="space-y-2">
                    <p className="text-sm text-muted-foreground">
                      Run a scene you already made in the Smart Life app (tap-to-run scenes only).
                    </p>
                    <Button size="sm" variant="outline" disabled={hook.findScenes.isPending} onClick={() => hook.findScenes.mutate()}>
                      Find my Smart Life scenes
                    </Button>
                    {hook.findScenes.error ? <p className="text-sm text-destructive">{String(hook.findScenes.error)}</p> : null}
                    {hook.runScene.error ? <p className="text-sm text-destructive">{String(hook.runScene.error)}</p> : null}
                    {hook.findScenes.data?.length === 0 ? <p className="text-sm text-muted-foreground">No scenes found.</p> : null}
                    <ul className="space-y-2">
                      {hook.findScenes.data?.map((scene) => (
                        <li key={scene.id} className="flex items-center gap-3 rounded-md border border-border px-3 py-2">
                          <span className="min-w-0 flex-1 truncate text-sm">{scene.name}</span>
                          <Button
                            size="sm"
                            disabled={hook.runScene.isPending}
                            onClick={() => hook.runScene.mutate({ homeId: scene.home_id, sceneId: scene.id, name: scene.name })}
                          >
                            Run
                          </Button>
                        </li>
                      ))}
                    </ul>
                  </div>
                </CardContent>
              </Card>
            </section>
          ) : null}

          <section className="space-y-3">
            <SectionTitle eyebrow="Devices" title="Add a switch" />
            {configured ? <AddTuyaDevice hook={hook} /> : <p className="text-sm text-muted-foreground">Link your Tuya account below first.</p>}
          </section>

          <TuyaAccountCard key={`${view.region}-${view.access_id}-${view.uid}`} view={view} hook={hook} />

          {log.data && log.data.length > 0 ? (
            <section className="space-y-3">
              <SectionTitle eyebrow="History" title="Recent activity" />
              <Card>
                <CardContent className="pt-4 sm:pt-5">
                  <ul className="space-y-1 text-sm">
                    {log.data.slice(0, 20).map((entry, index) => (
                      <li key={`${entry.at}-${index}`} className="flex gap-2">
                        <span className="shrink-0 tabular-nums text-muted-foreground">{entry.at}</span>
                        <span className="font-medium">{entry.device}</span>
                        <span className="min-w-0">{entry.message}</span>
                      </li>
                    ))}
                  </ul>
                </CardContent>
              </Card>
            </section>
          ) : null}
        </>
      )}
    </div>
  );
}
