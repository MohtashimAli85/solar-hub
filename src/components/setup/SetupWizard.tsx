import { Fragment, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, ArrowRight, Check, CircleCheck, CircleDashed, Cloud, Loader2, Sun } from "lucide-react";
import { SolarHubMark } from "@/components/layout/SolarHubMark";
import { BatterySourceForm } from "@/components/settings/BatterySourceForm";
import { AiProvidersForm, useAiProviders } from "@/components/ai/AiProvidersForm";
import { LocationForm, SolarOfThingsForm } from "@/components/settings/SettingsForms";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input, Label } from "@/components/ui/input";
import { useAppSettings } from "@/hooks/useAppSettings";
import { useLink } from "@/hooks/useLink";
import { SOURCES_KEY } from "@/hooks/useSources";
import {
  findWatchpowerDevices,
  getAutomationConfig,
  saveWatchpowerAccount,
  setWatchpowerPanelWatts,
  updateAutomationConfig,
} from "@/lib/tauri";
import type { BatterySetup, BatterySource, WatchPowerDevice } from "@/lib/types";

type Provider = "watchpower" | "solar_of_things";
type Step = "provider" | "sign_in" | "location" | "panels" | "battery" | "ai" | "live" | "done";

const STEPS: Record<Provider, { id: Step; label: string }[]> = {
  watchpower: [
    { id: "provider", label: "Inverter app" },
    { id: "sign_in", label: "Sign in" },
    { id: "location", label: "Location" },
    { id: "panels", label: "Panels" },
    { id: "done", label: "Done" },
  ],
  solar_of_things: [
    { id: "provider", label: "Inverter app" },
    { id: "sign_in", label: "Sign in" },
    { id: "location", label: "Location" },
    { id: "panels", label: "Panels" },
    { id: "battery", label: "Battery" },
    { id: "ai", label: "AI" },
    { id: "live", label: "Automation" },
    { id: "done", label: "Done" },
  ],
};

const PROVIDERS: { id: Provider; name: string; icon: typeof Sun; description: string }[] = [
  {
    id: "watchpower",
    name: "WatchPower",
    icon: Cloud,
    description: "See solar, load, grid and history. Solar Hub only reads it and never changes a setting.",
  },
  {
    id: "solar_of_things",
    name: "Solar of Things",
    icon: Sun,
    description: "The full app: inverter, Bluetooth battery and automation that switches modes and plans loads.",
  },
];

function Stepper({ steps, current }: { steps: { id: Step; label: string }[]; current: Step }) {
  const index = steps.findIndex((step) => step.id === current);
  return (
    <ol className="flex items-center gap-1.5 sm:gap-2" aria-label="Setup steps">
      {steps.map((step, position) => (
        <Fragment key={step.id}>
          {position > 0 ? <li aria-hidden className="h-px min-w-1.5 flex-1 border-t sm:min-w-3 border-border" /> : null}
          <li className="flex min-w-0 items-center gap-1.5 sm:gap-2" aria-current={position === index ? "step" : undefined}>
            <Badge variant={position <= index ? "default" : "outline"} className="size-6 shrink-0 justify-center rounded-full p-0">
              {position < index ? <Check className="size-3" /> : position + 1}
            </Badge>
            <span className={position === index ? "truncate text-sm font-medium" : "hidden text-sm text-muted-foreground sm:inline"}>
              {step.label}
            </span>
          </li>
        </Fragment>
      ))}
    </ol>
  );
}

function StepCard({ title, description, children }: { title: string; description: ReactNode; children: ReactNode }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>{title}</CardTitle>
        <CardDescription>{description}</CardDescription>
      </CardHeader>
      <CardContent>{children}</CardContent>
    </Card>
  );
}

function BackButton({ onClick }: { onClick: () => void }) {
  return (
    <Button variant="ghost" className="mr-auto" onClick={onClick}>
      <ArrowLeft /> Back
    </Button>
  );
}

