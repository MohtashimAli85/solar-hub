import { isPhoneOnItsOwn, listen, mirrorAutomationToPhone, type UnlistenFn } from "@/lib/transport";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { goTo } from "@/lib/goto";
import {
  answerGeyserCloudy,
  answerLoadsQuestion,
  hotplateDone,
  editLoad,
  forceAutomationCheck,
  releaseModeHold,
  refreshForecast,
  getAutomationConfig,
  getAutomationDecisions,
  getAutomationInsights,
  getAutomationStatus,
  getGeyserTopups,
  setGeyserTopups,
  getGeyserBoost,
  saveGeyserBoost,
  resumeGeyser,
  markGeyserDone,
  switchGeyser,
  nameLoad,
  markWaterDone,
  openRecordsFolder,
  readScooterNow,
  sendTestNotification,
  skipHotplateToday,
  skipScooterToday,
  updateAutomationConfig,
} from "@/lib/tauri";
import type { AutomationConfig, AutomationStatus, GeyserBoost, GeyserTopups, LoadEdit } from "@/lib/types";

export const STATUS_KEY = ["automation", "status"] as const;
const CONFIG_KEY = ["automation", "config"] as const;
const TOPUPS_KEY = ["automation", "geyser-topups"] as const;
const BOOST_KEY = ["automation", "geyser-boost"] as const;

export function useGeyserBoost() {
  const queryClient = useQueryClient();
  const query = useQuery({ queryKey: BOOST_KEY, queryFn: getGeyserBoost, retry: false });
  const save = useMutation({
    mutationFn: (boost: GeyserBoost) => saveGeyserBoost(boost),
    onSuccess: (_result, boost) => queryClient.setQueryData(BOOST_KEY, boost),
    onError: failed("Couldn't save the cold morning boost"),
  });
  return { boost: query.data, save: save.mutate, saving: save.isPending };
}

export function useGeyserTopups() {
  const queryClient = useQueryClient();
  const query = useQuery({ queryKey: TOPUPS_KEY, queryFn: getGeyserTopups });
  const save = useMutation({
    mutationFn: (topups: GeyserTopups) => setGeyserTopups(topups),
    onMutate: async (topups) => {
      await queryClient.cancelQueries({ queryKey: TOPUPS_KEY });
      const previous = queryClient.getQueryData<GeyserTopups>(TOPUPS_KEY);
      queryClient.setQueryData(TOPUPS_KEY, topups);
      return { previous };
    },
    onError: (error, _topups, context) => {
      if (context?.previous) queryClient.setQueryData(TOPUPS_KEY, context.previous);
      failed("Couldn't save the geyser setting")(error);
    },
    onSettled: () => void queryClient.invalidateQueries({ queryKey: TOPUPS_KEY }),
  });
  return { topups: query.data, loading: query.isLoading, set: (patch: Partial<GeyserTopups>) => query.data && save.mutate({ ...query.data, ...patch }) };
}
const INSIGHTS_KEY = ["automation", "insights"] as const;
const DECISIONS_KEY = ["automation", "decisions"] as const;

const CHECK_TIMEOUT_MS = 90_000;

const failed = (what: string) => (error: unknown) => {
  toast.error(`${what}: ${String(error)}`);
};

