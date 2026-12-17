import { useLink } from "@/hooks/useLink";
import { computerWord } from "@/lib/transport";

export function useComputerName() {
  useLink();
  return computerWord;
}
