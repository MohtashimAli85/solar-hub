import { Plus, Trash2, Zap } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input, Label } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import type { TuyaDevice, TuyaSchedule } from "@/lib/types";
import { cn } from "@/lib/utils";

const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

export function daysLabel(days: number[]): string {
  if (days.length === 0 || days.length === 7) return "Every day";
  return days.map((day) => DAYS[day]).join(", ");
}

export function describeSchedule(schedule: TuyaSchedule): string {
  const what = schedule.action === "on" ? `On${schedule.duration_min ? ` for ${schedule.duration_min} min` : ""}` : "Off";
  const smart = schedule.smart
    ? ` · only if battery ≥ ${schedule.smart.min_soc}%${schedule.smart.require_sun ? " and sunny" : ""}${
        schedule.smart.latest_start ? `, wait until ${schedule.smart.latest_start}` : ""
      }`
    : "";
  return `${what} at ${schedule.time} · ${daysLabel(schedule.days)}${smart}`;
}

interface Props {
  device: TuyaDevice;
  busy: boolean;
  onSave: (schedule: TuyaSchedule) => void;
}

export function ScheduleForm({ device, busy, onSave }: Props) {
  const [action, setAction] = useState<"on" | "off">("on");
  const [time, setTime] = useState("11:00");
  const [days, setDays] = useState<number[]>([]);
  const [duration, setDuration] = useState("");
  const [smart, setSmart] = useState(false);
  const [minSoc, setMinSoc] = useState("50");
  const [requireSun, setRequireSun] = useState(true);
  const [latest, setLatest] = useState("14:00");
  const smartOn = smart && action === "on";

  const toggleDay = (day: number) => setDays((current) => (current.includes(day) ? current.filter((d) => d !== day) : [...current, day]));

  const submit = () =>
    onSave({
      id: "",
      device_id: device.id,
      enabled: true,
      time,
      days,
      action,
      duration_min: action === "on" ? Number(duration) || null : null,
      smart: smartOn ? { min_soc: Number(minSoc) || 0, require_sun: requireSun, latest_start: latest || null } : null,
    });

  return (
    <div className="space-y-3 rounded-md border border-dashed border-border p-3">
      <div className="flex flex-wrap items-end gap-3">
        <div className="space-y-1.5">
          <Label>Action</Label>
          <div className="flex gap-1">
            {(["on", "off"] as const).map((value) => (
              <Button key={value} size="sm" variant={action === value ? "default" : "outline"} onClick={() => setAction(value)}>
                Turn {value}
              </Button>
            ))}
          </div>
        </div>
        <div className="space-y-1.5">
          <Label htmlFor={`time-${device.id}`}>At</Label>
          <Input id={`time-${device.id}`} type="time" className="w-32" value={time} onChange={(event) => setTime(event.target.value)} />
        </div>
        {action === "on" ? (
          <div className="space-y-1.5">
            <Label htmlFor={`dur-${device.id}`}>Run for (min)</Label>
            <Input
              id={`dur-${device.id}`}
              className="w-28"
              inputMode="numeric"
              placeholder="until off"
              value={duration}
              onChange={(event) => setDuration(event.target.value)}
            />
          </div>
        ) : null}
      </div>
      <div className="flex flex-wrap items-center gap-1">
        {DAYS.map((label, day) => (
          <Button key={label} size="sm" variant={days.includes(day) ? "default" : "outline"} onClick={() => toggleDay(day)}>
            {label}
          </Button>
        ))}
        <span className="ml-2 text-xs text-muted-foreground">{days.length === 0 ? "none picked = every day" : ""}</span>
      </div>
      {action === "on" ? (
        <div className="space-y-2">
          <label className="flex items-center gap-2 text-sm">
            <Switch checked={smart} onCheckedChange={setSmart} aria-label="Only run when solar is good" />
            <Zap className="size-4 text-warning" /> Smart: only run when solar is good
          </label>
          {smartOn ? (
            <div className="flex flex-wrap items-end gap-3 pl-1">
              <div className="space-y-1.5">
                <Label htmlFor={`soc-${device.id}`}>Battery at least (%)</Label>
                <Input id={`soc-${device.id}`} className="w-28" inputMode="numeric" value={minSoc} onChange={(event) => setMinSoc(event.target.value)} />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor={`latest-${device.id}`}>Wait for sun until</Label>
                <Input id={`latest-${device.id}`} type="time" className="w-32" value={latest} onChange={(event) => setLatest(event.target.value)} />
              </div>
              <label className="flex items-center gap-2 pb-2 text-sm">
                <Switch checked={requireSun} onCheckedChange={setRequireSun} aria-label="Needs sun" /> Needs sun now
                {device.watts ? ` (${device.watts} W)` : ""}
              </label>
            </div>
          ) : null}
        </div>
      ) : null}
      <Button size="sm" onClick={submit} disabled={busy || time === ""}>
        <Plus /> Add schedule
      </Button>
    </div>
  );
}

export function ScheduleRow({
  schedule,
  busy,
  onChange,
  onRemove,
  note,
}: {
  note?: string;
  schedule: TuyaSchedule;
  busy: boolean;
  onChange: (schedule: TuyaSchedule) => void;
  onRemove: () => void;
}) {
  return (
    <li className="flex items-center gap-3 rounded-md border border-border px-3 py-2">
      <Switch
        checked={schedule.enabled}
        disabled={busy}
        onCheckedChange={(enabled) => onChange({ ...schedule, enabled })}
        aria-label="Schedule enabled"
      />
      <span className={cn("min-w-0 flex-1 text-sm", !schedule.enabled && "text-muted-foreground line-through")}>
        {describeSchedule(schedule)}
        {note && schedule.enabled ? <span className="block text-xs text-warning no-underline">{note}</span> : null}
      </span>
      <Button size="icon" variant="ghost" onClick={onRemove} disabled={busy} aria-label="Remove schedule">
        <Trash2 />
      </Button>
    </li>
  );
}
