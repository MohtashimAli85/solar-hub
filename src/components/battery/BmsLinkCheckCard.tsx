import { CheckCircle2, CircleHelp, TriangleAlert } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { useBmsCheck } from "@/hooks/useSources";
import type { BmsVerdict, WatchPowerReading } from "@/lib/types";

const OVERALL: Record<BmsVerdict, { label: string; variant: "success" | "warning" | "secondary" }> = {
  ok: { label: "Looks OK", variant: "success" },
  warn: { label: "Check this", variant: "warning" },
  unknown: { label: "Can't tell yet", variant: "secondary" },
};

function VerdictIcon({ verdict }: { verdict: BmsVerdict }) {
  if (verdict === "ok") return <CheckCircle2 className="mt-0.5 size-4 shrink-0 text-emerald-600 dark:text-emerald-400" />;
  if (verdict === "warn") return <TriangleAlert className="mt-0.5 size-4 shrink-0 text-amber-600 dark:text-amber-400" />;
  return <CircleHelp className="mt-0.5 size-4 shrink-0 text-muted-foreground" />;
}

/** Whether the inverter seems to be listening to the battery's BMS, judged from what it reports. */
export function BmsLinkCheckCard({ reading }: { reading: WatchPowerReading }) {
  const result = useBmsCheck(reading.battery_type, reading.live);
  const check = result.data;
  if (!reading.live || !reading.battery_detected || !check) return null;
  const overall = OVERALL[check.overall];

  return (
    <Card>
      <CardHeader>
        <div className="flex flex-wrap items-center gap-2">
          <CardTitle>Battery link check</CardTitle>
          <Badge variant={overall.variant} className="ml-auto">{overall.label}</Badge>
        </div>
        <CardDescription>
          Is the inverter using the battery's BMS or guessing from voltage? Judged from what the inverter reports; it can't read the cable itself.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        {check.checks.map((item) => (
          <div key={item.id} className="flex gap-2.5">
            <VerdictIcon verdict={item.verdict} />
            <div className="min-w-0">
              <p className="text-sm font-medium">{item.title}</p>
              <p className="text-sm text-muted-foreground">{item.detail}</p>
            </div>
          </div>
        ))}
        <p className="text-xs text-muted-foreground">
          The sure check is the inverter's own display: look for a battery communication or BMS status, and the battery's status lights.
        </p>
      </CardContent>
    </Card>
  );
}
