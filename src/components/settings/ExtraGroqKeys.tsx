import { Button } from "@/components/ui/button";
import { Input, Label } from "@/components/ui/input";
import { addExtraGroqKey, extraGroqKeyCount, removeExtraGroqKey } from "@/lib/tauri";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus, Trash2 } from "lucide-react";
import { useState } from "react";

const KEY = ["extra-groq-keys"];

export function ExtraGroqKeys() {
  const queryClient = useQueryClient();
  const [key, setKey] = useState("");
  const count = useQuery({ queryKey: KEY, queryFn: extraGroqKeyCount });
  const add = useMutation({
    mutationFn: addExtraGroqKey,
    onSuccess: (next) => {
      queryClient.setQueryData(KEY, next);
      setKey("");
    },
  });
  const remove = useMutation({
    mutationFn: removeExtraGroqKey,
    onSuccess: (next) => queryClient.setQueryData(KEY, next),
  });
  const saved = count.data ?? 0;
  const error = add.error ?? remove.error;
  return (
    <div className="space-y-1.5 sm:col-span-2">
      <Label>More Groq API keys</Label>
      <p className="text-xs text-muted-foreground">
        Tried in turn when the first key is busy or out of today's free quota, before falling back to Gemini.
      </p>
      {saved > 0 ? (
        <ul className="divide-y divide-border rounded-md border border-border">
          {Array.from({ length: saved }, (_, index) => (
            <li key={index} className="flex items-center justify-between gap-3 px-3 py-1.5 text-sm">
              <span>Groq key {index + 2} · saved</span>
              <Button
                size="sm"
                variant="ghost"
                disabled={remove.isPending}
                onClick={() => remove.mutate(index)}
                aria-label={`Remove Groq key ${index + 2}`}
              >
                <Trash2 /> Remove
              </Button>
            </li>
          ))}
        </ul>
      ) : null}
      <form
        className="flex gap-1.5"
        onSubmit={(event) => {
          event.preventDefault();
          if (key.trim()) add.mutate(key.trim());
        }}
      >
        <Input type="password" placeholder="Paste another Groq key" value={key} onChange={(event) => setKey(event.target.value)} />
        <Button type="submit" variant="outline" disabled={add.isPending || !key.trim()}>
          <Plus /> Add
        </Button>
      </form>
      {error ? <p className="text-sm text-destructive">{String(error)}</p> : null}
    </div>
  );
}
