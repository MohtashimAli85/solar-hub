import { AlertTriangle } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import type { AlertEvent, WatchPowerReading } from "@/lib/types";

interface AlertDetailsProps {
  reading: WatchPowerReading;
  log: AlertEvent[];
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

export function AlertDetails({ reading, log, open, onOpenChange }: AlertDetailsProps) {
  const { alerts, device } = reading;
  const noDetail = alerts.length === 0;
  const allBenign = !noDetail && alerts.every((alert) => alert.benign);
  const title = allBenign ? "Inverter notice" : device.status_name === "Fault" ? "Inverter fault" : device.status_name === "Warning" ? "Inverter warning" : "Inverter status";

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-h-[85vh] overflow-y-auto sm:max-w-md">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <AlertTriangle className={allBenign ? "size-4 text-sky-600 dark:text-sky-400" : "size-4 text-destructive"} />
            {title}
          </DialogTitle>
          <DialogDescription>
            {noDetail
              ? "WatchPower says the inverter is in this state, but it didn't say why."
              : "What the inverter is reporting right now."}
          </DialogDescription>
        </DialogHeader>

        {reading.cloud_status_note ? (
          <p className="rounded-md border border-border bg-muted p-3 text-sm">
            {reading.cloud_status_note} Phone alerts follow the cloud, so they can fire for a warning that has already cleared or that only the cloud sees.
          </p>
        ) : null}

        {noDetail ? (
          <p className="text-sm">
            {reading.live
              ? "The live link sees no fault code or warning flag now, so it may have just cleared."
              : "The code only comes over the live link to the inverter's Wi-Fi module. Turn it on in Settings → Inverter, or read the code on the inverter's display."}
          </p>
        ) : (
          <ul className="space-y-3">
            {alerts.map((alert, index) => (
              <li key={`${alert.kind}-${alert.code ?? index}`} className="space-y-1.5 rounded-md border border-border p-3">
                <div className="flex flex-wrap items-center gap-2">
                  <Badge variant={alert.benign ? "info" : alert.kind === "fault" ? "destructive" : "warning"}>
                    {alert.benign ? "Notice" : alert.kind === "fault" ? "Fault" : "Warning"}
                  </Badge>
                  {alert.battery_related ? <Badge variant="secondary">Battery side</Badge> : null}
                </div>
                <p className="text-sm font-medium">{alert.title}</p>
                <p className="text-sm text-muted-foreground">{alert.detail}</p>
                <p className="text-sm">
                  <span className="font-medium">What to do: </span>
                  {alert.action}
                </p>
              </li>
            ))}
          </ul>
        )}

        {log.length > 0 ? (
          <div className="space-y-1.5">
            <p className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">Seen since the app started</p>
            <ul className="space-y-1 text-sm">
              {log.map((event) => (
                <li key={`${event.at}-${event.alert.title}`}>
                  <div className="flex justify-between gap-3">
                    <span className="min-w-0">{event.alert.title}</span>
                    <span className="shrink-0 tabular-nums text-muted-foreground">{when(event)}</span>
                  </div>
                  {event.raw ? <p className="break-all font-mono text-xs text-muted-foreground">{event.raw}</p> : null}
                </li>
              ))}
            </ul>
          </div>
        ) : null}

        <p className="text-xs text-muted-foreground">
          Only warning flags matched to this inverter's display codes are named; the rest show as flag numbers. Fault descriptions are the common ones for this kind of inverter; if one doesn't match the display, trust the display.
        </p>
      </DialogContent>
    </Dialog>
  );
}

function when(event: AlertEvent): string {
  const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "numeric", minute: "2-digit", second: "2-digit" });
  const seconds = Math.round((event.last_seen - event.at) / 1000);
  return seconds >= 2 ? `${clock(event.at)} · ${seconds}s` : clock(event.at);
}
