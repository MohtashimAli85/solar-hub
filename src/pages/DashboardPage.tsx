import { DecisionTimeline } from "@/components/automation/DecisionTimeline";
import { AutomationSummaryCard } from "@/components/dashboard/AutomationSummaryCard";
import { CommandHero } from "@/components/dashboard/CommandHero";
import { BillCard } from "@/components/dashboard/BillCard";
import { UnitsCard } from "@/components/dashboard/UnitsCard";
import { SolarLoadsCard } from "@/components/dashboard/SolarLoadsCard";
import { SunCurveCard } from "@/components/dashboard/SunCurveCard";
import { OutputSourcePanel } from "@/components/inverter/OutputSourcePanel";
import { useAutomation } from "@/hooks/useAutomation";
import { useBattery } from "@/hooks/useBattery";
import { useInverterSettings } from "@/hooks/useInverterSettings";
import { useInverterSnapshot } from "@/hooks/useInverterSnapshot";
import { useLink } from "@/hooks/useLink";
import type { AutomationConfig } from "@/lib/types";

function geyserLevels(config: AutomationConfig | undefined): number[] {
  if (!config) return [800, 1200, 2000];
  const { geyser_low_watts: low, geyser_high_watts: high } = config;
  return [...new Set([Math.min(low, high), Math.max(low, high), low + high])];
}

const DASHBOARD_DECISIONS = 6;

export function DashboardPage({ onOpenAutomation, onOpenSettings }: { onOpenAutomation: () => void; onOpenSettings: () => void }) {
  const battery = useBattery();
  const inverter = useInverterSnapshot();
  const settingsHook = useInverterSettings();
  const onItsOwn = useLink().mode === "local";
  const automation = useAutomation({ withInsights: true, decisionLimit: DASHBOARD_DECISIONS, enabled: !onItsOwn });

  const settings = settingsHook.settings ?? inverter.snapshot?.settings ?? null;
  const gridCharger = settings?.charger_source_priority_value === 1;
  const appDecides = automation.config?.grid_charge_enabled ?? false;
  const gridLimit = automation.config?.grid_charge_max_soc ?? 50;
  const batteryAmps = battery.reading?.current_a ?? null;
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
        gridChargeLimit={appDecides && gridCharger ? gridLimit : null}
        batteryLoading={batteryLoading}
        inverterLoading={inverter.isLoading}
      />

      <div className="grid gap-4 lg:grid-cols-5">
        <div className={onItsOwn ? "lg:col-span-5" : "lg:col-span-3"}>
          <OutputSourcePanel
            className="h-full"
            settings={settings}
            pending={settingsHook.setPriority.isPending}
            smartLoadPending={settingsHook.setSmartLoad.isPending}
            onSet={(mode) => settingsHook.setPriority.mutate(mode)}
            onSetSmartLoad={(enabled) => settingsHook.setSmartLoad.mutate(enabled)}
            onRefresh={settingsHook.refresh}
            refreshing={settingsHook.isFetching}
            gridCharge={{
              config: automation.config,
              status: automation.status,
              chargeAmps,
              chargerPending: settingsHook.setCharger.isPending,
              autoPending: automation.saveConfig.isPending,
              onSetCharger: (value) => settingsHook.setCharger.mutate(value),
              onSetAuto: (enabled) => {
                if (automation.config) automation.saveConfig.mutate({ ...automation.config, grid_charge_enabled: enabled });
              },
              onOpenSettings,
            }}
          />
        </div>
        {onItsOwn ? null : (
          <div className="lg:col-span-2">
            <AutomationSummaryCard status={automation.status} gridCharger={gridCharger ? { appDecides, limit: gridLimit } : null} failed={automation.statusFailed} onOpen={onOpenAutomation} />
          </div>
        )}
      </div>

      {onItsOwn ? null : (
        <div className="grid gap-4 xl:grid-cols-2">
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

          <SolarLoadsCard
            onOpenAutomation={onOpenAutomation}
            onOpenSettings={onOpenSettings}
            water={automation.status?.water}
            loads={automation.status?.loads}
            waterPending={automation.waterDone.isPending}
            geyserPending={automation.geyserDone.isPending || automation.geyserCloudy.isPending}
            scooterPending={automation.scooterRead.isPending}
            skipPending={automation.scooterSkip.isPending}
            hotplatePending={automation.hotplateFinish.isPending || automation.hotplateSkip.isPending}
            editPending={automation.loadEdit.isPending}
            config={automation.config}
            automation={automation.status}
            geyserLevels={geyserLevels(automation.config)}
            onWaterDone={() => automation.waterDone.mutate()}
            onGeyserDone={() => automation.geyserDone.mutate()}
            onGeyserCloudy={(onNow) => automation.geyserCloudy.mutate(onNow)}
            onSwitchGeyser={(watts) => automation.geyserSwitch.mutate(watts)}
            switchError={automation.geyserSwitch.error ? String(automation.geyserSwitch.error) : null}
            onAskAi={() => automation.checkNow.mutate()}
            askingAi={automation.checking}
            onReadScooter={() => automation.scooterRead.mutate(true)}
            onSkipScooter={() => automation.scooterSkip.mutate()}
            onEdit={(edit) => automation.loadEdit.mutate(edit)}
            onHotplateDone={() => automation.hotplateFinish.mutate()}
            onHotplateSkip={() => automation.hotplateSkip.mutate()}
            failed={automation.statusFailed}
            onNameLoad={(name) => automation.loadName.mutate(name)}
            namePending={automation.loadName.isPending}
            nameError={automation.loadName.error ? String(automation.loadName.error) : null}
          />
        </div>
      )}

      {onItsOwn ? null : (
        <DecisionTimeline
          decisions={automation.decisions}
          canShowMore={(automation.decisions?.length ?? 0) >= DASHBOARD_DECISIONS}
          onShowMore={onOpenAutomation}
          moreLabel="All decisions"
        />
      )}

      <UnitsCard />

      <BillCard />
    </div>
  );
}
