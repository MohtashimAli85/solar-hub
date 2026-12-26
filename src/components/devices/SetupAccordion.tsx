import type { ReactNode } from "react";
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from "@/components/ui/accordion";
import { Button } from "@/components/ui/button";
import { useGoToTarget } from "@/hooks/useGoToTarget";
import { cn } from "@/lib/utils";

export function SaveBar({
  hasErrors,
  saving,
  onDiscard,
  onSave,
  className,
}: {
  hasErrors: boolean;
  saving: boolean;
  onDiscard: () => void;
  onSave: () => void;
  className?: string;
}) {
  return (
    <div
      className={cn(
        "sticky bottom-0 flex flex-wrap items-center justify-between gap-x-3 gap-y-2 rounded-b-lg border-t border-border bg-card/95 px-4 py-3 backdrop-blur sm:px-5",
        className,
      )}
    >
      <p className="text-sm text-muted-foreground">{hasErrors ? "Fix the highlighted fields to save." : "You have unsaved changes."}</p>
      <div className="flex gap-2">
        <Button variant="outline" size="sm" onClick={onDiscard}>
          Discard
        </Button>
        <Button size="sm" onClick={onSave} disabled={hasErrors || saving}>
          {saving ? "Saving…" : "Save changes"}
        </Button>
      </div>
    </div>
  );
}

export interface SetupState {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

export function SetupAccordion({
  anchor,
  open,
  onOpenChange,
  dirty,
  hasErrors,
  saving,
  onDiscard,
  onSave,
  children,
}: SetupState & {
  anchor: string;
  dirty: boolean;
  hasErrors: boolean;
  saving: boolean;
  onDiscard: () => void;
  onSave: () => void;
  children: ReactNode;
}) {
  const ref = useGoToTarget(anchor, { onReveal: () => onOpenChange(true) });
  return (
    <div ref={ref} className="rounded-b-lg border-t border-border">
      <Accordion value={open ? ["setup"] : []} onValueChange={(value) => onOpenChange(value.includes("setup"))}>
        <AccordionItem value="setup">
          <AccordionTrigger className="items-center px-4 py-3 text-sm hover:no-underline sm:px-5">Setup</AccordionTrigger>
          <AccordionContent className="@container h-auto space-y-5 px-4 pb-4 text-sm sm:px-5 [&_p:not(:last-child)]:mb-0">
            {children}
          </AccordionContent>
        </AccordionItem>
      </Accordion>
      {dirty ? <SaveBar hasErrors={hasErrors} saving={saving} onDiscard={onDiscard} onSave={onSave} /> : null}
    </div>
  );
}
