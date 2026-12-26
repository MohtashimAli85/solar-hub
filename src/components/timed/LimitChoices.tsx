import { useId } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";

export interface Choice {
  key: string;
  text: string;
}

export interface ChoiceOption {
  key: string;
  label: string;
  disabled?: boolean;
  input?: { type: "number" | "time"; label: string; initial?: string; suffix?: string; min?: number; max?: number; step?: number | "any" };
}

export function choiceNumber(choice: Choice, min: number, max: number): number | null {
  const text = choice.key === "other" ? choice.text : choice.key;
  const value = Number(text);
  return text.trim() !== "" && Number.isFinite(value) && value >= min && value <= max ? value : null;
}

export function LimitChoices({
  label,
  options,
  choice,
  onChange,
  disabled,
}: {
  label: string;
  options: ChoiceOption[];
  choice: Choice;
  onChange: (choice: Choice) => void;
  disabled?: boolean;
}) {
  const id = useId();
  const input = options.find((option) => option.key === choice.key)?.input;
  return (
    <div className="space-y-1.5">
      <p id={id} className="text-xs font-medium">
        {label}
      </p>
      <div role="group" aria-labelledby={id} className="flex flex-wrap gap-2">
        {options.map((option) => {
          const selected = option.key === choice.key;
          return (
            <Button
              key={option.key}
              size="sm"
              variant={selected ? "default" : "outline"}
              aria-pressed={selected}
              className="tabular-nums"
              disabled={disabled || option.disabled}
              onClick={() => {
                if (!selected) onChange({ key: option.key, text: option.input?.initial ?? "" });
              }}
            >
              {option.label}
            </Button>
          );
        })}
      </div>
      {input ? (
        <label className="flex items-center gap-2 text-sm">
          <Input
            type={input.type}
            inputMode={input.type === "number" ? "decimal" : undefined}
            aria-label={input.label}
            min={input.min}
            max={input.max}
            step={input.step}
            disabled={disabled}
            value={choice.text}
            onChange={(event) => onChange({ ...choice, text: event.target.value })}
            className="w-32"
          />
          {input.suffix ? <span className="text-muted-foreground">{input.suffix}</span> : null}
        </label>
      ) : null}
    </div>
  );
}
