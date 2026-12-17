import { useLink } from "@/hooks/useLink";
import { isDesktop } from "@/lib/transport";

export function useCanEdit(): boolean {
  const link = useLink();
  return isDesktop || link.mode === "local";
}
