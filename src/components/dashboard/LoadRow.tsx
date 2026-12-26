import type { ReactNode } from "react";
import type { LucideIcon } from "lucide-react";
import type { BadgeSpec } from "@/components/shared/loads";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { LoadKind } from "@/lib/types";

export interface LoadRowItem {
  kind: LoadKind;
  icon: LucideIcon;
  name: string;
  badge: BadgeSpec;
  line: string;
  status?: string;
  primary?: { label: string; icon: LucideIcon; run: () => void; busy?: boolean };
}

const ROW_GRID = "grid grid-cols-[minmax(0,1fr)_auto_auto] items-center gap-x-3 gap-y-1.5 @lg:grid-cols-[10rem_5rem_minmax(0,1fr)_auto_auto] @lg:items-start @lg:gap-x-4";

export function LoadRowView({ item, menu }: { item: LoadRowItem; menu: ReactNode }) {
  const Icon = item.icon;
  const Action = item.primary?.icon;
  return (
    <li className="py-2.5">
      <div className={ROW_GRID}>
        <div className="flex min-w-0 items-center gap-2 @lg:min-h-8">
          <Icon className="size-4 shrink-0 text-muted-foreground" aria-hidden />
          <span className="text-sm font-semibold">{item.name}</span>
        </div>
        <Badge variant={item.badge.variant} className="justify-center justify-self-end @lg:mt-1.5 @lg:w-20 @lg:justify-self-start">
          {item.badge.label}
        </Badge>
        <div className="justify-self-end @lg:col-start-5 @lg:row-start-1">{menu}</div>
        <div className="col-span-3 flex flex-wrap items-center justify-between gap-x-3 gap-y-1.5 @lg:contents">
          <div className="min-w-0 flex-1 basis-40 space-y-1 @lg:col-span-5 @lg:row-start-2 @3xl:col-span-1 @3xl:col-start-3 @3xl:row-start-1 @3xl:min-h-8">
            <p className="break-words text-sm">{item.line}</p>
            {item.status ? <p className="whitespace-pre-line break-words text-xs text-muted-foreground">{item.status}</p> : null}
          </div>
          {item.primary && Action ? (
            <Button size="sm" variant="outline" className="ml-auto @lg:col-start-4 @lg:row-start-1" onClick={item.primary.run} disabled={item.primary.busy}>
              <Action className={item.primary.busy ? "animate-spin motion-reduce:animate-none" : undefined} /> {item.primary.label}
            </Button>
          ) : null}
        </div>
      </div>
    </li>
  );
}
