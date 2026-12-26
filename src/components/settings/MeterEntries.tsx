import { useState } from "react";
import { BilledUnitsForm, RatesRow } from "@/components/dashboard/BillCard";
import { AssignPast, LastBill, MeterReadings, MeterSwitcher, unassignedWindow } from "@/components/dashboard/UnitsCard";
import { SettingsSection } from "@/components/settings/MeterSettings";
import { Button } from "@/components/ui/button";
import { FieldSeparator } from "@/components/ui/field";
import { useEnergyUnits } from "@/hooks/useEnergyUnits";
import { useGoToTarget } from "@/hooks/useGoToTarget";
import { meterLabel } from "@/lib/meters";
import { dayMonth, meterCheck, unitsLabel } from "@/lib/units";

export function MeterEntries() {
  const { summary, switchMeter, assignRange, removeAssignment, saveReadings, removeReading, saveBillUnits, saveRates } =
    useEnergyUnits();
  const [editor, setEditor] = useState<"readings" | "assign" | null>(null);
  const [billStartEditing, setBillStartEditing] = useState<string | null>(null);
  const readingsAnchor = useGoToTarget("settings.meters.readings", { onReveal: () => setEditor("readings") });

  if (!summary?.configured) return null;

  const meters = summary.configured_meters;
  const multi = meters.length > 1;
  const unassigned = multi ? (summary.bill?.so_far.unassigned_kwh ?? 0) : 0;
  const suspect = meterCheck(summary)?.suspect;
  const window = summary.bill ? unassignedWindow(summary.bill.start, summary.assignments) : null;
  const older = summary.savings
    .filter((row) => !row.partial && !row.billed && row.start !== summary.previous_bill?.start)
    .reverse();
  const errorOf = (error: unknown) => (error ? String(error) : null);

  return (
    <>
      {multi ? (
        <>
          <SettingsSection title="Grid meter now" hint="Which meter the changeover switch is on.">
            <div className="flex justify-start">
              <MeterSwitcher
                meters={meters}
                active={summary.active_meter}
                pending={switchMeter.isPending}
                error={errorOf(switchMeter.error)}
                onSwitch={(meter, at) => switchMeter.mutateAsync({ meter, at })}
              />
            </div>
          </SettingsSection>
          <FieldSeparator />
        </>
      ) : null}
      <div ref={readingsAnchor}>
        <SettingsSection title="Meter readings" hint="Type in what the meters show so the counts match.">
          <MeterReadings
            open={editor === "readings"}
            onOpenChange={(open) => setEditor(open ? "readings" : null)}
            billStart={summary.bill?.start ?? null}
            opening={summary.opening_reading}
            latest={summary.latest_reading}
            meters={meters}
            pending={saveReadings.isPending || removeReading.isPending}
            error={errorOf(saveReadings.error ?? removeReading.error)}
            onSave={(baseAt, base, at, values) => saveReadings.mutateAsync({ baseAt, base, at, values })}
            onRemove={(at) => removeReading.mutate(at)}
          />
        </SettingsSection>
      </div>
      {multi ? (
        <>
          <FieldSeparator />
          <SettingsSection title="Past units" hint="Say which meter the grid was on." info="Tell the app which meter earlier grid units were used on, so each meter's total is right.">
            <div className="space-y-3">
              {suspect && window && unassigned >= 0.005 ? (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={assignRange.isPending}
                  onClick={() => assignRange.mutate({ from: window.from, to: window.to, meter: suspect.meter })}
                >
                  Assign {unitsLabel(unassigned)} to {meterLabel(meters, suspect.meter)}
                </Button>
              ) : null}
              <AssignPast
                meters={meters}
                open={editor === "assign"}
                onOpenChange={(open) => setEditor(open ? "assign" : null)}
                billStart={summary.bill?.start ?? null}
                assignments={summary.assignments}
                unassigned={unassigned}
                pending={assignRange.isPending || removeAssignment.isPending}
                error={errorOf(assignRange.error ?? removeAssignment.error)}
                onAssign={(from, to, meter) => assignRange.mutateAsync({ from, to, meter })}
                onRemove={(from) => removeAssignment.mutate(from)}
              />
            </div>
          </SettingsSection>
        </>
      ) : null}
      {summary.previous_bill || older.length > 0 ? (
        <>
          <FieldSeparator />
          <SettingsSection title="Units on past bills" hint="Copy them from the bill, to compare with the app's count.">
            <div className="space-y-3 text-xs text-muted-foreground">
              {summary.previous_bill ? (
                <LastBill
                  meters={meters}
                  period={summary.previous_bill}
                  firstDataDate={summary.first_data_date}
                  billed={summary.previous_billed}
                  pending={saveBillUnits.isPending}
                  error={saveBillUnits.variables?.start == null ? errorOf(saveBillUnits.error) : null}
                  onSave={(values) => saveBillUnits.mutateAsync({ values })}
                />
              ) : null}
              {older.map((row) =>
                billStartEditing === row.start ? (
                  <div key={row.start} className="space-y-1">
                    <BilledUnitsForm
                      label={dayMonth(row.end)}
                      meters={meters}
                      pending={saveBillUnits.isPending}
                      onCancel={() => {
                        saveBillUnits.reset();
                        setBillStartEditing(null);
                      }}
                      onSave={async (values) => {
                        await saveBillUnits.mutateAsync({ start: row.start, values });
                        setBillStartEditing(null);
                      }}
                    />
                    {saveBillUnits.error && saveBillUnits.variables?.start === row.start ? (
                      <p role="alert" className="break-words text-destructive">
                        Couldn't save: {String(saveBillUnits.error)}
                      </p>
                    ) : null}
                  </div>
                ) : (
                  <p key={row.start} className="flex flex-wrap items-center gap-x-2">
                    Bill to {dayMonth(row.end)}
                    <Button type="button" variant="link" size="sm" className="h-auto p-0" onClick={() => {
                      saveBillUnits.reset();
                      setBillStartEditing(row.start);
                    }}>
                      Enter the bill's units
                    </Button>
                  </p>
                ),
              )}
            </div>
          </SettingsSection>
        </>
      ) : null}
      <FieldSeparator />
      <SettingsSection title="Bill rates" hint="Copy them from your latest bill.">
        <RatesRow
          title={null}
          className="flex flex-wrap items-center gap-x-4 gap-y-2 text-xs text-muted-foreground"
          rates={summary.bill_rates}
          pending={saveRates.isPending}
          error={errorOf(saveRates.error)}
          onSave={(fpa, qtr, adjustment) => saveRates.mutate({ fpa, qtr, adjustment })}
        />
      </SettingsSection>
      <FieldSeparator />
    </>
  );
}
