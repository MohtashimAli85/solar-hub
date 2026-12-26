import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { GoToAnchor } from "@/components/layout/GoToAnchor";
import type { BadgeSpec } from "@/components/shared/loads";
import { Badge } from "@/components/ui/badge";
import { Card } from "@/components/ui/card";

export function LoadCard({
  anchor,
  icon: Icon,
  name,
  badge,
  controls,
  children,
  setup,
}: {
  anchor: string;
  icon: LucideIcon;
  name: string;
  badge?: BadgeSpec;
  controls: ReactNode;
  children: ReactNode;
  setup: ReactNode;
}) {
  return (
    <GoToAnchor id={anchor}>
      <Card>
        <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2 px-4 pt-3 sm:px-5 sm:pt-4">
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <Icon className="size-4 shrink-0 text-muted-foreground" aria-hidden />
            <h3 className="text-base font-semibold tracking-tight">{name}</h3>
            {badge ? <Badge variant={badge.variant}>{badge.label}</Badge> : null}
          </div>
          <div className="ml-auto">{controls}</div>
        </div>
        <div className="@container px-4 pb-4 pt-2 sm:px-5">{children}</div>
        {setup}
      </Card>
    </GoToAnchor>
  );
}
