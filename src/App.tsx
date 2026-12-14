import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { Loader2 } from "lucide-react";
import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { Badge } from "@/components/ui/badge";
import { useTheme } from "@/hooks/useTheme";
import { BottomNav, LOCAL_TABS, MobileHeader, NavRail, Sidebar, TABS, WATCHPOWER_TABS, type Tab } from "@/components/layout/AppNav";
import { DeviceSwitcher, useDeviceAutoPick } from "@/components/layout/DeviceSwitcher";
import { useBattery } from "@/hooks/useBattery";
import { useActiveDevice } from "@/hooks/useActiveDevice";
import { useLink } from "@/hooks/useLink";
import { usePullToRefresh } from "@/hooks/usePullToRefresh";
import { useSources } from "@/hooks/useSources";
import { PullIndicator } from "@/components/layout/PullIndicator";
import { DecisionBanner, LinkBanner } from "@/components/remote/LinkBanner";
import { NowToasts } from "@/components/dashboard/NowStrip";
import { PairScreen } from "@/components/remote/PairScreen";
import { isAndroidApp, isDesktop, listen, onLinkChange, onPairingNeeded, startAndroidLink, startLocalMode } from "@/lib/transport";
import { DashboardPage } from "@/pages/DashboardPage";
import { SetupPrompt, SetupWizard } from "@/components/setup/SetupWizard";

const AutomationPage = lazy(() => import("@/pages/AutomationPage").then((m) => ({ default: m.AutomationPage })));
const BatteryPage = lazy(() => import("@/pages/BatteryPage").then((m) => ({ default: m.BatteryPage })));
const InverterPage = lazy(() => import("@/pages/InverterPage").then((m) => ({ default: m.InverterPage })));
const DevicesPage = lazy(() => import("@/pages/DevicesPage").then((m) => ({ default: m.DevicesPage })));
const SwitchesPage = lazy(() => import("@/pages/SwitchesPage").then((m) => ({ default: m.SwitchesPage })));
const SettingsPage = lazy(() => import("@/pages/SettingsPage").then((m) => ({ default: m.SettingsPage })));
const WatchPowerDevicesPage = lazy(() =>
  import("@/pages/WatchPowerDevicesPage").then((m) => ({ default: m.WatchPowerDevicesPage })),
);
const WatchPowerDashboardPage = lazy(() =>
  import("@/pages/WatchPowerDashboardPage").then((m) => ({ default: m.WatchPowerDashboardPage })),
);

function PageFallback() {
  return <div className="h-40 animate-pulse rounded-xl border border-border bg-card motion-reduce:animate-none" />;
}

const queryClient = new QueryClient({
  defaultOptions: {
    queries: { retry: 1, refetchOnWindowFocus: false, staleTime: 5_000 },
  },
});

