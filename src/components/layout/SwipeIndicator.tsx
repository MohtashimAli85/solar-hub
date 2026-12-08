import { ChevronLeft, ChevronRight } from "lucide-react";
import type { SwipeState } from "@/hooks/useSwipeNavigation";
import { cn } from "@/lib/utils";

export function SwipeIndicator({ direction, progress }: SwipeState) {
  if (!direction || progress <= 0) return null;
  const Icon = direction === "back" ? ChevronLeft : ChevronRight;
  const slide = (1 - progress) * 16 * (direction === "back" ? -1 : 1);
  return (
    <div
      aria-hidden
      className={cn("pointer-events-none absolute top-1/2 z-40 -translate-y-1/2", direction === "back" ? "left-3" : "right-3")}
    >
      <div
        style={{ opacity: Math.min(1, progress * 1.5), transform: `translateX(${slide}px) scale(${0.6 + progress * 0.4})` }}
        className={cn(
          "flex size-10 items-center justify-center rounded-full border border-border bg-card text-foreground shadow-sm",
          progress >= 1 && "bg-accent text-accent-foreground",
        )}
      >
        <Icon className="size-5" />
      </div>
    </div>
  );
}
