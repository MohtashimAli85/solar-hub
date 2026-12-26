import { clock } from "@/components/automation/shared";
import type { ElementState, GeyserElements } from "@/lib/types";

export interface Meter {
  name: string;
  value: number;
  max: number;
  marker?: number;
  label: string;
}

/** A small bar toward a load's goal, with an optional marker (the scooter's 80%). */
export function MeterBar({ meter }: { meter: Meter }) {
  const share = (amount: number) => `${Math.min(100, Math.max(0, (amount / meter.max) * 100))}%`;
  return (
    <div className="flex flex-wrap items-center gap-2">
      <div
        className="relative h-1.5 w-24 shrink-0 overflow-hidden rounded-full bg-muted"
        role="progressbar"
        aria-label={meter.name}
        aria-valuemin={0}
        aria-valuemax={meter.max}
        aria-valuenow={Math.round(meter.value * 10) / 10}
      >
        <div className="h-full rounded-full bg-primary" style={{ width: share(meter.value) }} />
        {meter.marker != null ? (
          <span className="absolute inset-y-0 w-0.5 bg-foreground/50" style={{ left: share(meter.marker) }} aria-hidden />
        ) : null}
      </div>
      <span className="text-xs text-muted-foreground tabular-nums">{meter.label}</span>
    </div>
  );
}

const ELEMENT_STATES: Record<ElementState, string> = {
  heating: "heating",
  keep_warm: "on, thermostat cut out (blinking)",
  off: "off",
};

function ElementDot({ state }: { state: ElementState }) {
  return (
    <span
      className={
        state === "off"
          ? "size-2.5 rounded-full border border-border bg-muted"
          : state === "heating"
            ? "size-2.5 rounded-full bg-primary"
            : "size-2.5 animate-pulse rounded-full bg-primary motion-reduce:animate-none"
      }
      aria-hidden
    />
  );
}

/** The two element lights as the app has seen them, like the panel's own lights. */
export function ElementLights({ elements, levels }: { elements: GeyserElements; levels: [number, number] }) {
  const lights: [number, ElementState][] = [
    [levels[0], elements.low],
    [levels[1], elements.high],
  ];
  const when = elements.at ? ` at ${clock(elements.at)}` : "";
  const summary = lights.map(([watts, state]) => `${watts} W ${ELEMENT_STATES[state]}`).join(", ");
  return (
    <div
      className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground"
      role="img"
      aria-label={`Elements: ${summary}${elements.unsure ? ", not sure" : ""}. From ${elements.why}${when}.`}
    >
      {lights.map(([watts, state]) => (
        <span key={watts} className="inline-flex items-center gap-1.5 tabular-nums">
          <ElementDot state={state} />
          {watts}
        </span>
      ))}
      <span>
        {elements.unsure ? "Not sure: " : ""}
        {elements.why}
        {elements.unsure ? "" : when}
      </span>
    </div>
  );
}
