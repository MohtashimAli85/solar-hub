import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader } from "@/components/ui/card";
import { Input, Label, Select } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { isDesktop, isPhoneOnItsOwn } from "@/lib/transport";
import type { AutomationConfig } from "@/lib/types";
import { cn } from "@/lib/utils";
import { ChevronDown } from "lucide-react";
import { Skeleton } from "@/components/ui/skeleton";
import { useInverterSettings } from "@/hooks/useInverterSettings";
import { hourLabel, SectionTitle } from "./shared";

function ChargerSourceRow() {
  const { settings, isLoading } = useInverterSettings();
  if (isLoading) return <Skeleton className="h-5 w-3/4" />;
  if (!settings) return <p className="text-micro text-muted-foreground">Charger source: not read yet.</p>;
  const value = settings.charger_source_priority_value;
  const effect =
    value === 0 ? " · the grid is not charging the battery" : value === 1 ? " · 1 means the grid is charging the battery" : "";
  return (
    <p className="text-micro text-muted-foreground">
      Charger source: <span className="text-foreground">{settings.charger_source_priority}</span>
      {value != null ? ` (${value})` : ""}
      {effect}
    </p>
  );
}

type NumericKey =
  | "check_interval_minutes"
  | "min_soc_percent"
  | "day_low_soc"
  | "sunrise_buffer_hours"
  | "oven_boost_amps"
  | "smart_load_drain_amps"
  | "smart_load_drain_minutes"
  | "grid_charge_max_soc";
type TuningKey =
  | NumericKey
  | "night_start_hour"
  | "notifications_enabled"
  | "grid_charge_enabled"
  | "avoid_grid_charge_peak"
  | "peak_start_hour"
  | "peak_end_hour";
type Tuning = Pick<AutomationConfig, TuningKey>;

const RANGES: Record<NumericKey, { min: number; max: number }> = {
  check_interval_minutes: { min: 1, max: 240 },
  min_soc_percent: { min: 0, max: 100 },
  day_low_soc: { min: 0, max: 100 },
  sunrise_buffer_hours: { min: 0, max: 6 },
  oven_boost_amps: { min: 0, max: 300 },
  smart_load_drain_amps: { min: 0, max: 300 },
  smart_load_drain_minutes: { min: 1, max: 60 },
  grid_charge_max_soc: { min: 20, max: 95 },
};

const NIGHT_START_HOURS = [17, 18, 19, 20, 21, 22, 23];
const ALL_HOURS = Array.from({ length: 24 }, (_, hour) => hour);

function fieldError(key: NumericKey, value: number): string | null {
  const range = RANGES[key];
  if (Number.isNaN(value)) return "Enter a number";
  if (value < range.min || value > range.max) return `${range.min}–${range.max}`;
  return null;
}

function pickTuning(config: AutomationConfig): Tuning {
  return {
    check_interval_minutes: config.check_interval_minutes,
    min_soc_percent: config.min_soc_percent,
    day_low_soc: config.day_low_soc,
    sunrise_buffer_hours: config.sunrise_buffer_hours,
    oven_boost_amps: config.oven_boost_amps,
    smart_load_drain_amps: config.smart_load_drain_amps,
    smart_load_drain_minutes: config.smart_load_drain_minutes,
    grid_charge_max_soc: config.grid_charge_max_soc ?? 50,
    night_start_hour: config.night_start_hour,
    notifications_enabled: config.notifications_enabled,
    grid_charge_enabled: config.grid_charge_enabled ?? false,
    avoid_grid_charge_peak: config.avoid_grid_charge_peak ?? true,
    peak_start_hour: config.peak_start_hour ?? 18,
    peak_end_hour: config.peak_end_hour ?? 22,
  };
}

interface FieldProps {
  id: string;
  label: string;
  help: string;
  value: number;
  step?: number;
  error: string | null;
  onChange: (value: number) => void;
}

function NumberField({ id, label, help, value, step = 1, error, onChange }: FieldProps) {
  return (
    <div className="space-y-1.5">
      <Label htmlFor={id}>{label}</Label>
      <Input
        id={id}
        type="number"
        step={step}
        value={Number.isNaN(value) ? "" : value}
        onChange={(event) => onChange(event.target.valueAsNumber)}
        aria-invalid={error != null}
        className={cn(error && "border-destructive focus-visible:ring-destructive")}
      />
      <p className={cn("text-micro leading-snug", error ? "text-destructive" : "text-muted-foreground")}>{error ?? help}</p>
    </div>
  );
}

