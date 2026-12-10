import { Area, CartesianGrid, ComposedChart, Line, ReferenceLine, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { RefreshCw, SunMedium } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { CHART_FONT, ChartTooltipBox, clock, toMs, VIZ } from "@/components/automation/shared";
import { Skeleton } from "@/components/ui/skeleton";
import { fmtNumber } from "@/lib/format";
import type { ForecastCheck, MeasuredPv, PvPoint } from "@/lib/types";

const USEFUL_W = 100;
const HOUR_MS = 3_600_000;
const FIVE_MIN_MS = 300_000;
const Y_STEPS = [100, 200, 500, 1000, 2000, 5000];
const REAL = "var(--foreground)";
const HOUSE = VIZ.contextStrong;
const FROM_GRID = VIZ.context;

interface Row {
  at: number;
  before?: number;
  ahead?: number;
  model?: number;
  real?: number;
  house?: number;
  fromGrid?: [number, number];
  heldBack?: boolean;
  now?: boolean;
}

interface Watts {
  at: number;
  watts: number;
}

function kwText(watts: number): string {
  return watts >= 1000 ? `${fmtNumber(watts / 1000, 1)} kW` : `${Math.round(watts)} W`;
}

function roundTime(ms: number): number {
  return Math.round(ms / FIVE_MIN_MS) * FIVE_MIN_MS;
}

function crossings(points: Watts[], watts: number): { from: number | null; to: number | null } {
  let from: number | null = null;
  let to: number | null = null;
  for (let index = 1; index < points.length; index++) {
    const a = points[index - 1];
    const b = points[index];
    const cross = a.at + ((watts - a.watts) / (b.watts - a.watts)) * (b.at - a.at);
    if (a.watts < watts && b.watts >= watts && from == null) from = cross;
    if (a.watts >= watts && b.watts < watts) to = cross;
  }
  return { from, to };
}

function wattsAt(points: Watts[], at: number): number | null {
  for (let index = 1; index < points.length; index++) {
    const a = points[index - 1];
    const b = points[index];
    if (at >= a.at && at <= b.at) return a.watts + ((at - a.at) / (b.at - a.at)) * (b.watts - a.watts);
  }
  return null;
}

function parse<T extends { at: string; watts: number }>(points: T[] | undefined): (T & { ms: number })[] {
  return (points ?? []).flatMap((point) => {
    const ms = toMs(point.at);
    return ms == null ? [] : [{ ...point, ms }];
  });
}

function LegendArea({ color, label }: { color: string; label: string }) {
  return (
    <span className="inline-flex items-center gap-1.5">
      <span className="size-2.5 rounded-sm" style={{ background: color }} aria-hidden />
      {label}
    </span>
  );
}

function houseSplit(point: MeasuredPv): string {
  if (point.house_w == null) return "";
  const grid = point.grid_w ?? 0;
  const battery = point.battery_w ?? 0;
  const parts = [
    ["solar", Math.max(0, point.house_w - grid - battery)],
    ["battery", battery],
    ["grid", grid],
  ] as const;
  return parts
    .filter(([, watts]) => watts > 0)
    .map(([name, watts]) => `${name} ${kwText(watts)}`)
    .join(" · ");
}

function LegendLine({ color, dashed, label }: { color: string; dashed?: boolean; label: string }) {
  return (
    <span className="inline-flex items-center gap-1.5">
      <svg width="16" height="6" aria-hidden>
        <line x1="0" y1="3" x2="16" y2="3" stroke={color} strokeWidth="2" strokeDasharray={dashed ? "3 3" : undefined} />
      </svg>
      {label}
    </span>
  );
}

function SunShell({
  fetchedAt,
  refreshing,
  disabled,
  onRefresh,
  children,
}: {
  fetchedAt?: string | null;
  refreshing: boolean;
  disabled?: boolean;
  onRefresh: () => void;
  children: ReactNode;
}) {
  return (
    <section className="flex h-full flex-col gap-3 rounded-xl border border-border bg-card p-4 sm:p-5">
      <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
        <h3 className="inline-flex items-center gap-2 text-label font-semibold uppercase tracking-wide text-muted-foreground">
          <SunMedium className="size-4" aria-hidden /> Sun today
        </h3>
        <span className="inline-flex items-center gap-2 text-xs tabular-nums text-muted-foreground">
          {fetchedAt ? `Forecast from ${clock(fetchedAt)}` : null}
          <Button variant="ghost" size="sm" onClick={onRefresh} disabled={refreshing || disabled}>
            <RefreshCw className={refreshing ? "animate-spin motion-reduce:animate-none" : undefined} />
            {refreshing ? "Updating…" : "Update"}
          </Button>
        </span>
      </div>
      {children}
    </section>
  );
}

function SunPlaceholder({ message }: { message: string | null }) {
  return (
    <>
      <div className="space-y-0.5">
        {message ? <p className="text-sm">{message}</p> : <Skeleton className="h-5 w-2/3" />}
        <div className="h-4">{message ? null : <Skeleton className="h-3 w-1/3" />}</div>
      </div>
      <div className="h-44 shrink-0">{message ? null : <Skeleton className="h-full w-full" />}</div>
      <div className="h-4" />
    </>
  );
}

/** Today's expected panel output against what the panels really gave, so the family can see when the sun is good for loads. */
export function SunCurveCard({
  forecast,
  measured,
  check,
  fetchedAt,
  refreshing,
  onRefresh,
  loading = false,
  failed = false,
  now = Date.now(),
}: {
  forecast: PvPoint[] | undefined;
  measured: MeasuredPv[] | undefined;
  check?: ForecastCheck | null;
  fetchedAt: string | null | undefined;
  refreshing: boolean;
  onRefresh: () => void;
  loading?: boolean;
  failed?: boolean;
  now?: number;
}) {
  const all: Watts[] = parse(forecast).map((point) => ({ at: point.ms, watts: Math.max(0, point.watts) }));
  const lit = all.map((point, index) => (point.watts > 0 ? index : -1)).filter((index) => index >= 0);
  if (lit.length === 0) {
    const message = loading
      ? null
      : failed
        ? "Couldn't load the sun forecast. Tap Update to try again."
        : "No sunshine in today's forecast yet. Tap Update to fetch it.";
    return (
      <SunShell fetchedAt={fetchedAt} refreshing={refreshing} disabled={loading} onRefresh={onRefresh}>
        <SunPlaceholder message={message} />
      </SunShell>
    );
  }
  const sunny = all.slice(Math.max(0, lit[0] - 1), Math.min(all.length, lit[lit.length - 1] + 2));
  const start = sunny[0].at;
  const end = sunny[sunny.length - 1].at;
  const real = parse(measured).filter((point) => point.ms >= start && point.ms <= end);
  const hasHouse = real.some((point) => point.house_w != null);
  const hasGrid = real.some((point) => (point.grid_w ?? 0) > 0);
  const model = parse(check?.raw_today_pv)
    .filter((point) => point.ms >= Math.max(start, now) && point.ms <= end)
    .map((point) => ({ at: point.ms, watts: Math.max(0, point.watts) }));
  const hasModel = model.length > 0;

  const nowWatts = wattsAt(sunny, now);
  const ahead = sunny.filter((point) => point.at > now);
  const scope = hasModel && ahead.length > 1 ? ahead : sunny;
  const peak = scope.reduce((best, point) => (point.watts > best.watts ? point : best), scope[0]);
  const { from, to } = crossings(scope, USEFUL_W);
  const lastReal = real.length > 0 && now - real[real.length - 1].ms < 30 * 60_000 ? real[real.length - 1] : null;

  const rows: Row[] = [
    ...sunny.map((point) => ({
      at: point.at,
      before: point.at <= now ? point.watts : undefined,
      ahead: point.at >= now ? point.watts : undefined,
    })),
    ...real.map((point) => ({
      at: point.ms,
      real: point.watts,
      house: point.house_w,
      fromGrid:
        hasGrid && point.house_w != null
          ? ([point.house_w - (point.grid_w ?? 0), point.house_w] as [number, number])
          : undefined,
      heldBack: point.held_back,
    })),
  ];
  if (hasModel) rows.push(...model.map((point) => ({ at: point.at, model: point.watts })));
  if (nowWatts != null) rows.push({ at: now, before: nowWatts, ahead: nowWatts, model: hasModel ? nowWatts : undefined, now: true });
  rows.sort((a, b) => a.at - b.at);

  const highest = Math.max(peak.watts, USEFUL_W * 2, ...model.map((point) => point.watts), ...real.map((point) => Math.max(point.watts, point.house_w ?? 0)));
  const step = Y_STEPS.find((candidate) => Math.ceil((highest * 1.04) / candidate) <= 4) ?? 5000;
  const top = Math.ceil((highest * 1.04) / step) * step;
  const yTicks = Array.from({ length: Math.round(top / step) + 1 }, (_, index) => index * step);
  const xTicks: number[] = [];
  for (let tick = Math.ceil(start / HOUR_MS) * HOUR_MS; tick <= end; tick += HOUR_MS) {
    if (new Date(tick).getHours() % 3 === 0) xTicks.push(tick);
  }

  const window =
    from != null && to != null
      ? `${USEFUL_W} W or more from ${clock(roundTime(from))} to ${clock(roundTime(to))}`
      : scope !== sunny && scope[0].watts >= USEFUL_W && to != null
        ? `${USEFUL_W} W or more until ${clock(roundTime(to))}`
        : `The panels won't reach ${USEFUL_W} W ${scope !== sunny ? "for the rest of today" : "today"}`;
  const summary = `${scope !== sunny ? "Rest of today: " : ""}${window} · peak about ${kwText(peak.watts)} around ${clock(peak.at)}`;
  const showNow = nowWatts != null || (now >= start && now <= end);

  return (
    <SunShell fetchedAt={fetchedAt} refreshing={refreshing} onRefresh={onRefresh}>
      <div className="space-y-0.5">
        <p className="text-sm tabular-nums">{summary}</p>
        {check?.today_note ? <p className="text-xs text-muted-foreground">{check.today_note}</p> : null}
        {nowWatts != null ? (
          <p className="text-xs tabular-nums text-muted-foreground">
            Now: forecast {kwText(nowWatts)}
            {lastReal ? ` · panels ${kwText(lastReal.watts)}` : ""}
            {lastReal?.house_w != null ? ` · house ${kwText(lastReal.house_w)}` : ""}
          </p>
        ) : null}
      </div>
      <div className="relative min-h-56 flex-1" role="img" aria-label={`Expected solar output today against the real output so far. ${summary}.`}>
        <div className="absolute inset-0">
          <ResponsiveContainer width="100%" height="100%">
            <ComposedChart data={rows} margin={{ top: 8, right: 0, bottom: 0, left: 0 }}>
              <CartesianGrid vertical={false} stroke={VIZ.grid} />
              <XAxis
                dataKey="at"
                type="number"
                scale="time"
                domain={[start, end]}
                ticks={xTicks}
                tickFormatter={(value: number) => clock(value).replace(":00", "")}
                tick={{ fontSize: CHART_FONT, fill: VIZ.ink }}
                tickLine={false}
                axisLine={false}
              />
              <YAxis
                orientation="right"
                domain={[0, top]}
                ticks={yTicks}
                tickFormatter={(value: number) => (value === 0 ? "0" : kwText(value))}
                tick={{ fontSize: CHART_FONT, fill: VIZ.ink }}
                tickLine={false}
                axisLine={false}
                width={56}
              />
              <ReferenceLine
                y={USEFUL_W}
                stroke={VIZ.contextStrong}
                strokeDasharray="3 3"
                label={{ value: `${USEFUL_W} W`, position: "insideBottomLeft", fontSize: CHART_FONT, fill: VIZ.ink }}
              />
              {showNow ? (
                <ReferenceLine
                  x={now}
                  stroke={VIZ.contextStrong}
                  label={{ value: "now", position: "insideTopLeft", fontSize: CHART_FONT, fill: VIZ.ink }}
                />
              ) : null}
              <Tooltip
                cursor={{ stroke: VIZ.contextStrong, strokeWidth: 1 }}
                content={({ active, label }) => {
                  if (!active || typeof label !== "number") return null;
                  const expected = wattsAt(sunny, label);
                  const nearest = real.reduce<(typeof real)[number] | null>(
                    (best, point) =>
                      Math.abs(point.ms - label) < 10 * 60_000 && (!best || Math.abs(point.ms - label) < Math.abs(best.ms - label))
                        ? point
                        : best,
                    null,
                  );
                  return (
                    <ChartTooltipBox>
                      <p className="font-medium">{clock(label)}</p>
                      {expected != null ? (
                        <p className="text-muted-foreground">
                          Forecast <span className="text-foreground">{kwText(expected)}</span>
                        </p>
                      ) : null}
                      {hasModel && label >= now && wattsAt(model, label) != null ? (
                        <p className="text-muted-foreground">
                          Model before scaling <span className="text-foreground">{kwText(wattsAt(model, label) ?? 0)}</span>
                        </p>
                      ) : null}
                      {nearest ? (
                        <p className="text-muted-foreground">
                          Panels <span className="text-foreground">{kwText(nearest.watts)}</span>
                          {nearest.held_back ? " · battery full, panels held back" : ""}
                        </p>
                      ) : null}
                      {nearest?.house_w != null ? (
                        <>
                          <p className="text-muted-foreground">
                            House <span className="text-foreground">{kwText(nearest.house_w)}</span>
                          </p>
                          {houseSplit(nearest) ? <p className="text-muted-foreground">{houseSplit(nearest)}</p> : null}
                        </>
                      ) : null}
                    </ChartTooltipBox>
                  );
                }}
              />
              {hasGrid ? (
                <Area
                  dataKey="fromGrid"
                  type="linear"
                  stroke="none"
                  fill={FROM_GRID}
                  activeDot={false}
                  connectNulls
                  isAnimationActive={false}
                />
              ) : null}
              {hasModel ? (
                <Line
                  dataKey="model"
                  type="monotone"
                  stroke={VIZ.context}
                  strokeWidth={1.5}
                  dot={false}
                  activeDot={false}
                  connectNulls
                  isAnimationActive={false}
                />
              ) : null}
              <Line
                dataKey="before"
                type="monotone"
                stroke={VIZ.accent}
                strokeWidth={2}
                strokeDasharray="4 4"
                dot={false}
                activeDot={false}
                connectNulls
                isAnimationActive={false}
              />
              <Line
                dataKey="ahead"
                type="monotone"
                stroke={VIZ.accent}
                strokeWidth={2}
                dot={false}
                activeDot={false}
                connectNulls
                isAnimationActive={false}
              />
              {hasHouse ? (
                <Line
                  dataKey="house"
                  type="linear"
                  stroke={HOUSE}
                  strokeWidth={2}
                  dot={false}
                  activeDot={false}
                  connectNulls
                  isAnimationActive={false}
                />
              ) : null}
              <Line
                dataKey="real"
                type="linear"
                stroke={REAL}
                strokeWidth={2}
                dot={false}
                activeDot={false}
                connectNulls
                isAnimationActive={false}
              />
            </ComposedChart>
          </ResponsiveContainer>
        </div>
      </div>
      <div className="flex flex-wrap gap-x-4 gap-y-1 text-micro text-muted-foreground">
        <LegendLine color={VIZ.accent} label={hasModel ? "Forecast, scaled to today" : "Forecast"} />
        {hasModel ? <LegendLine color={VIZ.context} label="Model before scaling" /> : null}
        <LegendLine color={REAL} label="Real panels" />
        {hasHouse ? <LegendLine color={HOUSE} label="House used" /> : null}
        {hasGrid ? <LegendArea color={FROM_GRID} label="House from grid" /> : null}
        <span>Real drops when the battery is full: the panels are held back.</span>
      </div>
    </SunShell>
  );
}
