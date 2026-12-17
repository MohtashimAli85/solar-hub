import { useEffect, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { AlertCircle, Check, Loader2, X } from "lucide-react";
import { DeviceSelector } from "@/components/battery/DeviceSelector";
import { Field, FormFooter } from "@/components/settings/SettingsForms";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { BATTERY_READING_KEY, BATTERY_SETUP_KEY, useBatterySetup } from "@/hooks/useBattery";
import { useBatteryDevice } from "@/hooks/useBatteryDevice";
import { useCanEdit } from "@/hooks/useCanEdit";
import { useLink } from "@/hooks/useLink";
import { NOMINAL_VOLTAGES, nearestNominal } from "@/lib/batteryReading";
import { fmtNumber } from "@/lib/format";
import { getSavedBmsDevice, setBatterySetup, testBatterySource } from "@/lib/tauri";
import { isAndroidApp, isDesktop } from "@/lib/transport";
import type { BatterySetup, BatterySource, BatteryTestResult, SavedBleDevice } from "@/lib/types";
import { cn } from "@/lib/utils";

type Choice = Exclude<BatterySource, "unset">;

const CHOICES: { id: Choice; name: string; description: string }[] = [
  { id: "ble", name: "Bluetooth BMS (JBD / Xiaoxiang)", description: "Reads the battery directly. The most accurate." },
  { id: "inverter", name: "From the inverter", description: "Uses the charge and voltage the inverter reports." },
  { id: "none", name: "No battery", description: "Hides the battery from the dashboard." },
];

const CAPACITY_RANGE = { min: 1, max: 10_000 };

function parseCapacity(text: string): number | null | undefined {
  if (text.trim() === "") return null;
  const value = Number(text);
  return Number.isFinite(value) && value >= CAPACITY_RANGE.min && value <= CAPACITY_RANGE.max ? value : undefined;
}

function testSummary(result: BatteryTestResult): string {
  const parts = [
    result.soc != null ? `Battery at ${fmtNumber(result.soc, 0)}%` : null,
    result.volts != null ? `${fmtNumber(result.volts, 1)} V` : null,
    result.has_current && result.current_a != null ? `${fmtNumber(Math.abs(result.current_a), 1)} A` : null,
  ].filter(Boolean);
  return parts.length ? parts.join(" · ") : result.message;
}

function BlePicker() {
  const battery = useBatteryDevice();
  const link = useLink();
  const [saved, setSaved] = useState<SavedBleDevice | null>(null);
  const canPick = isDesktop || (isAndroidApp && (link.mode === "direct" || link.mode === "local"));

  useEffect(() => {
    getSavedBmsDevice().then((device) => {
      if (device) setSaved(device);
    });
  }, []);

  if (!canPick) {
    return <p className="text-sm text-muted-foreground">Connect the battery from the desktop app.</p>;
  }
  return (
    <div className="space-y-2">
      {battery.error ? (
        <p className="flex items-center gap-2 text-sm text-destructive">
          <AlertCircle className="size-4 shrink-0" /> {battery.error}
        </p>
      ) : null}
      <DeviceSelector
        devices={battery.devices}
        connection={battery.connection}
        scanning={battery.scanning}
        busyDeviceId={battery.busyDeviceId}
        onScan={battery.scan}
        onConnect={battery.connect}
        onDisconnect={battery.disconnect}
        onReconnectSaved={battery.reconnectSaved}
        savedDeviceId={saved?.id}
      />
      <p className="text-xs text-muted-foreground">The battery's capacity is read from the BMS.</p>
    </div>
  );
}

export function BatterySourceForm({
  submitLabel = "Save",
  onSaved,
  children,
}: {
  submitLabel?: string;
  onSaved?: (setup: BatterySetup) => void;
  children?: ReactNode;
}) {
  const canEdit = useCanEdit();
  const queryClient = useQueryClient();
  const setupQuery = useBatterySetup();
  const saved = setupQuery.data ?? null;
  const [choiceDraft, setChoiceDraft] = useState<Choice | null>(null);
  const [capacityDraft, setCapacityDraft] = useState<string | null>(null);
  const [nominalDraft, setNominalDraft] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [testing, setTesting] = useState(false);
  const [test, setTest] = useState<BatteryTestResult | null>(null);
  const [testError, setTestError] = useState<string | null>(null);

  const choice = choiceDraft ?? (saved && saved.source !== "unset" ? saved.source : null);
  const capacityText = capacityDraft ?? (saved?.capacity_ah != null ? String(saved.capacity_ah) : "");
  const nominal = nominalDraft ?? nearestNominal(saved?.nominal_v ?? 51.2);
  const capacity = parseCapacity(capacityText);
  const capacityInvalid = capacity === undefined;
  const capacityMissing = capacity === null;
  const inverter = choice === "inverter";
  const canSave = choice != null && (!inverter || (!capacityInvalid && !capacityMissing));
  const nominalLabel = NOMINAL_VOLTAGES.find((entry) => entry.value === nominal)?.label;

  const pick = (next: Choice) => {
    setChoiceDraft(next);
    setTest(null);
    setTestError(null);
    setMessage(null);
  };

  const runTest = async () => {
    if (choice !== "ble" && choice !== "inverter") return;
    setTesting(true);
    setTest(null);
    setTestError(null);
    try {
      setTest(await testBatterySource(choice));
    } catch (caught) {
      setTestError(String(caught));
    } finally {
      setTesting(false);
    }
  };

  const submit = async () => {
    if (!choice || !canSave) return;
    setBusy(true);
    setMessage(null);
    setError(null);
    try {
      const next = await setBatterySetup({
        source: choice,
        capacity_ah: inverter ? (capacity ?? null) : null,
        nominal_v: inverter ? nominal : (saved?.nominal_v ?? nominal),
      });
      queryClient.setQueryData(BATTERY_SETUP_KEY, next);
      void queryClient.invalidateQueries({ queryKey: BATTERY_READING_KEY });
      void queryClient.invalidateQueries({ queryKey: ["automation"] });
      setChoiceDraft(null);
      setCapacityDraft(null);
      setNominalDraft(null);
      setMessage("Saved.");
      onSaved?.(next);
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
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
      <fieldset disabled={!canEdit || busy} className="space-y-5 disabled:opacity-70">
        <div className="grid gap-3 sm:grid-cols-3" role="radiogroup" aria-label="Battery source">
          {CHOICES.map(({ id, name, description }) => (
            <Button
              key={id}
              type="button"
              role="radio"
              aria-checked={choice === id}
              variant={choice === id ? "default" : "outline"}
              className="h-auto flex-col items-start justify-start gap-1.5 whitespace-normal p-4 text-left"
              onClick={() => pick(id)}
            >
              <span className="flex w-full items-center gap-2 text-sm font-semibold">
                {name}
                {choice === id ? <Check className="ml-auto size-4 shrink-0" /> : null}
              </span>
              <span className="text-xs font-normal opacity-80">{description}</span>
            </Button>
          ))}
        </div>

        {choice === "ble" ? <BlePicker /> : null}

        {inverter ? (
          <div className="grid gap-4 sm:grid-cols-2">
            <p className="text-sm text-muted-foreground sm:col-span-2">
              Accurate only if a cable links your battery's BMS to the inverter. Without it, the inverter guesses from voltage.
            </p>
            <Field id="battery-capacity" label="Capacity (Ah)">
              <Input
                id="battery-capacity"
                type="number"
                inputMode="decimal"
                min={CAPACITY_RANGE.min}
                max={CAPACITY_RANGE.max}
                placeholder="200"
                value={capacityText}
                onChange={(event) => setCapacityDraft(event.target.value)}
              />
            </Field>
            <Field id="battery-voltage" label="System voltage">
              <Select value={String(nominal)} onValueChange={(value) => setNominalDraft(Number(value))}>
                <SelectTrigger id="battery-voltage" className="w-full">
                  <SelectValue>{nominalLabel}</SelectValue>
                </SelectTrigger>
                <SelectContent>
                  {NOMINAL_VOLTAGES.map((entry) => (
                    <SelectItem key={entry.value} value={String(entry.value)}>
                      {entry.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </Field>
            {capacityInvalid ? (
              <p className="text-sm text-destructive sm:col-span-2">Enter a number from 1 to 10,000 Ah.</p>
            ) : capacityMissing ? (
              <p className="text-sm text-destructive sm:col-span-2">Enter your battery's capacity</p>
            ) : null}
          </div>
        ) : null}

        {choice === "ble" || inverter ? (
          <div className="space-y-2">
            <Button type="button" variant="outline" disabled={testing} onClick={() => void runTest()}>
              {testing ? <Loader2 className="animate-spin" /> : null} Test connection
            </Button>
            {test ? (
              <p className={cn("flex items-start gap-2 text-sm break-words", !test.ok && "text-destructive")}>
                {test.ok ? <Check className="mt-0.5 size-4 shrink-0" /> : <X className="mt-0.5 size-4 shrink-0" />}
                <span>
                  {test.ok ? testSummary(test) : test.message || "Couldn't read the battery."}
                  {test.ok && test.message ? <span className="block text-xs text-muted-foreground">{test.message}</span> : null}
                </span>
              </p>
            ) : null}
            {testError ? <p className="text-sm break-words text-destructive">{testError}</p> : null}
          </div>
        ) : null}
      </fieldset>

      <FormFooter busy={busy} label={submitLabel} disabled={!canSave} message={message} error={error}>
        {children}
      </FormFooter>
    </form>
  );
}
