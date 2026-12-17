import { useEffect } from "react";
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
import { cn } from "@/lib/utils";

const HOME_VALUE = "solar_of_things";
const WATCHPOWER_PREFIX = "watchpower:";

export function useDeviceAutoPick(enabled: boolean) {
  const active = useActiveDevice();
  const sources = useSources(enabled);
  const solar = sources.data?.find((source) => source.kind === "solar_of_things");
  const watchpower = sources.data?.find((source) => source.kind === "watchpower");

  useEffect(() => {
    const first = watchpower?.devices[0];
    if (active.source === "watchpower" && watchpower && !watchpower.configured) {
      setActiveDevice(HOME_DEVICE);
      return;
    }
    if (
      active.source === "watchpower" &&
      watchpower?.configured &&
      !watchpower.error &&
      !watchpower.devices.some((device) => device.id === active.id)
    ) {
      setActiveDevice(solar?.configured || !first ? HOME_DEVICE : { source: "watchpower", id: first.id, name: first.name });
      return;
    }
    if (!deviceWasChosen() && active.source === "solar_of_things" && solar && !solar.configured && first) {
      setActiveDevice({ source: "watchpower", id: first.id, name: first.name });
    }
  }, [active.source, solar, watchpower]);
}

export function DeviceSwitcher({ className, triggerClassName }: { className?: string; triggerClassName?: string }) {
  const active = useActiveDevice();
  const sources = useSources();
  const solar = sources.data?.find((source) => source.kind === "solar_of_things");
  const watchpower = sources.data?.find((source) => source.kind === "watchpower");
  const homeName = solar?.devices[0]?.name ?? "Home inverter";
  const choices = (solar?.configured ? 1 : 0) + (watchpower?.configured ? watchpower.devices.length : 0);
  if (!sources.data || choices <= 1) return null;

  const value = active.source === "watchpower" ? `${WATCHPOWER_PREFIX}${active.id}` : HOME_VALUE;
  const name = active.source === "watchpower" ? active.name : homeName;
  const provider = active.source === "watchpower" ? "WatchPower" : "Solar of Things";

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
    <div className={className}>
      <Select value={value} onValueChange={choose}>
        <SelectTrigger
          className={cn("min-h-8 w-full data-[size=default]:h-auto whitespace-normal py-1.5 text-left *:data-[slot=select-value]:line-clamp-none", triggerClassName)}
          aria-label="Device"
          title={`${name} · ${provider}`}
        >
          <SelectValue>
            <span className="flex min-w-0 flex-col items-start">
              <span className="break-words font-medium leading-tight">{name}</span>
              <span className="text-micro text-muted-foreground max-md:hidden">{provider}</span>
            </span>
          </SelectValue>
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
            <SelectLabel>WatchPower</SelectLabel>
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
    </div>
  );
}
