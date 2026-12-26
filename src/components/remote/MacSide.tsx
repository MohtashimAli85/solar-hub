import type { ReactNode } from "react";
import { useMacAway } from "@/hooks/useMacAway";
import { cn } from "@/lib/utils";

/** Everything inside is the computer's to do, so it is off while the computer is out of reach. */
export function MacSide({ children, className }: { children: ReactNode; className?: string }) {
  const away = useMacAway();
  return (
    <fieldset disabled={away != null} className={cn("min-w-0", className)}>
      {children}
    </fieldset>
  );
}
