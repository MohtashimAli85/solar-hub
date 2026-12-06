import { useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input, Label, Select } from "@/components/ui/input";
import { Select as ShadSelect, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { APP_SETTINGS_KEY, DEFAULT_TIME_ZONE, useAppSettings } from "@/hooks/useAppSettings";
import { useCanEdit } from "@/hooks/useCanEdit";
import { fillSiteFromStation, findSolarDevices, getInverterSnapshot } from "@/lib/tauri";
import { isDesktop } from "@/lib/transport";
import { timeZoneOptions } from "@/lib/timeZone";
import type { SolarDevice, SolarSettingsInput } from "@/lib/types";
import { ExtraGroqKeys } from "./ExtraGroqKeys";

type FormProps = {
  submitLabel?: string;
  onSaved?: () => void;
  children?: ReactNode;
};

function useFormSave(onSaved?: () => void) {
  const { settings, save } = useAppSettings();
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const run = async (patch: Partial<SolarSettingsInput>, check?: () => Promise<unknown>) => {
    setBusy(true);
    setMessage(null);
    setError(null);
    try {
      await save.mutateAsync(patch);
      if (check) await check();
      setMessage("Saved.");
      onSaved?.();
      return true;
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
      return false;
    } finally {
      setBusy(false);
    }
  };

  return { settings: settings.data, loadError: settings.error, busy, message, error, run };
}

export function FormFooter({
  busy,
  label,
  disabled,
  message,
  error,
  children,
}: {
  busy: boolean;
  label: string;
  disabled?: boolean;
  message: string | null;
  error: string | null;
  children?: ReactNode;
}) {
  const canEdit = useCanEdit();
  return (
    <div className="space-y-3">
      {error ? <p className="text-sm break-words text-destructive">{error}</p> : null}
      {message && !error ? <p className="text-sm text-muted-foreground">{message}</p> : null}
      {canEdit ? (
        <div className="flex flex-wrap items-center justify-end gap-2">
          {children}
          <Button type="submit" disabled={busy || disabled}>
            {busy ? <Loader2 className="animate-spin" /> : null} {label}
          </Button>
        </div>
      ) : (
        <p className="text-sm text-muted-foreground">This can only be changed in the desktop app.</p>
      )}
    </div>
  );
}

export function Field({ id, label, help, children }: { id: string; label: string; help?: string; children: ReactNode }) {
  return (
    <div className="space-y-1.5">
      <Label htmlFor={id}>{label}</Label>
      {children}
      {help ? <p className="text-xs text-muted-foreground">{help}</p> : null}
    </div>
  );
}

export function SolarOfThingsForm({ submitLabel = "Save", onSaved, children, verify = false }: FormProps & { verify?: boolean }) {
  const canEdit = useCanEdit();
  const queryClient = useQueryClient();
  const { settings, busy, message, error, run } = useFormSave(onSaved);
  const [userDraft, setUserDraft] = useState<string | null>(null);
  const [password, setPassword] = useState("");
  const [lookupBusy, setLookupBusy] = useState(false);
  const [lookupError, setLookupError] = useState<string | null>(null);
  const [choices, setChoices] = useState<SolarDevice[] | null>(null);
  const [chosen, setChosen] = useState("");
  const userId = userDraft ?? settings?.user_id ?? "";
  const hasSavedLogin = Boolean(settings?.user_id);
  const complete = userId.trim() && (password || hasSavedLogin);
  const currentName = settings?.device_name || settings?.device_id || "";
  const showStation = new Set(choices?.map((device) => device.station_id)).size > 1;
  const label = (device: SolarDevice) => (showStation && device.station_name ? `${device.name || device.id} · ${device.station_name}` : device.name || device.id);

  const finish = async (device: SolarDevice) => {
    const saved = await run(
      {
        user_id: userId.trim(),
        station_id: device.station_id,
        device_id: device.id,
        device_name: device.name,
        time_zone: settings?.time_zone || device.time_zone || DEFAULT_TIME_ZONE,
        password: password || undefined,
      },
      async () => {
        const filled = device.station_id ? await fillSiteFromStation(device.station_id).catch(() => null) : null;
        if (filled) queryClient.setQueryData(APP_SETTINGS_KEY, filled);
        if (verify) {
          await getInverterSnapshot().catch((caught) => {
            throw new Error(`Saved, but Solar Hub couldn't reach the inverter: ${String(caught)}`);
          });
        }
      },
    );
    if (saved) {
      setUserDraft(null);
      setPassword("");
      setChoices(null);
      setChosen("");
    }
  };

  const lookup = async (forceChoice: boolean) => {
    setLookupBusy(true);
    setLookupError(null);
    try {
      const devices = await findSolarDevices(userId, password || undefined, settings?.time_zone);
      const current = devices.find((device) => device.id === settings?.device_id);
      if (devices.length === 1) await finish(devices[0]);
      else if (current && !forceChoice) await finish(current);
      else {
        setChoices(devices);
        setChosen(current?.id ?? "");
      }
    } catch (caught) {
      setLookupError(caught instanceof Error ? caught.message : String(caught));
    } finally {
      setLookupBusy(false);
    }
  };

  const pending = choices?.find((device) => device.id === chosen);

  return (
    <form
      className="space-y-5"
      onSubmit={(event) => {
        event.preventDefault();
        if (pending) void finish(pending);
        else void lookup(false);
      }}
    >
      <fieldset disabled={!canEdit || busy || lookupBusy} className="grid gap-4 disabled:opacity-70 sm:grid-cols-2">
        <Field id="sot-user" label="User ID (email)">
          <Input
            id="sot-user"
            autoComplete="username"
            value={userId}
            onChange={(event) => {
              setUserDraft(event.target.value);
              setChoices(null);
            }}
          />
        </Field>
        <Field id="sot-password" label="Password">
          <Input
            id="sot-password"
            type="password"
            autoComplete="current-password"
            placeholder={hasSavedLogin ? "Saved — leave blank to keep" : "Same as in the Solar of Things app"}
            value={password}
            onChange={(event) => {
              setPassword(event.target.value);
              setChoices(null);
            }}
          />
        </Field>
        {choices ? (
          <Field id="sot-device" label="Inverter" help="This account has more than one inverter. Pick the one to use.">
            <ShadSelect value={chosen} onValueChange={(value) => setChosen(value ?? "")}>
              <SelectTrigger id="sot-device" className="w-full">
                <SelectValue placeholder="Choose an inverter">{pending ? label(pending) : undefined}</SelectValue>
              </SelectTrigger>
              <SelectContent>
                {choices.map((device) => (
                  <SelectItem key={device.id} value={device.id}>
                    {label(device)}
                  </SelectItem>
                ))}
              </SelectContent>
            </ShadSelect>
          </Field>
        ) : hasSavedLogin && currentName ? (
          <Field id="sot-current" label="Inverter">
            <p id="sot-current" className="text-sm break-words">
              {currentName}
            </p>
            {canEdit ? (
              <Button type="button" variant="link" className="h-auto p-0 text-xs" disabled={!complete} onClick={() => void lookup(true)}>
                Choose a different inverter
              </Button>
            ) : null}
          </Field>
        ) : null}
      </fieldset>
      <FormFooter
        busy={busy || lookupBusy}
        label={submitLabel}
        disabled={!complete || (choices !== null && !pending)}
        message={message}
        error={lookupError ?? error}
      >
        {children}
      </FormFooter>
    </form>
  );
}

function parseCoordinate(value: string, limit: number): number | null | undefined {
  const trimmed = value.trim();
  if (trimmed === "") return null;
  const number = Number(trimmed);
  return Number.isFinite(number) && Math.abs(number) <= limit ? number : undefined;
}

export function LocationForm({ submitLabel = "Save", onSaved, children, required = false, showTimeZone = true }: FormProps & { required?: boolean; showTimeZone?: boolean }) {
  const canEdit = useCanEdit();
  const { settings, busy, message, error, run } = useFormSave(onSaved);
  const [draft, setDraft] = useState<{ latitude: string; longitude: string; time_zone: string } | null>(null);
  const form = draft ?? {
    latitude: settings?.latitude != null ? String(settings.latitude) : "",
    longitude: settings?.longitude != null ? String(settings.longitude) : "",
    time_zone: settings?.time_zone || DEFAULT_TIME_ZONE,
  };
  const set = (patch: Partial<typeof form>) => setDraft({ ...form, ...patch });
  const latitude = parseCoordinate(form.latitude, 90);
  const longitude = parseCoordinate(form.longitude, 180);
  const invalid = latitude === undefined || longitude === undefined || (latitude === null) !== (longitude === null);
  const missing = required && (latitude == null || longitude == null);

  const setLatitude = (value: string) => {
    const pasted = value.split(",").map((part) => part.trim());
    if (pasted.length === 2) set({ latitude: pasted[0], longitude: pasted[1] });
    else set({ latitude: value });
  };

  const submit = async () => {
    if (invalid || latitude === undefined || longitude === undefined) return;
    if (await run({ latitude, longitude, time_zone: form.time_zone })) setDraft(null);
  };

  return (
    <form
      className="space-y-5"
      onSubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      <fieldset disabled={!canEdit || busy} className="grid gap-4 disabled:opacity-70 sm:grid-cols-2">
        <Field id="latitude" label="Latitude">
          <Input id="latitude" inputMode="decimal" placeholder="31.5204" value={form.latitude} onChange={(event) => setLatitude(event.target.value)} />
        </Field>
        <Field id="longitude" label="Longitude">
          <Input id="longitude" inputMode="decimal" placeholder="74.3587" value={form.longitude} onChange={(event) => set({ longitude: event.target.value })} />
        </Field>
        <p className="text-xs text-muted-foreground sm:col-span-2">
          In Google Maps, right-click your house and click the numbers at the top to copy them, then paste both into Latitude.
        </p>
        {showTimeZone ? (
          <Field id="time-zone" label="Time zone">
            <Select id="time-zone" value={form.time_zone} onChange={(event) => set({ time_zone: event.target.value })}>
              {timeZoneOptions(form.time_zone).map((timeZone) => (
                <option key={timeZone} value={timeZone}>
                  {timeZone}
                </option>
              ))}
            </Select>
          </Field>
        ) : null}
      </fieldset>
      {invalid ? <p className="text-sm text-destructive">Enter both numbers: latitude −90 to 90, longitude −180 to 180.</p> : null}
      <FormFooter busy={busy} label={submitLabel} disabled={invalid || missing} message={message} error={error}>
        {children}
      </FormFooter>
    </form>
  );
}

export function AiKeysForm({ submitLabel = "Save", onSaved, children, showExtraKeys = false }: FormProps & { showExtraKeys?: boolean }) {
  const canEdit = useCanEdit();
  const { settings, busy, message, error, run } = useFormSave(onSaved);
  const [groq, setGroq] = useState("");
  const [gemini, setGemini] = useState("");
  const [nodeDraft, setNodeDraft] = useState<string | null>(null);
  const showNode = showExtraKeys && isDesktop;
  const hasGemini = Boolean(gemini.trim()) || Boolean(settings?.has_gemini_api_key);

  const submit = async () => {
    const node_path = showNode && nodeDraft !== null ? nodeDraft : undefined;
    if (await run({ groq_api_key: groq || undefined, gemini_api_key: gemini || undefined, node_path })) {
      setGroq("");
      setGemini("");
      setNodeDraft(null);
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
      <fieldset disabled={!canEdit || busy} className="grid gap-4 disabled:opacity-70 sm:grid-cols-2">
        <Field id="groq-key" label="Groq API key" help="Free at console.groq.com. Tried first.">
          <Input
            id="groq-key"
            type="password"
            autoComplete="off"
            placeholder={settings?.has_groq_api_key ? "Saved — leave blank to keep" : "gsk_…"}
            value={groq}
            onChange={(event) => setGroq(event.target.value)}
          />
        </Field>
        <Field id="gemini-key" label="Gemini API key" help={hasGemini ? "Used when Groq is busy." : "Needed for the AI. Used when Groq is busy."}>
          <Input
            id="gemini-key"
            type="password"
            autoComplete="off"
            placeholder={settings?.has_gemini_api_key ? "Saved — leave blank to keep" : "AIza…"}
            value={gemini}
            onChange={(event) => setGemini(event.target.value)}
          />
        </Field>
        {showExtraKeys && isDesktop ? <ExtraGroqKeys /> : null}
        {showNode ? (
          <Field id="node-path" label="Node.js location" help="The AI runs on Node.js. Leave blank to find it automatically.">
            <Input
              id="node-path"
              autoComplete="off"
              placeholder="/opt/homebrew/bin/node"
              value={nodeDraft ?? settings?.node_path ?? ""}
              onChange={(event) => setNodeDraft(event.target.value)}
            />
          </Field>
        ) : null}
      </fieldset>
      <FormFooter busy={busy} label={submitLabel} disabled={!hasGemini} message={message} error={error}>
        {children}
      </FormFooter>
    </form>
  );
}
