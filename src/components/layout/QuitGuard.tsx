import { useEffect, useState } from "react";
import { Check, CircleDashed, Loader2, X } from "lucide-react";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { getQuitPrompt, makeSafeAndQuit, quitAnyway, quitDialogShown, stayOpen } from "@/lib/tauri";
import { isDesktop, listen } from "@/lib/transport";
import type { QuitPrompt, QuitStep } from "@/lib/types";

const STEP_ICONS = { waiting: CircleDashed, working: Loader2, done: Check, failed: X } as const;
const STEP_WORDS: Record<QuitStep["state"], string> = { waiting: "Waiting", working: "Working", done: "Done", failed: "Failed" };

function Step({ step, started }: { step: QuitStep; started: boolean }) {
  const Icon = STEP_ICONS[step.state];
  return (
    <li className="flex items-start gap-2">
      <Icon aria-hidden className={`mt-0.5 size-3.5 shrink-0 ${step.state === "working" ? "animate-spin motion-reduce:animate-none" : ""}`} />
      <span className="min-w-0">
        {step.label}
        {started ? <span className="text-muted-foreground"> · {STEP_WORDS[step.state]}</span> : null}
        {step.note ? <span className="block text-muted-foreground">{step.note}</span> : null}
      </span>
    </li>
  );
}

export function QuitGuard() {
  const [prompt, setPrompt] = useState<QuitPrompt | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!isDesktop) return;
    const asked = listen<QuitPrompt>("quit://asked", ({ payload }) => {
      setError(null);
      setPrompt(payload);
    });
    const changed = listen<QuitPrompt>("quit://changed", ({ payload }) => {
      setPrompt((current) => (current?.id === payload.id ? payload : current));
    });
    void asked.then(getQuitPrompt).then((waiting) => waiting && setPrompt(waiting));
    return () => {
      void asked.then((off) => off());
      void changed.then((off) => off());
    };
  }, []);

  const id = prompt?.id;
  useEffect(() => {
    if (id !== undefined) void quitDialogShown(id);
  }, [id]);

  if (!prompt) return null;

  const { working, steps } = prompt;
  const failed = !working && steps.some((step) => step.state === "failed");
  const started = working || steps.some((step) => step.state !== "waiting");

  const stay = () => {
    if (working) return;
    setPrompt(null);
    void stayOpen();
  };
  const makeSafe = () => {
    setError(null);
    makeSafeAndQuit().catch((caught: unknown) => setError(String(caught)));
  };

  return (
    <AlertDialog open onOpenChange={(open) => !open && stay()}>
      <AlertDialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto data-[size=default]:sm:max-w-md">
        <AlertDialogHeader>
          <AlertDialogTitle>{failed ? "Not everything could be made safe" : "Quit Solar Hub?"}</AlertDialogTitle>
          <AlertDialogDescription>
            {failed ? "Check what failed below. Quitting now leaves it as it is." : "Once the app is closed, nothing ends or switches these."}
          </AlertDialogDescription>
        </AlertDialogHeader>
        {failed ? null : (
          <ul className="list-disc space-y-1 pl-4 text-sm">
            {prompt.items.map((item) => (
              <li key={item}>{item}</li>
            ))}
          </ul>
        )}
        {steps.length > 0 ? (
          <div className="space-y-2 border-t pt-3 text-sm" aria-live="polite">
            <p className="font-medium">{started ? "Making safe" : "Make safe and quit will"}</p>
            <ul className="space-y-1.5">
              {steps.map((step) => (
                <Step key={step.label} step={step} started={started} />
              ))}
            </ul>
          </div>
        ) : null}
        {error ? (
          <p role="alert" className="text-sm">
            {error}
          </p>
        ) : null}
        <AlertDialogFooter>
          <AlertDialogCancel disabled={working}>Stay open</AlertDialogCancel>
          <Button variant="outline" onClick={() => void quitAnyway()}>
            Quit anyway
          </Button>
          <AlertDialogAction disabled={working} onClick={makeSafe}>
            {working ? <Loader2 className="animate-spin motion-reduce:animate-none" /> : null}
            {working ? "Making safe…" : failed ? "Try again" : "Make safe and quit"}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
