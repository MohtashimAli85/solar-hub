import { Sparkles } from "lucide-react";
import { clock, modelLabel } from "@/components/automation/shared";
import { quietReason } from "@/components/shared/loads";
import { Button } from "@/components/ui/button";
import type { AutomationStatus, LoadsAiStatus } from "@/lib/types";

function AiPlan({ ai, onAsk, asking, canAsk, off }: { ai: LoadsAiStatus; onAsk: () => void; asking: boolean; canAsk: boolean; off: boolean }) {
  const summary =
    ai.mode === "ai"
      ? `AI plan${ai.model ? ` · ${modelLabel(ai.model)}` : ""}${ai.at ? ` · ${clock(ai.at)}` : ""}`
      : ai.mode === "fallback"
        ? "App's own plan · the AI's answer failed the checks"
        : "App's own plan";
  const detail =
    ai.mode === "ai" ? ai.reason : ai.mode === "fallback" ? null : "The AI plans the loads when an AI provider is set up in Settings.";
  const problems = ai.mode === "fallback" ? ai.problems : [];
  return (
    <div className="flex flex-wrap items-start justify-between gap-2">
      <details className="group min-w-0 flex-1 basis-56 text-xs text-muted-foreground">
        <summary className="flex min-h-8 cursor-pointer list-none flex-wrap items-center gap-1.5 rounded focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">
          <Sparkles className="size-3" aria-hidden />
          {summary}
          {detail || problems.length ? <span className="underline underline-offset-2 group-open:hidden">Why?</span> : null}
        </summary>
        {detail ? <p className="mt-2 max-w-prose text-sm leading-relaxed">{detail}</p> : null}
        {problems.length ? (
          <div className="mt-2 max-w-prose space-y-1 text-sm leading-relaxed">
            <p>The AI's plan was turned down because:</p>
            <ul className="list-disc space-y-1 pl-5">
              {problems.map((problem) => (
                <li key={problem}>{problem}</li>
              ))}
            </ul>
          </div>
        ) : null}
      </details>
      {canAsk ? (
        <div className="flex flex-col items-end gap-1">
          <Button size="sm" variant="outline" onClick={onAsk} disabled={asking || off}>
            <Sparkles className={asking ? "animate-pulse motion-reduce:animate-none" : undefined} /> {asking ? "Asking the AI…" : "Ask the AI now"}
          </Button>
          {off ? <p className="text-micro text-muted-foreground">Turn automation on to ask.</p> : null}
        </div>
      ) : null}
    </div>
  );
}

export function LoadsOverview({
  status,
  asking,
  onAsk,
  onOpenAutomation,
  onOpenSettings,
}: {
  status: AutomationStatus;
  asking: boolean;
  onAsk: () => void;
  onOpenAutomation: () => void;
  onOpenSettings: () => void;
}) {
  const quiet = quietReason(status);
  const held = Boolean(status.other_controller);
  const needsSettings = held || quiet === "No AI provider";
  return (
    <div className="space-y-2">
      {quiet ? (
        <div className="flex flex-wrap items-center gap-x-4 gap-y-2 text-sm">
          <p>{held ? quiet : `${quiet}: the app won't switch loads by itself.`}</p>
          <Button size="sm" variant="outline" onClick={needsSettings ? onOpenSettings : onOpenAutomation}>
            {held ? "Pair with it in Settings" : needsSettings ? "Add one in Settings" : "Open the Automation tab"}
          </Button>
        </div>
      ) : null}
      <AiPlan ai={status.loads.ai} onAsk={onAsk} asking={asking} canAsk={!held && status.ai_configured !== false} off={!status.enabled} />
    </div>
  );
}
