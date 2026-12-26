import { useComputerName } from "@/hooks/useComputerName";
import { useLink } from "@/hooks/useLink";
import { useNow } from "@/hooks/useNow";
import { fmtDuration } from "@/lib/format";
import { cachedAt } from "@/lib/transport";

function ageText(iso: string, now: number): string {
  const at = new Date(iso);
  const time = at.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
  const day = at.toDateString() === new Date(now).toDateString() ? "" : `${at.toLocaleDateString("en-US", { day: "numeric", month: "short" })}, `;
  return `${day}${time}, ${fmtDuration((now - at.getTime()) / 60_000)} ago`;
}

/** A paired phone that can't reach the computer: why its controls are off, and how old what it shows is. */
export function useMacAway(): { reason: string; asOf: string | null } | null {
  const link = useLink();
  const computer = useComputerName();
  const now = useNow(30_000);
  if (link.mode !== "direct") return null;
  const at = cachedAt("get_automation_status");
  return {
    reason: `${computer({ determiner: "the", capital: true })} is offline, so nothing here can be changed or switched.`,
    asOf: at ? `As it was at ${ageText(at, now)}.` : null,
  };
}
