import { useEffect } from "react";
import { Badge } from "@/components/ui/badge";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectSeparator,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { HOME_DEVICE, deviceWasChosen, setActiveDevice, useActiveDevice } from "@/hooks/useActiveDevice";
import { useSources } from "@/hooks/useSources";

const HOME_VALUE = "solar_of_things";
const WATCHPOWER_PREFIX = "watchpower:";

export function DeviceSwitcher() {
  const active = useActiveDevice();
  const sources = useSources();
  const solar = sources.data?.find((source) => source.kind === "solar_of_things");
  const watchpower = sources.data?.find((source) => source.kind === "watchpower");
  const homeName = solar?.devices[0]?.name ?? "Home inverter";

  useEffect(() => {
    if (active.source === "watchpower" && watchpower && !watchpower.configured) {
      setActiveDevice(HOME_DEVICE);
      return;
    }
    const first = watchpower?.devices[0];
    if (!deviceWasChosen() && active.source === "solar_of_things" && solar && !solar.configured && first) {
      setActiveDevice({ source: "watchpower", id: first.id, name: first.name });
    }
  }, [active.source, solar, watchpower]);

  const value = active.source === "watchpower" ? `${WATCHPOWER_PREFIX}${active.id}` : HOME_VALUE;
  const label = active.source === "watchpower" ? `WatchPower · ${active.name}` : `Solar of Things · ${homeName}`;

  const choose = (next: unknown) => {
    if (typeof next !== "string" || next === value) return;
    if (next === HOME_VALUE) {
      setActiveDevice(HOME_DEVICE);
      return;
    }
    const id = next.slice(WATCHPOWER_PREFIX.length);
    const device = watchpower?.devices.find((candidate) => candidate.id === id);
    setActiveDevice({ source: "watchpower", id, name: device?.name ?? id });
  };

  return (
    <div className="mb-4 flex flex-wrap items-center gap-2">
      <span className="text-xs text-muted-foreground">Device</span>
      <Select value={value} onValueChange={choose}>
        <SelectTrigger className="min-w-64" aria-label="Device">
          <SelectValue>{label}</SelectValue>
        </SelectTrigger>
        <SelectContent>
          <SelectGroup>
            <SelectLabel>Solar of Things</SelectLabel>
            <SelectItem value={HOME_VALUE}>
              {solar && !solar.configured ? "Not set up · add a login in Settings" : `${homeName} · battery + automation`}
            </SelectItem>
          </SelectGroup>
          <SelectSeparator />
          <SelectGroup>
            <SelectLabel>WatchPower · read-only</SelectLabel>
            {watchpower?.devices.map((device) => (
              <SelectItem key={device.id} value={`${WATCHPOWER_PREFIX}${device.id}`}>
                {device.name}
                {device.online === false ? " (offline)" : ""}
              </SelectItem>
            ))}
            {sources.isError || watchpower?.error ? (
              <SelectItem value="watchpower:error" disabled>
                Couldn't load devices
              </SelectItem>
            ) : watchpower && !watchpower.configured ? (
              <SelectItem value="watchpower:none" disabled>
                Add a WatchPower login in Settings
              </SelectItem>
            ) : null}
          </SelectGroup>
        </SelectContent>
      </Select>
      {active.source === "watchpower" ? <Badge variant="secondary">Read-only</Badge> : null}
    </div>
  );
}
