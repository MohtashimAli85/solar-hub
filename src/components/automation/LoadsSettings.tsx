import { useState, type ReactNode } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader } from "@/components/ui/card";
import { Input, Label } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { SaveBar, SetupAccordion, type SetupState } from "@/components/devices/SetupAccordion";
import { useGeyserBoost, useGeyserTopups } from "@/hooks/useAutomation";
import { readScooterNow } from "@/lib/tauri";
import type { AutomationConfig, GeyserBoost } from "@/lib/types";
import { GeyserRemotePanel } from "./GeyserRemotePanel";
import { cn } from "@/lib/utils";
import { ChevronDown } from "lucide-react";
import { clock, SectionTitle } from "./shared";
import { HourField, NumberField, rangeError } from "./WaterTankSettings";

type Range = { min: number; max: number };

function useDraft<T extends object>(saved: T) {
  const [draft, setDraft] = useState<T | null>(null);
  const form = draft ?? saved;
  return {
    form,
    set: <K extends keyof T>(key: K, value: T[K]) => setDraft({ ...form, [key]: value }),
    dirty: draft != null && JSON.stringify(draft) !== JSON.stringify(saved),
    draft,
    reset: () => setDraft(null),
  };
}

export function SettingsCard({
  eyebrow,
  title,
  dirty,
  hasErrors,
  saving,
  onDiscard,
  onSave,
  children,
}: {
  eyebrow: string;
  title: string;
  dirty: boolean;
  hasErrors: boolean;
  saving: boolean;
  onDiscard: () => void;
  onSave: () => void;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  return (
    <Card>
      <CardHeader>
        <button
          type="button"
          onClick={() => setOpen((value) => !value)}
          aria-expanded={open}
          className="flex min-w-0 items-center justify-between gap-3 text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring rounded-md"
        >
          <SectionTitle eyebrow={eyebrow} title={title} />
          <ChevronDown className={cn("size-4 shrink-0 text-muted-foreground transition-transform", open && "rotate-180")} />
        </button>
      </CardHeader>
      {open ? (
        <CardContent className="space-y-5">
          {children}
          {dirty ? (
            <SaveBar hasErrors={hasErrors} saving={saving} onDiscard={onDiscard} onSave={onSave} className="-mx-4 -mb-4 sm:-mx-5 sm:-mb-5" />
          ) : null}
        </CardContent>
      ) : null}
    </Card>
  );
}

function SwitchRow({
  id,
  label,
  help,
  checked,
  disabled,
  onChange,
}: {
  id: string;
  label: string;
  help: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (value: boolean) => void;
}) {
  return (
    <div className="flex items-center justify-between gap-3 rounded-lg border border-border px-3 py-2.5">
      <div className="min-w-0">
        <Label htmlFor={id}>{label}</Label>
        <p className="text-micro text-muted-foreground">{help}</p>
      </div>
      <Switch id={id} checked={checked} disabled={disabled} onCheckedChange={onChange} />
    </div>
  );
}

function TextField({
  id,
  label,
  help,
  value,
  placeholder,
  onChange,
}: {
  id: string;
  label: string;
  help: string;
  value: string;
  placeholder?: string;
  onChange: (value: string) => void;
}) {
  return (
    <div className="space-y-1.5">
      <Label htmlFor={id}>{label}</Label>
      <Input id={id} value={value} placeholder={placeholder} onChange={(event) => onChange(event.target.value)} />
      <p className="text-micro leading-snug text-muted-foreground">{help}</p>
    </div>
  );
}

export interface SettingsProps {
  config: AutomationConfig;
  saving: boolean;
  onSave: (config: AutomationConfig) => void;
}

export type LoadSettingsProps = SettingsProps & SetupState;

type GeyserForm = Pick<
  AutomationConfig,
  | "geyser_start_hour"
  | "geyser_end_hour"
  | "geyser_daily_on"
  | "geyser_daily_on_hour"
  | "geyser_low_watts"
  | "geyser_high_watts"
  | "geyser_daily_kwh"
  | "geyser_tank_litres"
  | "geyser_winter_only"
  | "geyser_esp32_host"
  | "geyser_auto_control"
  | "geyser_first_weekdays"
  | "geyser_first_below_c"
>;

const GEYSER_RANGES = {
  geyser_low_watts: { min: 100, max: 5_000 },
  geyser_high_watts: { min: 100, max: 5_000 },
  geyser_daily_kwh: { min: 0.5, max: 20 },
  geyser_tank_litres: { min: 10, max: 500 },
  geyser_first_below_c: { min: -20, max: 40 },
} satisfies Record<string, Range>;

export function GeyserSettings({ config, saving, onSave, open, onOpenChange }: LoadSettingsProps) {
  const saved: GeyserForm = {
    geyser_start_hour: config.geyser_start_hour,
    geyser_end_hour: config.geyser_end_hour,
    geyser_daily_on: config.geyser_daily_on,
    geyser_daily_on_hour: config.geyser_daily_on_hour,
    geyser_low_watts: config.geyser_low_watts,
    geyser_high_watts: config.geyser_high_watts,
    geyser_daily_kwh: config.geyser_daily_kwh,
    geyser_tank_litres: config.geyser_tank_litres,
    geyser_winter_only: config.geyser_winter_only,
    geyser_esp32_host: config.geyser_esp32_host,
    geyser_auto_control: config.geyser_auto_control,
    geyser_first_weekdays: config.geyser_first_weekdays,
    geyser_first_below_c: config.geyser_first_below_c,
  };
  const { form, set, dirty, draft, reset } = useDraft(saved);
  const errors = {
    geyser_low_watts: rangeError(GEYSER_RANGES.geyser_low_watts, form.geyser_low_watts),
    geyser_high_watts: rangeError(GEYSER_RANGES.geyser_high_watts, form.geyser_high_watts),
    geyser_daily_kwh: rangeError(GEYSER_RANGES.geyser_daily_kwh, form.geyser_daily_kwh),
    geyser_tank_litres: rangeError(GEYSER_RANGES.geyser_tank_litres, form.geyser_tank_litres),
    geyser_first_below_c: rangeError(GEYSER_RANGES.geyser_first_below_c, form.geyser_first_below_c),
  };
  const { boost, save: saveBoost, saving: savingBoost } = useGeyserBoost();
  const [boostDraft, setBoostDraft] = useState<GeyserBoost | null>(null);
  const boostForm = boostDraft ?? boost;
  const boostDirty = boostDraft != null && JSON.stringify(boostDraft) !== JSON.stringify(boost);
  const boostError = boostForm ? rangeError(GEYSER_RANGES.geyser_first_below_c, boostForm.below_c) : null;
  const hasErrors = Object.values(errors).some(Boolean) || boostError != null;
  const hasHost = form.geyser_esp32_host.trim() !== "";

  return (
    <SetupAccordion
      anchor="devices.geyser.setup"
      open={open}
      onOpenChange={onOpenChange}
      dirty={dirty || boostDirty}
      hasErrors={hasErrors}
      saving={saving || savingBoost}
      onDiscard={() => {
        reset();
        setBoostDraft(null);
      }}
      onSave={() => {
        if (hasErrors) return;
        if (draft) onSave({ ...config, ...draft, geyser_auto_control: draft.geyser_auto_control && draft.geyser_esp32_host.trim() !== "" });
        if (boostDirty && boostDraft) saveBoost(boostDraft);
        reset();
        setBoostDraft(null);
      }}
    >
      <SwitchRow
        id="geyser-winter-only"
        label="Winter only"
        help="November to February the geyser heats every day by fixed rules: on a sunny day it runs on the sun at 800, 1200 or 2000 W as soon as there are 800 W to spare; on a cloudy day it uses 800 W only, after the battery, which fills first. If the water isn't hot by sunset, it heats on the grid at 800 W before morning (never from the battery). The rest of the year the app leaves it alone."
        checked={form.geyser_winter_only}
        onChange={(value) => set("geyser_winter_only", value)}
      />
      <div className="grid gap-5 @lg:grid-cols-2 @3xl:grid-cols-4">
        <NumberField
          id="geyser-kwh"
          label="Energy to heat it (kWh)"
          help="A planning estimate only: heating never stops when it is reached. The card shows what it really used when the thermostat cut out."
          value={form.geyser_daily_kwh}
          error={errors.geyser_daily_kwh}
          onChange={(value) => set("geyser_daily_kwh", value)}
        />
        <NumberField
          id="geyser-litres"
          label="Tank size (litres)"
          help="Used to work out how long heating takes."
          value={form.geyser_tank_litres}
          error={errors.geyser_tank_litres}
          onChange={(value) => set("geyser_tank_litres", value)}
        />
        <NumberField
          id="geyser-low"
          label="Small element (W)"
          help="One switch on its own."
          value={form.geyser_low_watts}
          error={errors.geyser_low_watts}
          onChange={(value) => set("geyser_low_watts", value)}
        />
        <NumberField
          id="geyser-high"
          label="Large element (W)"
          help="The other switch. Both together is the full power."
          value={form.geyser_high_watts}
          error={errors.geyser_high_watts}
          onChange={(value) => set("geyser_high_watts", value)}
        />
      </div>

      <div className="space-y-3">
        <SectionTitle eyebrow="ESP32" title="Let the app press the remote's buttons" />
        <TextField
          id="geyser-host"
          label="ESP32 address"
          help="geyser.local, or its IP. Leave empty for reminders only."
          placeholder="192.168.1.100"
          value={form.geyser_esp32_host}
          onChange={(value) => set("geyser_esp32_host", value)}
        />
        <SwitchRow
          id="geyser-auto"
          label="Switch the geyser automatically"
          help="Leave the geyser switched on: the app heats at 800, 1200 or 2000 W on sunny days and 800 W on cloudy days, and stops it by toggling the elements as the plan says, never pressing On/Off, with a notification for every press. Each press is checked against the house load; if the geyser doesn't respond, it goes back to reminders for the day. Not in dry run."
          checked={form.geyser_auto_control && hasHost}
          disabled={!hasHost}
          onChange={(value) => set("geyser_auto_control", value)}
        />
        <GeyserTopUps enabled={hasHost && form.geyser_auto_control} />
        {boostForm ? (
          <>
            <SwitchRow
              id="geyser-boost"
              label="Cold morning boost"
              help="15 minutes on the grid, around 4 AM and 6 AM. If the grid is usually off at 4 AM, the first one runs before it goes off."
              checked={boostForm.enabled}
              disabled={!hasHost || !form.geyser_auto_control}
              onChange={(value) => setBoostDraft({ ...boostForm, enabled: value })}
            />
            <div className="max-w-xs">
              <NumberField
                id="geyser-boost-below"
                label="Only when the night is colder than (°C)"
                help="Warmer nights are skipped."
                value={boostForm.below_c}
                error={boostError}
                onChange={(value) => setBoostDraft({ ...boostForm, below_c: value })}
              />
            </div>
          </>
        ) : null}
        {config.geyser_esp32_host ? (
          <div className="space-y-2">
            <p className="text-micro text-muted-foreground">Test buttons. Each press toggles, so look at the geyser before and after.</p>
            <GeyserRemotePanel />
          </div>
        ) : (
          <p className="text-micro text-muted-foreground">Save an address to test the remote's buttons.</p>
        )}
      </div>
    </SetupAccordion>
  );
}

function GeyserTopUps({ enabled }: { enabled: boolean }) {
  const { topups, set } = useGeyserTopups();
  if (!topups) return null;
  return (
    <>
      <SwitchRow
        id="geyser-sun-topup"
        label="Late sun top-up"
        help="From 3:15 PM, once the water is hot, heat once more at 800 W on spare sun while the battery is full. Stops when the sun fades."
        checked={topups.sun}
        disabled={!enabled}
        onChange={(value) => set({ sun: value })}
      />
      <SwitchRow
        id="geyser-evening-topup"
        label="Evening grid top-up"
        help="From 9:30 to 10:45 PM heat at 800 W on the grid in Solar mode, never the battery, so the water is warmer in the morning."
        checked={topups.evening}
        disabled={!enabled}
        onChange={(value) => set({ evening: value })}
      />
    </>
  );
}

type HotplateForm = Pick<
  AutomationConfig,
  | "hotplate_watts"
  | "hotplate_hours"
  | "hotplate_start_hour"
  | "hotplate_end_hour"
  | "hotplate_every_days"
>;

const HOTPLATE_RANGES = {
  hotplate_watts: { min: 100, max: 5_000 },
  hotplate_hours: { min: 0.5, max: 6 },
  hotplate_every_days: { min: 1, max: 7 },
} satisfies Record<string, Range>;

export function HotplateSettings({ config, saving, onSave, open, onOpenChange }: LoadSettingsProps) {
  const saved: HotplateForm = {
    hotplate_watts: config.hotplate_watts,
    hotplate_hours: config.hotplate_hours,
    hotplate_start_hour: config.hotplate_start_hour,
    hotplate_end_hour: config.hotplate_end_hour,
    hotplate_every_days: config.hotplate_every_days,
  };
  const { form, set, dirty, draft, reset } = useDraft(saved);
  const errors = {
    hotplate_watts: rangeError(HOTPLATE_RANGES.hotplate_watts, form.hotplate_watts),
    hotplate_hours: rangeError(HOTPLATE_RANGES.hotplate_hours, form.hotplate_hours),
    hotplate_every_days: rangeError(HOTPLATE_RANGES.hotplate_every_days, form.hotplate_every_days),
  };
  const hoursProblem = form.hotplate_end_hour <= form.hotplate_start_hour ? "End must be after start" : null;
  const hasErrors = Object.values(errors).some(Boolean) || hoursProblem != null;

  return (
    <SetupAccordion
      anchor="devices.hotplate.setup"
      open={open}
      onOpenChange={onOpenChange}
      dirty={dirty}
      hasErrors={hasErrors}
      saving={saving}
      onDiscard={reset}
      onSave={() => {
        if (hasErrors || !draft) return;
        onSave({ ...config, ...draft });
        reset();
      }}
    >
      <div className="grid gap-5 @lg:grid-cols-2 @3xl:grid-cols-3">
        <NumberField
          id="hotplate-watts"
          label="Usual level (W)"
          help="What you mostly cook at. It runs 100–2200 W."
          value={form.hotplate_watts}
          error={errors.hotplate_watts}
          onChange={(value) => set("hotplate_watts", value)}
        />
        <NumberField
          id="hotplate-hours"
          label="A session (hours)"
          help="How long cooking usually takes."
          value={form.hotplate_hours}
          error={errors.hotplate_hours}
          onChange={(value) => set("hotplate_hours", value)}
        />
        <NumberField
          id="hotplate-every"
          label="Cook every (days)"
          help="2 = every other day, counted from the last time you said yes."
          value={form.hotplate_every_days}
          error={errors.hotplate_every_days}
          onChange={(value) => set("hotplate_every_days", value)}
        />
        <HourField
          id="hotplate-start"
          label="Cooking from"
          help="The app asks about the hotplate only in these hours."
          value={form.hotplate_start_hour}
          onChange={(value) => set("hotplate_start_hour", value)}
        />
        <HourField
          id="hotplate-end"
          label="Cooking until"
          help="A planned session ends by then."
          value={form.hotplate_end_hour}
          onChange={(value) => set("hotplate_end_hour", value)}
        />
      </div>
      {hoursProblem ? <p className="text-sm text-destructive">{hoursProblem}</p> : null}
    </SetupAccordion>
  );
}

type ScooterForm = Pick<
  AutomationConfig,
  | "ev_battery_kwh"
  | "ev_charger_watts"
  | "ev_daily_use_pct"
  | "ev_ble_name"
  | "ev_ble_mac"
  | "ev_power_cycle_reads"
  | "ev_daily_check"
  | "ev_check_minute"
  | "ev_no_charge_above_pct"
  | "ev_remind_minutes"
>;

const SCOOTER_RANGES = {
  ev_battery_kwh: { min: 0.2, max: 100 },
  ev_charger_watts: { min: 100, max: 10_000 },
  ev_daily_use_pct: { min: 1, max: 100 },
  ev_no_charge_above_pct: { min: 0, max: 100 },
  ev_remind_minutes: { min: 5, max: 120 },
} satisfies Record<string, Range>;

function minuteToTime(minute: number): string {
  return `${String(Math.floor(minute / 60)).padStart(2, "0")}:${String(minute % 60).padStart(2, "0")}`;
}

function timeToMinute(text: string): number | null {
  const [hours, minutes] = text.split(":").map(Number);
  return Number.isFinite(hours) && Number.isFinite(minutes) ? hours * 60 + minutes : null;
}

function ScooterTest() {
  const queryClient = useQueryClient();
  const test = useMutation({
    mutationFn: () => readScooterNow(true),
    onSettled: () => queryClient.invalidateQueries({ queryKey: ["automation", "status"] }),
  });
  const reading = test.data;
  return (
    <div className="space-y-2 rounded-lg border border-border p-3">
      <p className="text-sm">
        Stand next to the scooter. This switches it <strong>on</strong>, reads the charge, then switches it <strong>off</strong>. Check that
        it really goes off before turning on live reads below.
      </p>
      <Button size="sm" variant="outline" onClick={() => test.mutate()} disabled={test.isPending}>
        {test.isPending ? "Testing… (about 20 s)" : "Test on → read → off"}
      </Button>
      {reading ? (
        <div className="space-y-0.5 text-xs tabular-nums text-muted-foreground">
          <p>
            {reading.soc != null ? `${reading.soc.toFixed(1)}%` : "No live charge in the frames"} at {clock(reading.read_at)} · OFF{" "}
            {reading.off_sent ? "sent" : "not sent"}
          </p>
          <p>
            State bytes: before {reading.state_before ?? "–"} · on {reading.state_on ?? "–"} · after {reading.state_after ?? "–"}
          </p>
        </div>
      ) : null}
      {test.error ? <p className="text-sm text-destructive">{String(test.error)}</p> : null}
    </div>
  );
}

export function ScooterSettings({ config, saving, onSave, open, onOpenChange }: LoadSettingsProps) {
  const saved: ScooterForm = {
    ev_battery_kwh: config.ev_battery_kwh,
    ev_charger_watts: config.ev_charger_watts,
    ev_daily_use_pct: config.ev_daily_use_pct,
    ev_ble_name: config.ev_ble_name,
    ev_ble_mac: config.ev_ble_mac,
    ev_power_cycle_reads: config.ev_power_cycle_reads,
    ev_daily_check: config.ev_daily_check,
    ev_check_minute: config.ev_check_minute,
    ev_no_charge_above_pct: config.ev_no_charge_above_pct,
    ev_remind_minutes: config.ev_remind_minutes,
  };
  const { form, set, dirty, draft, reset } = useDraft(saved);
  const errors = {
    ev_battery_kwh: rangeError(SCOOTER_RANGES.ev_battery_kwh, form.ev_battery_kwh),
    ev_charger_watts: rangeError(SCOOTER_RANGES.ev_charger_watts, form.ev_charger_watts),
    ev_daily_use_pct: rangeError(SCOOTER_RANGES.ev_daily_use_pct, form.ev_daily_use_pct),
    ev_no_charge_above_pct: rangeError(SCOOTER_RANGES.ev_no_charge_above_pct, form.ev_no_charge_above_pct),
    ev_remind_minutes: rangeError(SCOOTER_RANGES.ev_remind_minutes, form.ev_remind_minutes),
  };
  const nameProblem = form.ev_ble_name.trim() === "" ? "Enter the scooter's Bluetooth name" : null;
  const timeProblem = form.ev_check_minute < 360 || form.ev_check_minute > 960 ? "Pick a time between 6 AM and 4 PM" : null;
  const hasErrors = Object.values(errors).some(Boolean) || nameProblem != null || (form.ev_daily_check && timeProblem != null);

  return (
    <SetupAccordion
      anchor="devices.scooter.setup"
      open={open}
      onOpenChange={onOpenChange}
      dirty={dirty}
      hasErrors={hasErrors}
      saving={saving}
      onDiscard={reset}
      onSave={() => {
        if (hasErrors || !draft) return;
        onSave({ ...config, ...draft });
        reset();
      }}
    >
      <div className="grid gap-5 @lg:grid-cols-2 @3xl:grid-cols-3">
        <NumberField
          id="ev-kwh"
          label="Battery (kWh)"
          help="Yadea T5L: 72 V 30 Ah ≈ 2.16 kWh."
          value={form.ev_battery_kwh}
          error={errors.ev_battery_kwh}
          onChange={(value) => set("ev_battery_kwh", value)}
        />
        <NumberField
          id="ev-charger"
          label="Charger (W)"
          help="What the charger draws from the house."
          value={form.ev_charger_watts}
          error={errors.ev_charger_watts}
          onChange={(value) => set("ev_charger_watts", value)}
        />
        <NumberField
          id="ev-daily"
          label="A day's riding (%)"
          help="How much of the battery a normal day uses."
          value={form.ev_daily_use_pct}
          error={errors.ev_daily_use_pct}
          onChange={(value) => set("ev_daily_use_pct", value)}
        />
        <TextField
          id="ev-name"
          label="Bluetooth name"
          help={nameProblem ?? "Shown by the scooter's Bluetooth module."}
          value={form.ev_ble_name}
          onChange={(value) => set("ev_ble_name", value)}
        />
        <TextField
          id="ev-mac"
          label="MAC address (optional)"
          help="Only if reading fails: normally it comes from the module's serial number."
          placeholder="C1:3A:64:07:15:40"
          value={form.ev_ble_mac}
          onChange={(value) => set("ev_ble_mac", value)}
        />
      </div>
      <div className="grid gap-5 @lg:grid-cols-2 @3xl:grid-cols-3">
        <NumberField
          id="ev-threshold"
          label="No charge above (%)"
          help="Above this the scooter only charges when tomorrow looks cloudy and today is sunny."
          value={form.ev_no_charge_above_pct}
          error={errors.ev_no_charge_above_pct}
          onChange={(value) => set("ev_no_charge_above_pct", value)}
        />
        <NumberField
          id="ev-remind"
          label="Remind every (min)"
          help={'How often "plug in the scooter" repeats until it\'s charging.'}
          value={form.ev_remind_minutes}
          error={errors.ev_remind_minutes}
          onChange={(value) => set("ev_remind_minutes", value)}
        />
        <div className="space-y-1.5">
          <Label htmlFor="ev-check-time">Daily check at</Label>
          <Input
            id="ev-check-time"
            type="time"
            disabled={!form.ev_daily_check}
            value={minuteToTime(form.ev_check_minute)}
            onChange={(event) => {
              const minute = timeToMinute(event.target.value);
              if (minute != null) set("ev_check_minute", minute);
            }}
          />
          <p className="text-micro leading-snug text-muted-foreground">
            {timeProblem ?? "Retried twice, 30 min apart, if the scooter isn't near."}
          </p>
        </div>
      </div>
      <SwitchRow
        id="ev-daily"
        label="Read the scooter once a day"
        help="Switches it on for a few seconds (it beeps), reads its %, and switches it off, once a day at the time above."
        checked={form.ev_daily_check}
        onChange={(value) => set("ev_daily_check", value)}
      />
      <SwitchRow
        id="ev-live"
        label="Read a live % while charging"
        help="The scooter only updates its % while switched on, so this switches it on, reads, and switches it off again about once an hour while the charger runs. Without it the app reads the stored % and estimates the charging."
        checked={form.ev_power_cycle_reads}
        onChange={(value) => set("ev_power_cycle_reads", value)}
      />
      <ScooterTest />
    </SetupAccordion>
  );
}
