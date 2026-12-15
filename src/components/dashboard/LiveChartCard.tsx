import { Area, AreaChart, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { CHART_FONT } from "@/components/automation/shared";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { useLiveHistory } from "@/hooks/useSources";
import { fmtNumber } from "@/lib/format";

const SOLAR = "#f59e0b";
const LOAD = "#38bdf8";

const clock = (t: number) => new Date(t).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });

/** Solar and house load for the last half hour, straight from the inverter. */
export function LiveChartCard() {
  const history = useLiveHistory(true);
  const points = history.data ?? [];
  const outages = points.reduce((count, point, index) => count + (!point.grid_on && points[index - 1]?.grid_on ? 1 : 0), 0);

  return (
    <Card>
      <CardHeader>
        <CardTitle>Live · last 30 minutes</CardTitle>
        <CardDescription>
          Solar and house load every few seconds.
          {outages > 0 ? ` The grid dropped ${outages === 1 ? "once" : `${outages} times`} in this time.` : ""}
        </CardDescription>
      </CardHeader>
      <CardContent>
        {points.length < 2 ? (
          <p className="text-sm text-muted-foreground">Collecting live readings…</p>
        ) : (
          <div className="h-44">
            <ResponsiveContainer width="100%" height="100%">
              <AreaChart data={points} margin={{ top: 4, right: 0, left: 0, bottom: 0 }}>
                <XAxis dataKey="t" type="number" domain={["dataMin", "dataMax"]} tickFormatter={clock} tick={{ fontSize: CHART_FONT }} tickLine={false} axisLine={false} minTickGap={50} />
                <YAxis tick={{ fontSize: CHART_FONT }} tickLine={false} axisLine={false} width={40} unit=" W" />
                <Tooltip labelFormatter={(t) => clock(Number(t))} formatter={(value, name) => [`${fmtNumber(Number(value), 0)} W`, name === "pv_w" ? "Solar" : "House load"]} />
                <Area type="monotone" dataKey="pv_w" stroke={SOLAR} fill={SOLAR} fillOpacity={0.2} strokeWidth={2} isAnimationActive={false} />
                <Area type="monotone" dataKey="load_w" stroke={LOAD} fill={LOAD} fillOpacity={0.15} strokeWidth={2} isAnimationActive={false} />
              </AreaChart>
            </ResponsiveContainer>
          </div>
        )}
      </CardContent>
    </Card>
  );
}
