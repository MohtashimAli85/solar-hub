import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export function SwitchRow({
  title,
  state,
  action,
  description,
  control,
  dim,
  className,
}: {
  title: string;
  state?: string;
  action?: ReactNode;
  description: ReactNode;
  control: ReactNode;
  dim?: boolean;
  className?: string;
}) {
  return (
    <div className={cn("flex items-center justify-between gap-3", dim && "opacity-60", className)}>
      <div className="min-w-0">
        <p className="text-sm font-medium">
          {title}
          {state ? <span className="text-xs text-muted-foreground"> {state}</span> : null}
          {action ? <> <span className="text-xs text-muted-foreground">·</span> {action}</> : null}
        </p>
        <p className="text-micro leading-snug text-muted-foreground">{description}</p>
      </div>
      {control}
    </div>
  );
}
