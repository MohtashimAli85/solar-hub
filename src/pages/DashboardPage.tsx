import { DecisionTimeline } from "@/components/automation/DecisionTimeline";
import { AutomationSummaryCard } from "@/components/dashboard/AutomationSummaryCard";
import { CommandHero } from "@/components/dashboard/CommandHero";
import { BillCard } from "@/components/dashboard/BillCard";
import { UnitsCard } from "@/components/dashboard/UnitsCard";
import { NowCard } from "@/components/dashboard/NowCard";
import { SunCurveCard } from "@/components/dashboard/SunCurveCard";
import { useAutomation } from "@/hooks/useAutomation";
import { useBattery } from "@/hooks/useBattery";
import { useInverterSettings } from "@/hooks/useInverterSettings";
import { useInverterSnapshot } from "@/hooks/useInverterSnapshot";

const DASHBOARD_DECISIONS = 6;

export function DashboardPage({ onOpenAutomation }: { onOpenAutomation: () => void }) {
  const battery = useBattery();
  const inverter = useInverterSnapshot();
  const settingsHook = useInverterSettings();
  const automation = useAutomation({ withInsights: true, decisionLimit: DASHBOARD_DECISIONS });

  const settings = settingsHook.settings ?? inverter.snapshot?.settings ?? null;
  const gridCharger = settings?.charger_source_priority_value === 1;
  const appDecides = automation.config?.grid_charge_enabled ?? false;
  const gridLimit = automation.config?.grid_charge_max_soc ?? 50;
  const batteryAmps = battery.reading?.current_a ?? null;
  const gridRun = automation.status?.timed?.find((run) => run.control === "grid_charge");
  const chargeAmps = gridCharger && batteryAmps != null && batteryAmps > 0 ? batteryAmps : null;
  const batteryLoading =
    battery.isLoading ||
    (battery.reading?.soc == null && (battery.source === "inverter" ? inverter.isLoading : battery.reading?.freshness === "connecting"));

  return (
    <div className="space-y-5">
      <div data-tour="top">
        <h1 className="text-xl font-bold tracking-tight sm:text-2xl">Dashboard</h1>
        <p className="text-sm text-muted-foreground">Where your power is coming from and going, and what the automation is doing.</p>
      </div>

      <CommandHero
        feed={battery}
        inverter={inverter.snapshot ?? null}
        inverterUpdatedAt={inverter.updatedAt}
        sunset={automation.status?.sunset ?? null}
        outlook={
          automation.status?.loads
            ? { fullBy: automation.status.loads.full_by, sunsetSoc: automation.status.loads.projected_sunset_soc }
            : null
        }
        gridCharger={gridCharger}
        gridChargeLimit={gridCharger ? (gridRun ? gridRun.soc : appDecides ? gridLimit : null) : null}
        gridChargeTimed={gridRun != null}
        batteryLoading={batteryLoading}
        inverterLoading={inverter.isLoading}
      />

      <div className="grid gap-4 xl:grid-cols-2">
        <div className="flex min-w-0 flex-col gap-4">
          <NowCard
            settings={settings}
            settingsFailed={settingsHook.error != null}
            chargeAmps={chargeAmps}
            config={automation.config}
            water={automation.status?.water}
            loads={automation.status?.loads}
            failed={automation.statusFailed}
            timed={automation.status?.timed}
            updatedAt={automation.statusUpdatedAt}
          />
          <div className="flex-1">
            <AutomationSummaryCard status={automation.status} failed={automation.statusFailed} onOpen={onOpenAutomation} />
          </div>
        </div>
        <SunCurveCard
          forecast={automation.insights?.weather?.today_pv}
          measured={automation.insights?.weather?.today_measured}
          check={automation.insights?.weather?.forecast_check}
          fetchedAt={automation.insights?.weather?.fetched_at}
          refreshing={automation.refreshingForecast}
          loading={automation.insightsLoading}
          failed={automation.insightsFailed}
          onRefresh={() => automation.forecastRefresh.mutate()}
        />
      </div>

      <DecisionTimeline
        decisions={automation.decisions}
        canShowMore={(automation.decisions?.length ?? 0) >= DASHBOARD_DECISIONS}
        onShowMore={onOpenAutomation}
        moreLabel="All decisions"
      />

      <UnitsCard readOnly />

      <BillCard readOnly />
    </div>
  );
}
