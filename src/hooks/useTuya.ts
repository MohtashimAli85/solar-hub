import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  addTuyaDevice,
  cancelTuyaCountdown,
  findTuyaDevices,
  findTuyaScenes,
  getTuyaEnergy,
  getTuyaNotes,
  importTuyaEnergy,
  getTuya,
  getTuyaLog,
  getTuyaStates,
  removeTuyaAccount,
  removeTuyaDevice,
  removeTuyaSchedule,
  saveTuyaAccount,
  runTuyaScene,
  saveTuyaSchedule,
  setTuyaPrice,
  setTuyaSwitch,
  updateTuyaDevice,
} from "@/lib/tauri";
import { useEffect } from "react";
import { listen } from "@/lib/transport";
import type { TuyaView } from "@/lib/types";

export const TUYA_KEY = ["tuya"] as const;
const STATES_EVERY = 15_000;

export function useTuya() {
  const queryClient = useQueryClient();
  const tuya = useQuery({ queryKey: TUYA_KEY, queryFn: getTuya });
  const configured = Boolean(tuya.data?.has_secret && tuya.data.access_id && tuya.data.uid);
  const hasDevices = (tuya.data?.devices.length ?? 0) > 0;

  const states = useQuery({
    queryKey: ["tuya", "states"],
    queryFn: getTuyaStates,
    enabled: configured && hasDevices,
    refetchInterval: STATES_EVERY,
  });
  const notes = useQuery({ queryKey: ["tuya", "notes"], queryFn: getTuyaNotes, enabled: hasDevices, refetchInterval: STATES_EVERY });
  const energy = useQuery({ queryKey: ["tuya", "energy"], queryFn: getTuyaEnergy, enabled: hasDevices, refetchInterval: 60_000 });
  const log = useQuery({ queryKey: ["tuya", "log"], queryFn: getTuyaLog, refetchInterval: STATES_EVERY });

  // The push listener announces a device change; refresh at once instead of waiting for the poll.
  useEffect(() => {
    const unlisten = listen("tuya://changed", () => {
      void queryClient.invalidateQueries({ queryKey: ["tuya", "states"] });
      void queryClient.invalidateQueries({ queryKey: ["tuya", "log"] });
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [queryClient]);

  const settle = (next: TuyaView) => queryClient.setQueryData(TUYA_KEY, next);
  const refreshStates = () => {
    void queryClient.invalidateQueries({ queryKey: ["tuya", "states"] });
    void queryClient.invalidateQueries({ queryKey: ["tuya", "log"] });
  };

  const saveAccount = useMutation({
    mutationFn: (input: { region: string; accessId: string; accessSecret: string | null; uid: string }) =>
      saveTuyaAccount(input.region, input.accessId, input.accessSecret, input.uid),
    onSuccess: settle,
  });
  const removeAccount = useMutation({
    mutationFn: removeTuyaAccount,
    onSuccess: (next) => {
      settle(next);
      refreshStates();
    },
  });
  const find = useMutation({ mutationFn: findTuyaDevices });
  const addDevice = useMutation({
    mutationFn: (input: { id: string; name: string; watts: number | null }) => addTuyaDevice(input.id, input.name, input.watts),
    onSuccess: (next) => {
      settle(next);
      refreshStates();
    },
  });
  const updateDevice = useMutation({
    mutationFn: (input: { id: string; name: string; watts: number | null; cutBelowSoc: number | null; cutOnOutage: boolean; tankSensor: string | null }) =>
      updateTuyaDevice(input.id, input.name, input.watts, input.cutBelowSoc, input.cutOnOutage, input.tankSensor),
    onSuccess: settle,
  });
  const removeDevice = useMutation({ mutationFn: removeTuyaDevice, onSuccess: settle });
  const toggle = useMutation({
    mutationFn: (input: { id: string; on: boolean; minutes?: number | null }) => setTuyaSwitch(input.id, input.on, input.minutes ?? null),
    onSuccess: refreshStates,
  });
  const cancelCountdown = useMutation({ mutationFn: cancelTuyaCountdown, onSuccess: refreshStates });
  const saveSchedule = useMutation({ mutationFn: saveTuyaSchedule, onSuccess: settle });
  const removeSchedule = useMutation({ mutationFn: removeTuyaSchedule, onSuccess: settle });
  const setPrice = useMutation({ mutationFn: setTuyaPrice, onSuccess: settle });
  const importEnergy = useMutation({
    mutationFn: importTuyaEnergy,
    onSuccess: () => void queryClient.invalidateQueries({ queryKey: ["tuya", "energy"] }),
  });
  const findScenes = useMutation({ mutationFn: findTuyaScenes });
  const runScene = useMutation({
    mutationFn: (input: { homeId: string; sceneId: string; name: string }) => runTuyaScene(input.homeId, input.sceneId, input.name),
    onSuccess: refreshStates,
  });

  return {
    tuya,
    configured,
    states,
    log,
    notes,
    energy,
    setPrice,
    importEnergy,
    findScenes,
    runScene,
    saveAccount,
    removeAccount,
    find,
    addDevice,
    updateDevice,
    removeDevice,
    toggle,
    cancelCountdown,
    saveSchedule,
    removeSchedule,
  };
}