export function useAutomation({ withInsights = false, decisionLimit = 0, enabled = true } = {}) {
  const queryClient = useQueryClient();
  const [checkRequestedAt, setCheckRequestedAt] = useState<number | null>(null);
  const [lastStatusEventAt, setLastStatusEventAt] = useState(0);
  const [forecastRequestedAt, setForecastRequestedAt] = useState<number | null>(null);

  const statusQuery = useQuery({
    queryKey: STATUS_KEY,
    queryFn: getAutomationStatus,
    refetchInterval: 10_000,
    enabled,
  });

  const configQuery = useQuery({
    queryKey: CONFIG_KEY,
    queryFn: getAutomationConfig,
  });

  const loadedConfig = configQuery.data;
  useEffect(() => {
    if (loadedConfig) mirrorAutomationToPhone(loadedConfig);
  }, [loadedConfig]);

  const insightsQuery = useQuery({
    queryKey: INSIGHTS_KEY,
    queryFn: getAutomationInsights,
    refetchInterval: 30_000,
    enabled: enabled && withInsights,
  });

  const decisionsQuery = useQuery({
    queryKey: [...DECISIONS_KEY, decisionLimit],
    queryFn: () => getAutomationDecisions(decisionLimit),
    refetchInterval: 60_000,
    enabled: enabled && decisionLimit > 0,
  });

  useEffect(() => {
    if (!enabled) return;
    let unlisten: UnlistenFn | undefined;
    listen<AutomationStatus>("automation://status", (event) => {
      setLastStatusEventAt(Date.now());
      queryClient.setQueryData(STATUS_KEY, event.payload);
      queryClient.invalidateQueries({ queryKey: INSIGHTS_KEY });
      queryClient.invalidateQueries({ queryKey: DECISIONS_KEY });
    }).then((fn) => {
      unlisten = fn;
    });
    return () => unlisten?.();
  }, [queryClient, enabled]);

  const saveConfig = useMutation({
    mutationFn: (config: AutomationConfig) => updateAutomationConfig(config),
    onSuccess: (config) => {
      toast.success("Saved");
      const wasEnabled = queryClient.getQueryData<AutomationConfig>(CONFIG_KEY)?.enabled;
      queryClient.setQueryData(CONFIG_KEY, config);
      queryClient.setQueryData(STATUS_KEY, (previous: AutomationStatus | undefined) =>
        previous ? { ...previous, enabled: config.enabled, dry_run: config.dry_run } : previous,
      );
      void queryClient.invalidateQueries({ queryKey: ["household"] });
      mirrorAutomationToPhone(config);
      if (isPhoneOnItsOwn() && !wasEnabled && config.enabled) {
        (window as unknown as { SolarHubAlerts?: { requestBatteryOptOut?: () => void } }).SolarHubAlerts?.requestBatteryOptOut?.();
        (window as unknown as { SolarHubAlerts?: { requestOverlayPermissionOnce?: () => void } }).SolarHubAlerts?.requestOverlayPermissionOnce?.();
      }
    },
    onError: (error) => {
      const message = String(error);
      toast.error(message, {
        action: message.includes("Pair this phone")
          ? { label: "Pair", onClick: () => void goTo({ tab: "settings", section: "settings.computer" }) }
          : undefined,
      });
    },
  });

  const releaseHold = useMutation({
    mutationFn: releaseModeHold,
    onSettled: () => queryClient.invalidateQueries({ queryKey: STATUS_KEY }),
  });

  const checkNow = useMutation({
    mutationFn: forceAutomationCheck,
    onMutate: () => setCheckRequestedAt(Date.now()),
    onError: (error) => {
      setCheckRequestedAt(null);
      failed("Couldn't ask the app to check")(error);
    },
  });

  useEffect(() => {
    if (checkRequestedAt == null) return;
    const id = window.setTimeout(() => setCheckRequestedAt(null), CHECK_TIMEOUT_MS);
    return () => window.clearTimeout(id);
  }, [checkRequestedAt]);

  const checking = checkNow.isPending || (checkRequestedAt != null && lastStatusEventAt < checkRequestedAt);

  const forecastRefresh = useMutation({
    mutationFn: refreshForecast,
    onMutate: () => setForecastRequestedAt(Date.now()),
    onError: (error) => {
      setForecastRequestedAt(null);
      failed("Couldn't refresh the forecast")(error);
    },
  });

  useEffect(() => {
    if (forecastRequestedAt == null) return;
    const id = window.setTimeout(() => setForecastRequestedAt(null), CHECK_TIMEOUT_MS);
    return () => window.clearTimeout(id);
  }, [forecastRequestedAt]);

  const refreshingForecast = forecastRefresh.isPending || (forecastRequestedAt != null && lastStatusEventAt < forecastRequestedAt);
  const testNotification = useMutation({
    mutationFn: sendTestNotification,
    onSuccess: () => toast.success("Test notification sent"),
  });
  const openFolder = useMutation({ mutationFn: openRecordsFolder });
  const store = (status: AutomationStatus) => queryClient.setQueryData(STATUS_KEY, status);
  const waterDone = useMutation({ mutationFn: markWaterDone, onSuccess: store, onError: failed("Couldn't mark the tank filled") });
  const geyserDone = useMutation({ mutationFn: markGeyserDone, onSuccess: store, onError: failed("Couldn't mark the water hot") });
  const geyserSwitch = useMutation({
    mutationFn: ({ watts, minutes }: { watts: number | null; minutes: number | null }) => switchGeyser(watts, minutes),
    onMutate: ({ watts }) => {
      toast(watts == null ? "Geyser switching off…" : `Geyser switching on at ${watts} W…`);
    },
    onError: failed("Couldn't switch the geyser"),
    onSettled: () => queryClient.invalidateQueries({ queryKey: STATUS_KEY }),
  });
  const geyserTruth = useMutation({
    mutationFn: (edit: LoadEdit) => editLoad(edit),
    onSuccess: (status) => {
      store(status);
      toast.success("App updated. Nothing was pressed.");
    },
  });
  const geyserResume = useMutation({
    mutationFn: resumeGeyser,
    onError: failed("Couldn't resume the geyser"),
    onSettled: () => queryClient.invalidateQueries({ queryKey: STATUS_KEY }),
  });
  const geyserCloudy = useMutation({ mutationFn: answerGeyserCloudy, onSuccess: store, onError: failed("Couldn't send your answer") });
  const scooterSkip = useMutation({
    mutationFn: skipScooterToday,
    onSuccess: (status) => {
      store(status);
      toast("Scooter skipped for today");
    },
    onError: failed("Couldn't skip the scooter"),
  });
  const loadEdit = useMutation({ mutationFn: editLoad, onSuccess: store, onError: failed("Couldn't update the app") });
  const loadCorrect = useMutation({ mutationFn: editLoad, onSuccess: store });
  const questionAnswer = useMutation({ mutationFn: (yes: boolean) => answerLoadsQuestion(yes), onSuccess: store, onError: failed("Couldn't send your answer") });
  const loadName = useMutation({ mutationFn: nameLoad, onSuccess: store });
  const hotplateFinish = useMutation({ mutationFn: hotplateDone, onSuccess: store, onError: failed("Couldn't finish the cooking session") });
  const hotplateSkip = useMutation({
    mutationFn: skipHotplateToday,
    onSuccess: (status) => {
      store(status);
      toast("Hotplate skipped for today");
    },
    onError: failed("Couldn't skip the hotplate"),
  });
  const scooterRead = useMutation({
    mutationFn: (powerCycle: boolean) => readScooterNow(powerCycle),
    onError: failed("Couldn't read the scooter"),
    onSettled: () => queryClient.invalidateQueries({ queryKey: STATUS_KEY }),
  });

  const statusReady = statusQuery.data?.ready !== false;
  const insightsReady = insightsQuery.data?.ready !== false;

  return {
    releaseHold,
    status: statusReady ? statusQuery.data : undefined,
    statusUpdatedAt: statusQuery.dataUpdatedAt,
    config: configQuery.data,
    insights: insightsReady ? insightsQuery.data : undefined,
    insightsLoading: insightsQuery.isPending || !insightsReady,
    insightsFailed: insightsQuery.isError && insightsQuery.data == null,
    statusFailed: statusQuery.isError && statusQuery.data == null,
    decisions: decisionsQuery.data,
    isLoading: statusQuery.isLoading || configQuery.isLoading,
    saveConfig,
    checkNow,
    checking,
    forecastRefresh,
    refreshingForecast,
    testNotification,
    openFolder,
    waterDone,
    geyserDone,
    geyserCloudy,
    geyserSwitch,
    geyserTruth,
    geyserResume,
    scooterRead,
    scooterSkip,
    questionAnswer,
    loadEdit,
    loadCorrect,
    loadName,
    hotplateFinish,
    hotplateSkip,
  };
}
