import { useState } from "react";
import { SettingsCard, type SettingsProps } from "@/components/automation/LoadsSettings";
import { NumberField, rangeError } from "@/components/automation/WaterTankSettings";
import type { AutomationConfig } from "@/lib/types";

type SystemForm = Pick<AutomationConfig, "inverter_max_w" | "pv_array_watts" | "capacity_ah">;

const RANGES = {
  inverter_max_w: { min: 1_000, max: 20_000 },
  pv_array_watts: { min: 0, max: 100_000 },
  capacity_ah: { min: 1, max: 10_000 },
};

export function SystemSettings({
  config,
  saving,
  onSave,
  batteryName,
}: SettingsProps & { batteryName: string | null }) {
  const saved: SystemForm = {
    inverter_max_w: config.inverter_max_w,
    pv_array_watts: config.pv_array_watts,
    capacity_ah: config.capacity_ah,
  };
  const [draft, setDraft] = useState<SystemForm | null>(null);
  const form = draft ?? saved;
  const set = <K extends keyof SystemForm>(key: K, value: SystemForm[K]) => setDraft({ ...form, [key]: value });
  const errors = {
    inverter_max_w: rangeError(RANGES.inverter_max_w, form.inverter_max_w),
    pv_array_watts: rangeError(RANGES.pv_array_watts, form.pv_array_watts),
    capacity_ah: rangeError(RANGES.capacity_ah, form.capacity_ah),
  };
  const hasErrors = Object.values(errors).some(Boolean);
  const dirty = draft != null && JSON.stringify(draft) !== JSON.stringify(saved);

  return (
    <SettingsCard
      eyebrow="Inverter and battery"
      title="What the system can do"
      dirty={dirty}
      hasErrors={hasErrors}
      saving={saving}
      onDiscard={() => setDraft(null)}
      onSave={() => {
        if (hasErrors || !draft) return;
        onSave({ ...config, ...draft });
        setDraft(null);
      }}
    >
      <div className="grid gap-5 sm:grid-cols-2 lg:grid-cols-3">
        <NumberField
          id="inverter-max"
          label="Inverter's most output (W)"
          help="The geyser only gets what's left under 90% of this, and switches off while a big load like the hotplate is on, so the inverter doesn't trip."
          value={form.inverter_max_w}
          error={errors.inverter_max_w}
          onChange={(value) => set("inverter_max_w", value)}
        />
        <NumberField
          id="pv-array"
          label="PV array (W)"
          help="Panel size, for sharper sun projections. 0 = use the charge current instead."
          value={form.pv_array_watts}
          error={errors.pv_array_watts}
          onChange={(value) => set("pv_array_watts", value)}
        />
        <NumberField
          id="capacity"
          label="Battery capacity (Ah)"
          help="Only used when the battery (BMS) isn't connected."
          value={form.capacity_ah}
          error={errors.capacity_ah}
          onChange={(value) => set("capacity_ah", value)}
        />
      </div>
      <p className="text-micro leading-snug text-muted-foreground">
        The inverter's login is under Settings → Solar of Things. The battery's Bluetooth BMS
        {batteryName ? ` (${batteryName})` : ""} is picked on the Battery tab.
      </p>
    </SettingsCard>
  );
}
