import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { Loader2 } from "lucide-react";
import { lazy, startTransition, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Toaster } from "@/components/ui/sonner";
import { useTheme, type Theme } from "@/hooks/useTheme";
import { BottomNav, LOCAL_TABS, MobileHeader, NavRail, Sidebar, TABS, WATCHPOWER_TABS, type Tab } from "@/components/layout/AppNav";
import { DeviceSwitcher, useDeviceAutoPick } from "@/components/layout/DeviceSwitcher";
import { useBattery } from "@/hooks/useBattery";
import { useActiveDevice } from "@/hooks/useActiveDevice";
import { useLink } from "@/hooks/useLink";
import { useAppShortcuts } from "@/hooks/useAppShortcuts";
import { useGoToNavigator } from "@/hooks/useGoTo";
import { useSearchShortcut } from "@/hooks/useSearchShortcut";
import { useDesktopRefresh } from "@/hooks/useDesktopRefresh";
import { usePullToRefresh } from "@/hooks/usePullToRefresh";
import { useRefreshOnFocus } from "@/hooks/useRefreshOnFocus";
import { useScrollRestoration } from "@/hooks/useScrollRestoration";
import { useSwipeNavigation } from "@/hooks/useSwipeNavigation";
import { useTabHistory } from "@/hooks/useTabHistory";
import { useWheelPull } from "@/hooks/useWheelPull";
import { useSources } from "@/hooks/useSources";
import { AppTour } from "@/components/layout/AppTour";
import { QuitGuard } from "@/components/layout/QuitGuard";
import { goTo } from "@/lib/goto";
import { replayTour } from "@/lib/tour";
import { SearchPalette, type SearchView } from "@/components/layout/SearchPalette";
import { PullIndicator } from "@/components/layout/PullIndicator";
import { SwipeIndicator } from "@/components/layout/SwipeIndicator";
import { DecisionBanner, LinkBanner } from "@/components/remote/LinkBanner";
import { NowToasts } from "@/components/dashboard/NowStrip";
import { PairScreen } from "@/components/remote/PairScreen";
import { isAndroidApp, isDesktop, listen, onLinkChange, onPairingNeeded, startAndroidLink, startLocalMode, usePhoneLocally } from "@/lib/transport";
import { DashboardPage } from "@/pages/DashboardPage";
import { SetupPrompt, SetupWizard } from "@/components/setup/SetupWizard";

const pageLoaders = {
  automation: () => import("@/pages/AutomationPage"),
  battery: () => import("@/pages/BatteryPage"),
  inverter: () => import("@/pages/InverterPage"),
  devices: () => import("@/pages/DevicesPage"),
  switches: () => import("@/pages/SwitchesPage"),
  settings: () => import("@/pages/SettingsPage"),
  watchpowerDevices: () => import("@/pages/WatchPowerDevicesPage"),
  watchpowerDashboard: () => import("@/pages/WatchPowerDashboardPage"),
};

function preloadPages() {
  Object.values(pageLoaders).forEach((load) => void load());
}

const AutomationPage = lazy(() => pageLoaders.automation().then((m) => ({ default: m.AutomationPage })));
const BatteryPage = lazy(() => pageLoaders.battery().then((m) => ({ default: m.BatteryPage })));
const InverterPage = lazy(() => pageLoaders.inverter().then((m) => ({ default: m.InverterPage })));
const DevicesPage = lazy(() => pageLoaders.devices().then((m) => ({ default: m.DevicesPage })));
const SwitchesPage = lazy(() => pageLoaders.switches().then((m) => ({ default: m.SwitchesPage })));
const SettingsPage = lazy(() => pageLoaders.settings().then((m) => ({ default: m.SettingsPage })));
const WatchPowerDevicesPage = lazy(() => pageLoaders.watchpowerDevices().then((m) => ({ default: m.WatchPowerDevicesPage })));
const WatchPowerDashboardPage = lazy(() => pageLoaders.watchpowerDashboard().then((m) => ({ default: m.WatchPowerDashboardPage })));

function PageFallback() {
  return <div className="h-40 animate-pulse rounded-xl border border-border bg-card motion-reduce:animate-none" />;
}

const queryClient = new QueryClient({
  defaultOptions: {
    queries: { retry: 1, refetchOnWindowFocus: true, staleTime: 5_000 },
  },
});

