import { useEffect } from "react";
import { Bike, Check, CookingPot, Droplets, Ellipsis, Flame, Sun, type LucideIcon } from "lucide-react";
import { toast } from "sonner";
import { InfoHint } from "@/components/shared/InfoHint";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger } from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { useMarkWatchpowerLoad, useWatchpowerOutlook, useWatchpowerSunLoads } from "@/hooks/useSources";
import type { LoadKind, WatchLoadAdvice, WatchLoadMark, WatchLoadPhase } from "@/lib/types";
import { WATCH_LOAD_NAMES } from "@/lib/watchLoads";
import type { BadgeSpec } from "@/components/shared/loads";
import { LoadRowView, type LoadRowItem } from "./LoadRow";
import { spareNowText } from "./spareSun";

const ICONS: Record<LoadKind, LucideIcon> = { water: Droplets, geyser: Flame, ev: Bike, hotplate: CookingPot };

const PHASES: Record<WatchLoadPhase, BadgeSpec> = {
  ready: { label: "Good time", variant: "info" },
  waiting: { label: "Later", variant: "secondary" },
  done: { label: "Done", variant: "success" },
  skipped: { label: "Not today", variant: "secondary" },
  no_sun: { label: "No sun", variant: "secondary" },
};

const CHORES: Record<LoadKind, string> = {
  water: "turn on the motor",
  geyser: "turn on the geyser",
  ev: "plug in the scooter",
  hotplate: "start cooking",
};

function today(): string {
  return new Date().toLocaleDateString("en-CA");
}

function toastKey(sn: string, kind: LoadKind): string {
  return `watchpower-load-toast:${sn}:${kind}`;
}

function alreadyToasted(sn: string, kind: LoadKind): boolean {
  try {
    return localStorage.getItem(toastKey(sn, kind)) === today();
  } catch {
    return false;
  }
}

function rememberToasted(sn: string, kind: LoadKind) {
  try {
    localStorage.setItem(toastKey(sn, kind), today());
  } catch {
    return;
  }
}

function markOf(phase: WatchLoadPhase): string {
  return phase === "done" ? "done" : phase === "skipped" ? "skipped" : "none";
}

function MarkMenu({ advice, pending, onMark }: { advice: WatchLoadAdvice; pending: boolean; onMark: (mark: WatchLoadMark | null) => void }) {
  const value = markOf(advice.phase);
  return (
    <Select
      value={value}
      onValueChange={(next) => {
        if (typeof next !== "string" || next === value) return;
        onMark(next === "none" ? null : (next as WatchLoadMark));
      }}
    >
      <SelectTrigger size="sm" disabled={pending} aria-label={`More for the ${WATCH_LOAD_NAMES[advice.kind].toLowerCase()}`}>
        <Ellipsis />
      </SelectTrigger>
      <SelectContent alignItemWithTrigger={false} align="end">
        <SelectGroup>
          <SelectItem value="done">Done today</SelectItem>
          <SelectItem value="skipped">Not today</SelectItem>
          <SelectItem value="none">Not done yet</SelectItem>
        </SelectGroup>
      </SelectContent>
    </Select>
  );
}

function CardSkeleton() {
  return (
    <section aria-busy className="flex flex-col gap-3 rounded-xl border border-border bg-card p-4 sm:p-5">
      <Skeleton className="h-4 w-32" />
      <div className="divide-y divide-border border-y border-border">
        {[0, 1, 2].map((row) => (
          <div key={row} className="py-2.5">
            <Skeleton className="h-14 w-full" />
          </div>
        ))}
      </div>
    </section>
  );
}

export function WatchPowerLoadsCard({ sn, onOpenDevices }: { sn: string; onOpenDevices: () => void }) {
  const query = useWatchpowerSunLoads(sn);
  const outlook = useWatchpowerOutlook(sn);
  const mark = useMarkWatchpowerLoad(sn);
  const { mutate: markLoad } = mark;
  const loads = query.data?.loads;

  useEffect(() => {
    for (const advice of loads ?? []) {
      if (!advice.enabled || advice.phase !== "ready" || alreadyToasted(sn, advice.kind)) continue;
      rememberToasted(sn, advice.kind);
      toast(`Good sun: ${CHORES[advice.kind]}.`, {
        id: `watchpower-load-${sn}-${advice.kind}`,
        description: advice.note.replace("Good time now: about", "About"),
        duration: 30_000,
        action: { label: "Done", onClick: () => markLoad({ kind: advice.kind, mark: "done" }) },
      });
    }
  }, [loads, sn, markLoad]);

  if (!query.data) return query.isLoading ? <CardSkeleton /> : null;
  const { sun_hours: sunHours } = query.data;
  const active = (loads ?? []).filter((advice) => advice.enabled);
  const planned = outlook.data ? outlook.data.panel_watts != null && outlook.data.location_set : true;

  const header = planned
    ? spareNowText(
        sunHours,
        active.filter((advice) => advice.phase !== "done" && advice.phase !== "skipped").map((advice) => ({
          watts: advice.watts,
          label: WATCH_LOAD_NAMES[advice.kind],
        })),
      )
    : null;

  const items: LoadRowItem[] = active.map((advice) => ({
    kind: advice.kind,
    icon: ICONS[advice.kind],
    name: WATCH_LOAD_NAMES[advice.kind],
    badge: PHASES[advice.phase],
    line: advice.note,
    status: `${Math.round(advice.watts)} W · about ${Math.round(advice.minutes)} min`,
    primary:
      advice.phase === "ready"
        ? { label: "Done", icon: Check, run: () => mark.mutate({ kind: advice.kind, mark: "done" }), busy: mark.isPending }
        : undefined,
  }));

  return (
    <section className="flex flex-col gap-3 rounded-xl border border-border bg-card p-4 sm:p-5">
      <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
        <h3 className="inline-flex items-center gap-2 text-label font-semibold uppercase tracking-wide text-muted-foreground">
          <Sun className="size-4" aria-hidden /> Solar loads
        </h3>
        {header ? (
          <span className="text-xs tabular-nums text-muted-foreground">
            {header} <InfoHint text="Spare is the sun power left after the house is covered." label="About spare sun" />
          </span>
        ) : null}
      </div>
      <p className="text-xs text-muted-foreground">Advice only: Solar Hub tells you when to switch things on and never switches them itself.</p>
      {items.length === 0 ? (
        <div className="flex flex-wrap items-center justify-between gap-3">
          <p className="text-sm text-muted-foreground">
            Add your water tank, geyser, scooter or hotplate to see when the sun can carry them.
          </p>
          <Button variant="outline" size="sm" onClick={onOpenDevices}>
            Add loads
          </Button>
        </div>
      ) : !planned ? (
        <p className="text-sm text-muted-foreground">
          Set your location in Settings and your panel size under Sun today, so the best time can be worked out.
        </p>
      ) : (
        <ul className="@container divide-y divide-border border-y border-border">
          {items.map((item, index) => (
            <LoadRowView
              key={item.kind}
              item={item}
              menu={<MarkMenu advice={active[index]} pending={mark.isPending} onMark={(next) => mark.mutate({ kind: item.kind, mark: next })} />}
            />
          ))}
        </ul>
      )}
    </section>
  );
}