function Shell() {
  const [tab, setTab] = useState<Tab>("dashboard");
  const [paired, setPaired] = useState(true);
  const onItsOwn = useLink().mode === "local";
  const [refreshing, setRefreshing] = useState(false);
  const { theme, toggleTheme } = useTheme();
  const active = useActiveDevice();
  const sources = useSources(paired);
  const solarSource = sources.data?.find((source) => source.kind === "solar_of_things");
  const watchpowerSource = sources.data?.find((source) => source.kind === "watchpower");
  const needsSetup = solarSource?.configured === false && watchpowerSource?.configured === false;
  const [setup, setSetup] = useState<"unseen" | "open" | "closed">("unseen");
  if ((isDesktop || onItsOwn) && needsSetup && setup === "unseen") setSetup("open");
  const watchpower = active.source === "watchpower" ? active : null;
  const battery = useBattery(paired && !watchpower);
  const noBattery = battery.source === "none" || battery.source === "unset";
  const fullTabs = onItsOwn ? LOCAL_TABS : TABS;
  const tabs = watchpower || needsSetup ? WATCHPOWER_TABS : noBattery ? fullTabs.filter(({ id }) => id !== "battery") : fullTabs;
  const page = tabs.some(({ id }) => id === tab) ? tab : "dashboard";
  const deviceSwitcher = needsSetup ? null : <DeviceSwitcher />;
  useDeviceAutoPick(paired);

  useEffect(() => {
    if (isDesktop) return;
    return onPairingNeeded(() => setPaired(false));
  }, []);

  useEffect(() => {
    if (!isAndroidApp || !paired) return;
    const off = onLinkChange(() => void queryClient.invalidateQueries());
    void startAndroidLink();
    void startLocalMode();
    return off;
  }, [paired]);

  useEffect(() => {
    const unlisten = listen("system://resumed", () => {
      void queryClient.invalidateQueries();
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, []);

  const refetchActive = useCallback(() => {
    setRefreshing(true);
    return queryClient.refetchQueries({ type: "active" }, { cancelRefetch: false }).finally(() => setRefreshing(false));
  }, []);

  useEffect(() => {
    if (!paired) return;
    const refresh = () => {
      if (document.visibilityState !== "visible") return;
      void refetchActive();
    };
    window.addEventListener("focus", refresh);
    document.addEventListener("visibilitychange", refresh);
    return () => {
      window.removeEventListener("focus", refresh);
      document.removeEventListener("visibilitychange", refresh);
    };
  }, [paired, refetchActive]);

  const mainRef = useRef<HTMLElement>(null);
  const pulling = usePullToRefresh(mainRef, refetchActive, paired && setup !== "open");

  if (!paired) {
    return (
      <PairScreen
        onPaired={() => {
          queryClient.clear();
          setPaired(true);
        }}
      />
    );
  }

  if (setup === "open") {
    return <SetupWizard onFinish={() => setSetup("closed")} />;
  }

  return (
    <div className="flex h-dvh">
      {refreshing && !pulling.busy ? (
        <Badge
          variant="secondary"
          role="status"
          className="pointer-events-none fixed left-1/2 top-[max(0.75rem,env(safe-area-inset-top))] z-50 -translate-x-1/2 shadow-sm"
        >
          <Loader2 className="size-3 animate-spin" /> Refreshing…
        </Badge>
      ) : null}
      {isAndroidApp && !onItsOwn ? <DecisionBanner /> : null}
      <Sidebar tab={page} tabs={tabs} onSelect={setTab} theme={theme} onToggleTheme={toggleTheme} device={deviceSwitcher} />
      <NavRail tab={page} tabs={tabs} onSelect={setTab} theme={theme} onToggleTheme={toggleTheme} />

      <div className="flex min-w-0 flex-1 flex-col">
        <MobileHeader
          tab={page}
          tabs={tabs}
          onSelect={setTab}
          theme={theme}
          onToggleTheme={toggleTheme}
          device={needsSetup ? null : <DeviceSwitcher className="min-w-0" triggerClassName="max-w-48" />}
        />
        <PullIndicator {...pulling} />
        <main ref={mainRef} className="flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto p-4 md:p-5 lg:p-6">
          <div className="mx-auto w-full max-w-[1600px]">
            {isAndroidApp ? <LinkBanner /> : null}
            {needsSetup ? null : <DeviceSwitcher className="mb-4 hidden max-w-xs md:block lg:hidden" />}
            <Suspense fallback={<PageFallback />}>
              {needsSetup ? (
                page === "settings" ? (
                  <SettingsPage />
                ) : (
                  <SetupPrompt onStart={() => setSetup("open")} />
                )
              ) : watchpower ? (
                page === "settings" ? (
                  <SettingsPage />
                ) : page === "devices" ? (
                  <WatchPowerDevicesPage />
                ) : page === "switches" ? (
                  <SwitchesPage />
                ) : (
                  <WatchPowerDashboardPage
                    key={watchpower.id}
                    sn={watchpower.id}
                    name={watchpower.name}
                    onOpenSettings={() => setTab("settings")}
                    onOpenDevices={() => setTab("devices")}
                  />
                )
              ) : (
                <>
                  {page === "dashboard" ? <DashboardPage onOpenAutomation={() => setTab("automation")} /> : null}
                  {page === "battery" ? <BatteryPage /> : null}
                  {page === "inverter" ? <InverterPage /> : null}
                  {page === "automation" ? <AutomationPage onOpenSettings={() => setTab("settings")} /> : null}
                  {page === "devices" ? <DevicesPage /> : null}
                  {page === "switches" ? <SwitchesPage /> : null}
                  {page === "settings" ? <SettingsPage /> : null}
                </>
              )}
            </Suspense>
          </div>
        </main>
        <BottomNav tab={page} tabs={tabs} onSelect={setTab} />
        {watchpower || needsSetup || onItsOwn ? null : <NowToasts />}
      </div>
    </div>
  );
}

export default function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <Shell />
    </QueryClientProvider>
  );
}