function Shell({ theme, toggleTheme }: { theme: Theme; toggleTheme: () => void }) {
  const [paired, setPaired] = useState(true);
  const onItsOwn = useLink().mode === "local";
  const [refreshing, setRefreshing] = useState(false);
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
  const isVisible = useCallback((id: Tab) => tabs.some((entry) => entry.id === id), [tabs]);
  const { tab, navigate: navigateTab, back, forward, canBack, canForward } = useTabHistory(isVisible);
  const setTab = useCallback((target: Tab) => startTransition(() => navigateTab(target)), [navigateTab]);
  const page = isVisible(tab) ? tab : "dashboard";
  const [search, setSearch] = useState<{ open: boolean; view: SearchView }>({ open: false, view: "all" });
  const openSearch = useCallback((view: SearchView = "all") => setSearch({ open: true, view }), []);
  const goToTab = useCallback(
    (target: Tab) => {
      if (!isVisible(target)) return false;
      setTab(target);
      return true;
    },
    [isVisible, setTab],
  );
  useGoToNavigator(goToTab);
  const deviceSwitcher = needsSetup ? null : <DeviceSwitcher />;
  useDeviceAutoPick(paired);

  useEffect(() => {
    const timer = window.setTimeout(preloadPages, 300);
    return () => window.clearTimeout(timer);
  }, []);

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

  useRefreshOnFocus(paired);

  const mainRef = useRef<HTMLElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const gesturesOn = paired && setup !== "open";
  const touchPull = usePullToRefresh(mainRef, refetchActive, gesturesOn);

  const refreshDesktop = useDesktopRefresh({ watchpowerSn: watchpower?.id ?? null, forecast: !onItsOwn && !needsSetup });
  const inflight = useRef<Promise<void> | null>(null);
  const refreshNow = useCallback(() => {
    if (inflight.current) return inflight.current;
    setRefreshing(true);
    const run = refreshDesktop().finally(() => {
      inflight.current = null;
      setRefreshing(false);
    });
    inflight.current = run;
    return run;
  }, [refreshDesktop]);

  const wheelPull = useWheelPull(mainRef, refreshNow, gesturesOn);
  const pulling = wheelPull.pull > 0 || wheelPull.busy ? wheelPull : touchPull;
  const swipe = useSwipeNavigation({ enabled: gesturesOn, canBack, canForward, onBack: back, onForward: forward });
  useAppShortcuts({ enabled: gesturesOn, tabs, onSelect: setTab, onBack: back, onForward: forward, onRefresh: () => void refreshNow() });
  useScrollRestoration(mainRef, contentRef, page, gesturesOn);
  useSearchShortcut({
    enabled: gesturesOn,
    onToggle: () => setSearch((current) => ({ open: !current.open, view: "all" })),
    onOpen: () => openSearch("all"),
    onOpenShortcuts: () => openSearch("shortcuts"),
  });

  if (!paired) {
    return (
      <PairScreen
        onPaired={() => {
          queryClient.clear();
          setPaired(true);
        }}
        onUseLocally={() => {
          void usePhoneLocally().then(() => {
            queryClient.clear();
            setPaired(true);
          });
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
      <Sidebar tab={page} tabs={tabs} onSelect={setTab} theme={theme} onToggleTheme={toggleTheme} device={deviceSwitcher} onSearch={() => openSearch("all")} />
      <NavRail tab={page} tabs={tabs} onSelect={setTab} theme={theme} onToggleTheme={toggleTheme} onSearch={() => openSearch("all")} />

      <div className="relative flex min-w-0 flex-1 flex-col">
        <MobileHeader
          tab={page}
          tabs={tabs}
          onSelect={setTab}
          theme={theme}
          onToggleTheme={toggleTheme}
          onSearch={() => openSearch("all")}
          device={needsSetup ? null : <DeviceSwitcher className="min-w-0" triggerClassName="max-w-48" />}
        />
        <PullIndicator {...pulling} />
        <SwipeIndicator {...swipe} />
        <main ref={mainRef} className="flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto overscroll-x-none p-4 md:p-5 lg:p-6">
          <div ref={contentRef} className="mx-auto w-full max-w-[1600px]">
            {isAndroidApp ? <LinkBanner locked={!watchpower && (page === "devices" || page === "automation")} /> : null}
            {needsSetup ? null : <DeviceSwitcher className="mb-4 hidden max-w-xs md:block lg:hidden" />}
            <div key={page} className="md:animate-in md:fade-in-0 md:duration-150 motion-reduce:animate-none">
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
                    {page === "devices" ? <DevicesPage onOpenAutomation={() => setTab("automation")} onOpenSettings={() => setTab("settings")} /> : null}
                    {page === "switches" ? <SwitchesPage /> : null}
                    {page === "settings" ? <SettingsPage /> : null}
                  </>
                )}
              </Suspense>
            </div>
          </div>
        </main>
        <BottomNav tab={page} tabs={tabs} onSelect={setTab} />
        {watchpower || needsSetup ? null : <NowToasts />}
      </div>
      <SearchPalette
        open={search.open}
        onOpenChange={(open) => setSearch((current) => ({ ...current, open }))}
        view={search.view}
        onViewChange={(view) => setSearch((current) => ({ ...current, view }))}
        tabs={tabs}
        theme={theme}
        onToggleTheme={toggleTheme}
        onRefresh={() => void refreshNow()}
        onTour={() => void replayTour(goTo)}
      />
      <AppTour enabled={gesturesOn && !needsSetup && !watchpower} onDashboard={page === "dashboard"} />
    </div>
  );
}

export default function App() {
  const { theme, toggleTheme } = useTheme();
  return (
    <QueryClientProvider client={queryClient}>
      <Shell theme={theme} toggleTheme={toggleTheme} />
      <QuitGuard />
      <Toaster theme={theme} position="bottom-center" mobileOffset={{ bottom: "calc(5rem + env(safe-area-inset-bottom))" }} />
    </QueryClientProvider>
  );
}
