import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader } from "@/components/ui/card";
import type { Appliance } from "@/lib/types";
import { Trash2 } from "lucide-react";
import { SectionTitle } from "./shared";

export function AppliancesCard({
  appliances,
  pending,
  onForget,
}: {
  appliances: Appliance[];
  pending: boolean;
  onForget: (name: string) => void;
}) {
  return (
    <Card>
      <CardHeader>
        <SectionTitle eyebrow="Other appliances" title="Known by their size" />
      </CardHeader>
      <CardContent>
        {appliances.length === 0 ? (
          <p className="text-sm text-muted-foreground">
            None yet. When something the app can't place is on, name it under Solar loads on the dashboard and it shows up here.
          </p>
        ) : (
          <ul className="divide-y divide-border">
            {appliances.map((appliance) => (
              <li key={appliance.name} className="flex items-center justify-between gap-3 py-2 text-sm">
                <span className="min-w-0">
                  <span className="font-medium">{appliance.name}</span>{" "}
                  <span className="tabular-nums text-muted-foreground">
                    about {Math.round(appliance.watts)} W
                    {appliance.minutes != null ? ` · runs about ${Math.round(appliance.minutes)} min` : ""}
                  </span>
                </span>
                <Button size="sm" variant="ghost" onClick={() => onForget(appliance.name)} disabled={pending} aria-label={`Forget the ${appliance.name}`}>
                  <Trash2 /> Forget
                </Button>
              </li>
            ))}
          </ul>
        )}
      </CardContent>
    </Card>
  );
}
