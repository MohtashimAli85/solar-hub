import type { ReactNode } from "react";
import { cn } from "@/lib/utils";
import { useGoToTarget, type GoToTargetOptions } from "@/hooks/useGoToTarget";

interface GoToAnchorProps extends GoToTargetOptions {
  id: string;
  children: ReactNode;
  className?: string;
}

export function GoToAnchor({ id, onReveal, children, className }: GoToAnchorProps) {
  const ref = useGoToTarget(id, { onReveal });
  return (
    <div ref={ref} className={cn("rounded-lg", className)}>
      {children}
    </div>
  );
}
