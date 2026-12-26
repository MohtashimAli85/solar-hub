import { useState, type FormEvent } from "react";
import { Check, Plug } from "lucide-react";
import { GoToAnchor } from "@/components/layout/GoToAnchor";
import { otherLoadsLine } from "@/components/shared/loads";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import type { LoadsStatus } from "@/lib/types";

export function OtherLoadsCard({
  loads,
  onName,
  pending,
  error,
}: {
  loads: LoadsStatus;
  onName: (name: string) => void;
  pending: boolean;
  error: string | null;
}) {
  const guess = loads.others.find((other) => other.name.endsWith("?"))?.name.replace(/\?+$/, "") ?? "";
  const [name, setName] = useState("");
  const line = otherLoadsLine(loads);
  if (!line) return null;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const value = (name || guess).trim();
    if (!value) return;
    onName(value);
    setName("");
  };
  return (
    <GoToAnchor id="devices.others">
      <Card>
        <CardContent className="space-y-2 pt-4 sm:pt-5">
          <div className="flex items-center gap-2">
            <Plug className="size-4 shrink-0 text-muted-foreground" aria-hidden />
            <h3 className="text-base font-semibold tracking-tight">Something else</h3>
          </div>
          <p className="break-words text-sm">{line}</p>
          <p className="text-xs text-muted-foreground">
            {error ?? "Tell the app what's on. It measures the size from the jump and knows it next time."}
          </p>
          <form className="flex max-w-sm items-center gap-2 pt-1" onSubmit={submit}>
            <Input
              value={name}
              onChange={(event) => setName(event.target.value)}
              placeholder={guess ? `${guess}?` : "What is it? e.g. kettle"}
              aria-label="What is the load that's on now?"
              maxLength={40}
            />
            <Button type="submit" size="sm" variant="outline" disabled={pending || !(name || guess).trim()}>
              <Check /> Save
            </Button>
          </form>
        </CardContent>
      </Card>
    </GoToAnchor>
  );
}
