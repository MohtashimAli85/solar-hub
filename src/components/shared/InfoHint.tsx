import { Info } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";

export function InfoHint({ text, label = "What does this mean?" }: { text: string; label?: string }) {
  return (
    <Popover>
      <PopoverTrigger
        openOnHover
        delay={150}
        render={
          <Button
            variant="ghost"
            size="icon"
            aria-label={label}
            data-tour="info"
            className="inline-flex size-4 align-middle pointer-coarse:size-5"
          />
        }
      >
        <Info className="size-3.5" />
      </PopoverTrigger>
      <PopoverContent side="top" className="w-auto max-w-64">
        {text}
      </PopoverContent>
    </Popover>
  );
}