function WatchPowerSignIn({ onBack, onConnected }: { onBack: () => void; onConnected: (devices: WatchPowerDevice[]) => void }) {
  const queryClient = useQueryClient();
  const [user, setUser] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const connect = async () => {
    setBusy(true);
    setError(null);
    try {
      const devices = await findWatchpowerDevices(user.trim(), password);
      if (devices.length === 0) {
        setError("The login works, but this account has no inverters yet. Add the inverter in the WatchPower app first.");
        return;
      }
      await saveWatchpowerAccount(user.trim(), password);
      await queryClient.invalidateQueries({ queryKey: SOURCES_KEY });
      await queryClient.invalidateQueries({ queryKey: ["watchpower"] });
      onConnected(devices);
    } catch (caught) {
      setError(String(caught));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form
      className="space-y-5"
      onSubmit={(event) => {
        event.preventDefault();
        void connect();
      }}
    >
      <fieldset disabled={busy} className="grid gap-4 sm:grid-cols-2">
        <div className="space-y-1.5">
          <Label htmlFor="wp-user">Username</Label>
          <Input id="wp-user" autoComplete="username" value={user} onChange={(event) => setUser(event.target.value)} />
        </div>
        <div className="space-y-1.5">
          <Label htmlFor="wp-password">Password</Label>
          <Input
            id="wp-password"
            type="password"
            autoComplete="current-password"
            value={password}
            onChange={(event) => setPassword(event.target.value)}
          />
        </div>
      </fieldset>
      {error ? <p className="text-sm break-words text-destructive">{error}</p> : null}
      <div className="flex flex-wrap items-center justify-end gap-2">
        <BackButton onClick={onBack} />
        <Button type="submit" disabled={busy || !user.trim() || !password}>
          {busy ? <Loader2 className="animate-spin" /> : null} Connect
        </Button>
      </div>
    </form>
  );
}

function parsePanelWatts(text: string): number | null | undefined {
  if (text.trim() === "") return null;
  const watts = Number(text);
  return Number.isFinite(watts) && watts >= 1 && watts <= 100_000 ? Math.round(watts) : undefined;
}

function PanelsForm({
  provider,
  inverters,
  values,
  setValues,
  onBack,
  onNext,
}: {
  provider: Provider;
  inverters: WatchPowerDevice[];
  values: Record<string, string>;
  setValues: (values: Record<string, string>) => void;
  onBack: () => void;
  onNext: (saved: boolean) => void;
}) {
  const queryClient = useQueryClient();
  const fields =
    provider === "watchpower"
      ? inverters.map((device) => ({ key: device.sn, label: device.alias || device.sn }))
      : [{ key: "solar_of_things", label: "Solar panels (W)" }];
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const parsed = fields.map((field) => parsePanelWatts(values[field.key] ?? ""));
  const invalid = parsed.some((watts) => watts === undefined);
  const empty = parsed.every((watts) => watts === null);

  const submit = async () => {
    if (invalid || empty) return;
    setBusy(true);
    setError(null);
    try {
      if (provider === "watchpower") {
        for (const [index, field] of fields.entries()) {
          const watts = parsed[index];
          if (watts != null) await setWatchpowerPanelWatts(field.key, watts);
        }
        await queryClient.invalidateQueries({ queryKey: ["watchpower"] });
      } else {
        const config = await getAutomationConfig();
        await updateAutomationConfig({ ...config, pv_array_watts: parsed[0] ?? config.pv_array_watts });
        await queryClient.invalidateQueries({ queryKey: ["automation"] });
        await queryClient.invalidateQueries({ queryKey: ["household"] });
      }
      onNext(true);
    } catch (caught) {
      setError(String(caught));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form
      className="space-y-5"
      onSubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      <fieldset disabled={busy} className="grid gap-4 sm:grid-cols-2">
        {fields.map((field) => (
          <div key={field.key} className="space-y-1.5">
            <Label htmlFor={`panels-${field.key}`}>{provider === "watchpower" ? `${field.label} (W)` : field.label}</Label>
            <Input
              id={`panels-${field.key}`}
              type="number"
              inputMode="numeric"
              min={1}
              max={100000}
              placeholder="5500"
              value={values[field.key] ?? ""}
              onChange={(event) => setValues({ ...values, [field.key]: event.target.value })}
            />
          </div>
        ))}
        <p className="text-xs text-muted-foreground sm:col-span-2">The total of all panels, e.g. 10 × 550 W = 5500 W.</p>
      </fieldset>
      {invalid ? <p className="text-sm text-destructive">Enter a number from 1 to 100,000 watts.</p> : null}
      {error ? <p className="text-sm break-words text-destructive">{error}</p> : null}
      <div className="flex flex-wrap items-center justify-end gap-2">
        <BackButton onClick={onBack} />
        <Button type="button" variant="ghost" disabled={busy} onClick={() => onNext(false)}>
          Skip
        </Button>
        <Button type="submit" disabled={busy || invalid || empty}>
          {busy ? <Loader2 className="animate-spin" /> : null} Continue
        </Button>
      </div>
    </form>
  );
}

function SummaryRow({ done, children }: { done: boolean; children: ReactNode }) {
  const Icon = done ? CircleCheck : CircleDashed;
  return (
    <li className="flex items-start gap-2 text-sm">
      <Icon className={done ? "mt-0.5 size-4 shrink-0" : "mt-0.5 size-4 shrink-0 text-muted-foreground"} />
      <span>{children}</span>
    </li>
  );
}

function batterySummary(source: BatterySource | null): string {
  if (source === "ble") return "Battery read over Bluetooth";
  if (source === "inverter") return "Battery read from the inverter";
  if (source === "none") return "No battery";
  return "No battery source yet. Choose one in Settings.";
}

export function SetupWizard({ onFinish }: { onFinish: () => void }) {
  const { settings } = useAppSettings();
  const [provider, setProvider] = useState<Provider | null>(null);
  const [step, setStep] = useState<Step>("provider");
  const [inverters, setInverters] = useState<WatchPowerDevice[]>([]);
  const [panelsSaved, setPanelsSaved] = useState(false);
  const [panelValues, setPanelValues] = useState<Record<string, string>>({});
  const [battery, setBattery] = useState<BatterySource | null>(null);
  const onItsOwn = useLink().mode === "local";
  const steps = STEPS[provider ?? "watchpower"].filter((entry) => !onItsOwn || (entry.id !== "ai" && entry.id !== "live"));
  const afterBattery: Step = onItsOwn ? "done" : "ai";
  const queryClient = useQueryClient();
  const [goingLive, setGoingLive] = useState(false);
  const [wentLive, setWentLive] = useState(false);
  const [liveError, setLiveError] = useState<string | null>(null);
  const afterPanels: Step = provider === "solar_of_things" ? "battery" : "done";
  const saved = settings.data;
  const aiProviders = useAiProviders().data?.length ?? 0;

  return (
    <main className="h-dvh w-full overflow-y-auto pb-[env(safe-area-inset-bottom)] pt-[env(safe-area-inset-top)]">
      <div className="mx-auto flex min-h-full w-full max-w-2xl flex-col justify-center gap-6 p-4 sm:p-8">
        <div className="flex items-center gap-3">
          <SolarHubMark className="size-9 shrink-0" />
          <div>
            <h1 className="text-lg font-bold tracking-tight">Set up Solar Hub</h1>
            <p className="text-sm text-muted-foreground">A few steps to connect your solar system.</p>
          </div>
        </div>

        <Stepper steps={provider ? steps : STEPS.watchpower} current={step} />

        {step === "provider" ? (
          <StepCard title="Which app does your inverter use?" description="The app you open on your phone to see the inverter.">
            <div className="space-y-5">
              <div className="grid gap-3 sm:grid-cols-2" role="radiogroup" aria-label="Inverter app">
                {PROVIDERS.map(({ id, name, icon: Icon, description }) => (
                  <Button
                    key={id}
                    role="radio"
                    aria-checked={provider === id}
                    variant={provider === id ? "default" : "outline"}
                    className="h-auto flex-col items-start justify-start gap-2 whitespace-normal p-4 text-left"
                    onClick={() => setProvider(id)}
                  >
                    <span className="flex w-full items-center gap-2 text-base font-semibold">
                      <Icon className="size-5" /> {name}
                      {provider === id ? <Check className="ml-auto size-4" /> : null}
                    </span>
                    <span className="text-sm font-normal opacity-80">{description}</span>
                  </Button>
                ))}
              </div>
              <div className="flex flex-wrap items-center justify-end gap-2">
                <Button variant="ghost" className="mr-auto" onClick={onFinish}>
                  Skip for now
                </Button>
                <Button disabled={!provider} onClick={() => setStep("sign_in")}>
                  Continue <ArrowRight />
                </Button>
              </div>
            </div>
          </StepCard>
        ) : null}

        {step === "sign_in" && provider === "watchpower" ? (
          <StepCard
            title="Sign in to WatchPower"
            description="The same username and password as the WatchPower phone app. The password stays in this computer's password store."
          >
            <WatchPowerSignIn
              onBack={() => setStep("provider")}
              onConnected={(devices) => {
                setInverters(devices);
                setStep("location");
              }}
            />
          </StepCard>
        ) : null}

        {step === "sign_in" && provider === "solar_of_things" ? (
          <StepCard
            title="Sign in to Solar of Things"
            description="The same login as the Solar of Things app. Solar Hub checks it can reach the inverter before going on."
          >
            <SolarOfThingsForm verify submitLabel="Connect" onSaved={() => setStep("location")}>
              <BackButton onClick={() => setStep("provider")} />
            </SolarOfThingsForm>
          </StepCard>
        ) : null}

        {step === "location" && provider ? (
          <StepCard
            title="Where is the house?"
            description={
              provider === "watchpower"
                ? "For sunrise, sunset and the weather forecast behind the sun curve."
                : "For sunrise, sunset and the weather forecast behind the sun curve and the automation's plans."
            }
          >
            <LocationForm required showTimeZone={provider === "solar_of_things"} submitLabel="Continue" onSaved={() => setStep("panels")}>
              <BackButton onClick={() => setStep("sign_in")} />
              <Button variant="ghost" onClick={() => setStep("panels")}>
                Skip
              </Button>
            </LocationForm>
          </StepCard>
        ) : null}

        {step === "panels" && provider ? (
          <StepCard
            title="How big are the solar panels?"
            description="Solar Hub uses this to work out how much sun to expect. You can change it later."
          >
            <PanelsForm
              provider={provider}
              inverters={inverters}
              values={panelValues}
              setValues={setPanelValues}
              onBack={() => setStep("location")}
              onNext={(saved) => {
                setPanelsSaved(saved);
                setStep(afterPanels);
              }}
            />
          </StepCard>
        ) : null}

        {step === "battery" ? (
          <StepCard title="Where does the battery data come from?" description="You can change this later in Settings.">
            <BatterySourceForm
              submitLabel="Continue"
              onSaved={(setup: BatterySetup) => {
                setBattery(setup.source);
                setStep(afterBattery);
              }}
            >
              <BackButton onClick={() => setStep("panels")} />
              <Button type="button" variant="ghost" onClick={() => setStep(afterBattery)}>
                Skip
              </Button>
            </BatterySourceForm>
          </StepCard>
        ) : null}

        {step === "ai" ? (
          <StepCard
            title="AI for the automation"
            description="The automation asks an AI to check its plans. Without one the app still shows readings and alerts, but won't switch anything. You can add one later in Settings."
          >
            <AiProvidersForm submitLabel="Continue" onSaved={() => setStep("live")}>
              <BackButton onClick={() => setStep("battery")} />
              <Button type="button" variant="ghost" onClick={() => setStep("live")}>
                Skip, no automation
              </Button>
            </AiProvidersForm>
          </StepCard>
        ) : null}

        {step === "live" ? (
          <StepCard
            title="Let the app switch things for real?"
            description="Go live turns the automation on and takes it out of dry run, so it changes the inverter's mode and presses the geyser by itself. Until then it only shows what it would do."
          >
            <div className="space-y-5">
              {aiProviders === 0 ? (
                <p className="text-sm text-muted-foreground">
                  The automation also needs an AI provider, and you haven't added one. Go live still sets it up, but nothing is switched until you add a provider in Settings.
                </p>
              ) : null}
              <p className="text-sm text-muted-foreground">
                Not yet keeps it off and in dry run. You can turn it on later in the Automation tab.
              </p>
              {liveError ? <p className="text-sm text-destructive">{liveError}</p> : null}
              <div className="flex flex-wrap items-center justify-end gap-2">
                <BackButton onClick={() => setStep("ai")} />
                <Button variant="outline" disabled={goingLive} onClick={() => setStep("done")}>
                  Not yet
                </Button>
                <Button
                  disabled={goingLive}
                  onClick={async () => {
                    setGoingLive(true);
                    setLiveError(null);
                    try {
                      const config = await getAutomationConfig();
                      await updateAutomationConfig({ ...config, enabled: true, dry_run: false });
                      await queryClient.invalidateQueries({ queryKey: ["automation"] });
                      setWentLive(true);
                      setStep("done");
                    } catch (error) {
                      setLiveError(String(error));
                    } finally {
                      setGoingLive(false);
                    }
                  }}
                >
                  {goingLive ? <Loader2 className="animate-spin" /> : null} Go live
                </Button>
              </div>
            </div>
          </StepCard>
        ) : null}

        {step === "done" ? (
          <StepCard title="You're set" description="Everything can be changed later in Settings.">
            <div className="space-y-5">
              {provider === "watchpower" ? (
                <ul className="space-y-2">
                  <SummaryRow done>Connected to WatchPower</SummaryRow>
                  {inverters.map((device) => (
                    <SummaryRow key={`${device.pn}-${device.sn}`} done>
                      {device.alias || device.sn} · {device.status_name}
                    </SummaryRow>
                  ))}
                  <SummaryRow done={saved?.latitude != null}>
                    {saved?.latitude != null ? "Location set" : "No location yet. The sun curve needs it."}
                  </SummaryRow>
                  <SummaryRow done={panelsSaved}>
                    {panelsSaved ? "Panel size saved" : "No panel size yet. The sun curve needs it."}
                  </SummaryRow>
                </ul>
              ) : (
                <ul className="space-y-2">
                  <SummaryRow done>Connected to Solar of Things</SummaryRow>
                  <SummaryRow done={saved?.latitude != null}>
                    {saved?.latitude != null ? "Location set" : "No location yet. The automation needs it."}
                  </SummaryRow>
                  <SummaryRow done={panelsSaved}>
                    {panelsSaved ? "Panel size saved" : "No panel size yet. It can be added later on the Devices tab."}
                  </SummaryRow>
                  <SummaryRow done={battery != null}>{batterySummary(battery)}</SummaryRow>
                  {onItsOwn ? null : (
                    <>
                      <SummaryRow done={aiProviders > 0}>
                        {aiProviders > 0
                          ? `${aiProviders} AI ${aiProviders === 1 ? "provider" : "providers"} saved`
                          : "No AI provider yet. The automation stays off; readings and alerts still work. Add one in Settings."}
                      </SummaryRow>
                      <SummaryRow done={wentLive}>
                        {wentLive
                          ? "The automation is on and out of dry run."
                          : "The automation is off and in dry run until you turn it on in the Automation tab."}
                      </SummaryRow>
                      <SummaryRow done={false}>
                        The geyser, scooter, hotplate and water motor start off. Add them later on the Devices tab.
                      </SummaryRow>
                    </>
                  )}
                </ul>
              )}
              <div className="flex flex-wrap items-center justify-end gap-2">
                <BackButton onClick={() => setStep(provider === "solar_of_things" ? (onItsOwn ? "battery" : "live") : "panels")} />
                <Button onClick={onFinish}>
                  Open dashboard <ArrowRight />
                </Button>
              </div>
            </div>
          </StepCard>
        ) : null}
      </div>
    </main>
  );
}

export function SetupPrompt({ onStart }: { onStart: () => void }) {
  return (
    <Card className="mx-auto max-w-xl">
      <CardHeader>
        <CardTitle>Solar Hub isn't set up yet</CardTitle>
        <CardDescription>Connect your inverter's app to see your solar system here.</CardDescription>
      </CardHeader>
      <CardContent>
        <Button onClick={onStart}>
          Set up <ArrowRight />
        </Button>
      </CardContent>
    </Card>
  );
}