interface AutomationSettingsFormProps {
  config: AutomationConfig;
  saving: boolean;
  testing: boolean;
  onSave: (config: AutomationConfig) => void;
  onTestNotification: () => void;
}

export function AutomationSettingsForm({ config, saving, testing, onSave, onTestNotification }: AutomationSettingsFormProps) {
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<Tuning | null>(null);
  const saved = pickTuning(config);
  const form = draft ?? saved;
  const set = <K extends TuningKey>(key: K, value: Tuning[K]) => setDraft({ ...form, [key]: value });

  const errors = Object.fromEntries(
    (Object.keys(RANGES) as NumericKey[]).map((key) => [key, fieldError(key, form[key])]),
  ) as Record<NumericKey, string | null>;
  const hasErrors = Object.values(errors).some(Boolean) || form.day_low_soc < form.min_soc_percent;
  const dirty = draft != null && JSON.stringify(draft) !== JSON.stringify(saved);

  const save = () => {
    if (hasErrors || !draft) return;
    onSave({ ...config, ...draft });
    setDraft(null);
  };

  return (
    <Card>
      <CardHeader>
        <button
          type="button"
          onClick={() => setOpen((value) => !value)}
          aria-expanded={open}
          className="flex w-full items-center justify-between gap-3 text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring rounded-md"
        >
          <SectionTitle eyebrow="Tuning" title="When nights start and how low the battery may go" />
          <ChevronDown className={cn("size-4 shrink-0 text-muted-foreground transition-transform", open && "rotate-180")} />
        </button>
      </CardHeader>
      {open ? (
        <CardContent className="space-y-5">
          <div className="grid gap-5 sm:grid-cols-2 lg:grid-cols-3">
            <div className="space-y-1.5">
              <Label htmlFor="night-start">Usual night start</Label>
              <Select
                id="night-start"
                value={form.night_start_hour}
                onChange={(event) => set("night_start_hour", Number(event.target.value))}
              >
                {NIGHT_START_HOURS.map((hour) => (
                  <option key={hour} value={hour}>
                    {hourLabel(hour)}
                  </option>
                ))}
              </Select>
              <p className="text-micro leading-snug text-muted-foreground">
                The battery plan normally starts here. From sunset the agent may start earlier, when the battery is at least 60%
                and waiting would leave charge unused by sunrise. Smart load and the oven boost still follow this time.
              </p>
            </div>
            <NumberField
              id="sunrise-buffer"
              label="Sunrise buffer (hours)"
              help="Extra time after sunrise before the panels can carry the house. The night plan stays on battery until then; the day rule (SBG unless there's no sun) starts after it."
              value={form.sunrise_buffer_hours}
              step={0.5}
              error={errors.sunrise_buffer_hours}
              onChange={(value) => set("sunrise_buffer_hours", value)}
            />
            <NumberField
              id="floor"
              label="Floor (%)"
              help="Hard minimum. The agent's reserve never goes below this."
              value={form.min_soc_percent}
              error={errors.min_soc_percent}
              onChange={(value) => set("min_soc_percent", value)}
            />
            <NumberField
              id="day-low-soc"
              label="Lowest battery in the day (%)"
              help="For the hotplate, geyser and scooter: the battery may go this low in the day only if the afternoon sun fills it again. Not below the floor."
              value={form.day_low_soc}
              error={errors.day_low_soc ?? (form.day_low_soc < form.min_soc_percent ? "Not below the floor" : null)}
              onChange={(value) => set("day_low_soc", value)}
            />
            <NumberField
              id="oven-boost"
              label="Oven boost above (A)"
              help="At night in Solar mode with no sun, a load this big (in battery amps) runs from the battery for 3 min with smart load off (so the oven can run), then back to Solar. Up to 4 a night, never below tonight's reserve. 0 = off."
              value={form.oven_boost_amps}
              error={errors.oven_boost_amps}
              onChange={(value) => set("oven_boost_amps", value)}
            />
            <NumberField
              id="smart-load-amps"
              label="Smart load on above (A)"
              help="At night, smart load goes on (heavy loads cut) only when the battery drain stays at or above this. A light night never turns it on. 0 = never."
              value={form.smart_load_drain_amps}
              error={errors.smart_load_drain_amps}
              onChange={(value) => set("smart_load_drain_amps", value)}
            />
            <NumberField
              id="smart-load-minutes"
              label="…for at least (minutes)"
              help="How long the drain has to stay high first, so a few minutes of oven or kettle don't count."
              value={form.smart_load_drain_minutes}
              error={errors.smart_load_drain_minutes}
              onChange={(value) => set("smart_load_drain_minutes", value)}
            />
            <NumberField
              id="interval"
              label="Check interval (minutes)"
              help="How often the app looks when the agent hasn't asked for a sooner check."
              value={form.check_interval_minutes}
              error={errors.check_interval_minutes}
              onChange={(value) => set("check_interval_minutes", value)}
            />
          </div>

          <div className="space-y-3 rounded-lg border border-border px-3 py-2.5">
            <SectionTitle title="Charging from the grid" />
            <div className="flex items-start justify-between gap-3">
              <div className="min-w-0">
                <Label htmlFor="grid-charge">Charge the battery from the grid</Label>
                <p className="text-micro text-muted-foreground">
                  The sun is always the main source. The grid charges only when the battery is too low to ride out the longest recent evening or night outage and the sun can't fix it in time.
                </p>
              </div>
              <Switch id="grid-charge" checked={form.grid_charge_enabled} onCheckedChange={(value) => set("grid_charge_enabled", value)} />
            </div>
            <div className="flex items-start justify-between gap-3">
              <div className="min-w-0">
                <Label htmlFor="avoid-peak">Avoid grid charging in peak hours</Label>
                <p className="text-micro text-muted-foreground">
                  6–10 PM is LESCO's usual winter peak, but it is unverified. Check your bill and edit the window. Inside it the
                  battery is still charged when it is within 5 points of the floor.
                </p>
              </div>
              <Switch id="avoid-peak" checked={form.avoid_grid_charge_peak} onCheckedChange={(value) => set("avoid_grid_charge_peak", value)} />
            </div>
            {form.avoid_grid_charge_peak ? (
              <div className="grid gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <Label htmlFor="peak-start">Peak starts</Label>
                  <Select id="peak-start" value={form.peak_start_hour} onChange={(event) => set("peak_start_hour", Number(event.target.value))}>
                    {ALL_HOURS.map((hour) => (
                      <option key={hour} value={hour}>
                        {hourLabel(hour)}
                      </option>
                    ))}
                  </Select>
                </div>
                <div className="space-y-1.5">
                  <Label htmlFor="peak-end">Peak ends</Label>
                  <Select id="peak-end" value={form.peak_end_hour} onChange={(event) => set("peak_end_hour", Number(event.target.value))}>
                    {ALL_HOURS.map((hour) => (
                      <option key={hour} value={hour}>
                        {hourLabel(hour)}
                      </option>
                    ))}
                  </Select>
                </div>
              </div>
            ) : null}
            <NumberField
              id="grid-charge-max"
              label="Charge only up to (%)"
              help="The grid never charges the battery above this. The sun does the rest."
              value={form.grid_charge_max_soc}
              error={errors.grid_charge_max_soc}
              onChange={(value) => set("grid_charge_max_soc", value)}
            />
            <ChargerSourceRow />
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border px-3 py-2.5">
            <div>
              <Label htmlFor="notifications">Notifications</Label>
              <p className="text-micro text-muted-foreground">Banners for every switch, plus battery and grid alerts.</p>
            </div>
            <div className="flex items-center gap-3">
              {isDesktop || isPhoneOnItsOwn() ? (
                <Button variant="ghost" size="sm" onClick={onTestNotification} disabled={testing}>
                  Send test
                </Button>
              ) : null}
              <Switch
                id="notifications"
                checked={form.notifications_enabled}
                onCheckedChange={(value) => set("notifications_enabled", value)}
              />
            </div>
          </div>

          {dirty ? (
            <div className="sticky bottom-0 -mx-4 -mb-4 sm:-mx-5 sm:-mb-5 flex flex-wrap items-center justify-between gap-x-3 gap-y-2 rounded-b-lg border-t border-border bg-card/95 px-4 sm:px-5 py-3 backdrop-blur">
              <p className="text-sm text-muted-foreground">{hasErrors ? "Fix the highlighted fields to save." : "You have unsaved changes."}</p>
              <div className="flex gap-2">
                <Button variant="outline" size="sm" onClick={() => setDraft(null)}>
                  Discard
                </Button>
                <Button size="sm" onClick={save} disabled={hasErrors || saving}>
                  {saving ? "Saving…" : "Save changes"}
                </Button>
              </div>
            </div>
          ) : null}
        </CardContent>
      ) : null}
    </Card>
  );
}
