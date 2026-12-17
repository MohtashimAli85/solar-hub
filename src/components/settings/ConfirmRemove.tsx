import { useState, type ReactNode } from "react";
import { Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";

type Props = {
  label: string;
  question: ReactNode;
  busy?: boolean;
  size?: "default" | "sm";
  onConfirm: () => void;
};

export function ConfirmRemove({ label, question, busy, size, onConfirm }: Props) {
  const [asking, setAsking] = useState(false);

  if (!asking) {
    return (
      <Button variant="ghost" size={size} onClick={() => setAsking(true)} disabled={busy}>
        <Trash2 /> {label}
      </Button>
    );
  }

  return (
    <div className="w-full space-y-2 rounded-md border border-border bg-muted p-3">
      <p className="text-sm">{question}</p>
      <div className="flex flex-wrap gap-2">
        <Button
          variant="destructive"
          size="sm"
          disabled={busy}
          onClick={() => {
            setAsking(false);
            onConfirm();
          }}
        >
          Remove
        </Button>
        <Button variant="outline" size="sm" onClick={() => setAsking(false)}>
          Cancel
        </Button>
      </div>
    </div>
  );
}
