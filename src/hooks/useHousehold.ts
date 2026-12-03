import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { addDevice, copyProductionDevices, getHousehold, removeDevice, updateDevice } from "@/lib/tauri";
import type { ApplianceSpec, DeviceKind, Household, HouseholdDevice } from "@/lib/types";

export const HOUSEHOLD_KEY = ["household"] as const;

export function useHousehold() {
  const queryClient = useQueryClient();
  const household = useQuery({ queryKey: HOUSEHOLD_KEY, queryFn: getHousehold });

  const settle = (next: Household) => {
    queryClient.setQueryData(HOUSEHOLD_KEY, next);
    void queryClient.invalidateQueries({ queryKey: ["automation"] });
  };

  const add = useMutation({
    mutationFn: ({ kind, name, appliance }: { kind: DeviceKind; name: string; appliance?: ApplianceSpec }) =>
      addDevice(kind, name, appliance ?? null),
    onSuccess: settle,
  });
  const update = useMutation({ mutationFn: (device: HouseholdDevice) => updateDevice(device), onSuccess: settle });
  const remove = useMutation({ mutationFn: (id: string) => removeDevice(id), onSuccess: settle });
  const copyFromProduction = useMutation({ mutationFn: copyProductionDevices, onSuccess: settle });

  return { household, add, update, remove, copyFromProduction };
}
