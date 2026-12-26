import { useState } from "react";
import { Button } from "@/components/ui/button";

export function CorrectButton({ label, onClick }: { label?: string; onClick: () => void }) {
  return (
    <Button size="sm" variant="outline" aria-expanded={false} aria-label={label} onClick={onClick}>
      App is wrong? Correct it
    </Button>
  );
}

export function CorrectionPanel({
  question,
  hint,
  choices,
  disabled,
  onClose,
}: {
  question: string;
  hint: string;
  choices: { label: string; run: () => Promise<unknown> }[];
  disabled?: boolean;
  onClose?: () => void;
}) {
  const [error, setError] = useState<string | null>(null);
  const [sending, setSending] = useState(false);
  const choose = async (run: () => Promise<unknown>) => {
    setError(null);
    setSending(true);
    try {
      await run();
      onClose?.();
    } catch (caught) {
      setError(`Couldn't update the app: ${String(caught)}`);
    } finally {
      setSending(false);
    }
  };
  return (
    <div className="space-y-2 rounded-lg border border-border p-3">
      <div>
        <p className="text-sm font-medium">{question}</p>
        <p className="text-micro text-muted-foreground">{hint}</p>
      </div>
      <div role="group" aria-label={question} className="flex flex-wrap gap-2">
        {choices.map((choice) => (
          <Button
            key={choice.label}
            size="sm"
            variant="outline"
            className="tabular-nums"
            disabled={disabled || sending}
            onClick={() => void choose(choice.run)}
          >
            {choice.label}
          </Button>
        ))}
        {onClose ? (
          <Button size="sm" variant="ghost" onClick={onClose}>
            Close
          </Button>
        ) : null}
      </div>
      {error ? (
        <p role="alert" className="break-words text-sm text-destructive">
          {error}
        </p>
      ) : null}
    </div>
  );
}
