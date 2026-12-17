import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { getSolarSettings, updateSolarSettings } from "@/lib/tauri";
import type { AppSettings, SolarSettingsInput } from "@/lib/types";
import { computerTimeZone } from "@/lib/timeZone";
import { SOURCES_KEY } from "./useSources";

export const APP_SETTINGS_KEY = ["app-settings"] as const;

export const DEFAULT_TIME_ZONE = computerTimeZone();

export function useAppSettings() {
  const queryClient = useQueryClient();
  const settings = useQuery({ queryKey: APP_SETTINGS_KEY, queryFn: getSolarSettings });
  const save = useMutation({
    mutationFn: async (patch: Partial<SolarSettingsInput>) => {
      const current = queryClient.getQueryData<AppSettings>(APP_SETTINGS_KEY) ?? (await getSolarSettings());
      return updateSolarSettings({
        user_id: current.user_id,
        station_id: current.station_id,
        device_id: current.device_id,
        device_name: current.device_name,
        time_zone: current.time_zone || DEFAULT_TIME_ZONE,
        latitude: current.latitude,
        longitude: current.longitude,
        ...patch,
      });
    },
    onSuccess: (next) => {
      queryClient.setQueryData(APP_SETTINGS_KEY, next);
      void queryClient.invalidateQueries({ queryKey: SOURCES_KEY });
      void queryClient.invalidateQueries({ queryKey: ["watchpower", "outlook"] });
    },
  });
  return { settings, save };
}
