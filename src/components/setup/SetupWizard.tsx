import { Fragment, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, ArrowRight, Check, CircleCheck, CircleDashed, Cloud, Loader2, Sun } from "lucide-react";
import { SolarHubMark } from "@/components/layout/SolarHubMark";
import { AiKeysForm, LocationForm, SolarOfThingsForm } from "@/components/settings/SettingsForms";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input, Label } from "@/components/ui/input";
import { useAppSettings } from "@/hooks/useAppSettings";
import { SOURCES_KEY } from "@/hooks/useSources";
import { findWatchpowerDevices, saveWatchpowerAccount } from "@/lib/tauri";
import type { WatchPowerDevice } from "@/lib/types";

type Provider = "watchpower" | "solar_of_things";
type Step = "provider" | "sign_in" | "location" | "ai" | "done";

const STEPS: Record<Provider, { id: Step; label: string }[]> = {
  watchpower: [
    { id: "provider", label: "Inverter app" },
    { id: "sign_in", label: "Sign in" },
    { id: "done", label: "Done" },
  ],
  solar_of_things: [
    { id: "provider", label: "Inverter app" },
    { id: "sign_in", label: "Sign in" },
    { id: "location", label: "Location" },
    { id: "ai", label: "AI" },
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
    <ol className="flex items-center gap-2" aria-label="Setup steps">
      {steps.map((step, position) => (
        <Fragment key={step.id}>
          {position > 0 ? <li aria-hidden className="h-px min-w-3 flex-1 border-t border-border" /> : null}
          <li className="flex items-center gap-2" aria-current={position === index ? "step" : undefined}>
            <Badge variant={position <= index ? "default" : "outline"} className="size-6 justify-center rounded-full p-0">
              {position < index ? <Check className="size-3" /> : position + 1}
            </Badge>
            <span className={position === index ? "text-sm font-medium" : "hidden text-sm text-muted-foreground sm:inline"}>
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
      {error ? <p className="text-sm text-destructive">{error}</p> : null}
      <div className="flex flex-wrap items-center justify-end gap-2">
        <BackButton onClick={onBack} />
        <Button type="submit" disabled={busy || !user.trim() || !password}>
          {busy ? <Loader2 className="animate-spin" /> : null} Connect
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

export function SetupWizard({ onFinish }: { onFinish: () => void }) {
  const { settings } = useAppSettings();
  const [provider, setProvider] = useState<Provider | null>(null);
  const [step, setStep] = useState<Step>("provider");
  const [inverters, setInverters] = useState<WatchPowerDevice[]>([]);
  const steps = STEPS[provider ?? "watchpower"];
  const saved = settings.data;

  return (
    <main className="h-dvh w-full overflow-y-auto">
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
                setStep("done");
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

        {step === "location" ? (
          <StepCard title="Where is the house?" description="For sunrise, sunset and the weather forecast the automation plans with.">
            <LocationForm required submitLabel="Continue" onSaved={() => setStep("ai")}>
              <BackButton onClick={() => setStep("sign_in")} />
              <Button variant="ghost" onClick={() => setStep("ai")}>
                Skip
              </Button>
            </LocationForm>
          </StepCard>
        ) : null}

        {step === "ai" ? (
          <StepCard
            title="AI keys for the automation"
            description="The automation asks an AI to check its plans. The dashboard works without these; you can add them later in Settings."
          >
            <AiKeysForm submitLabel="Continue" onSaved={() => setStep("done")}>
              <BackButton onClick={() => setStep("location")} />
              <Button variant="ghost" onClick={() => setStep("done")}>
                Skip
              </Button>
            </AiKeysForm>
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
                </ul>
              ) : (
                <ul className="space-y-2">
                  <SummaryRow done>Connected to Solar of Things</SummaryRow>
                  <SummaryRow done={saved?.latitude != null}>
                    {saved?.latitude != null ? "Location set" : "No location yet. The automation needs it."}
                  </SummaryRow>
                  <SummaryRow done={Boolean(saved?.has_groq_api_key || saved?.has_gemini_api_key)}>
                    {saved?.has_groq_api_key || saved?.has_gemini_api_key ? "AI key saved" : "No AI key yet. The automation needs one."}
                  </SummaryRow>
                  <SummaryRow done={false}>The automation is off until you turn it on in the Automation tab.</SummaryRow>
                </ul>
              )}
              <div className="flex justify-end">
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
