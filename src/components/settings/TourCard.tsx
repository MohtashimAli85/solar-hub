import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { goTo } from "@/lib/goto";
import { replayTour } from "@/lib/tour";

export function TourCard() {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Quick tour</CardTitle>
        <CardDescription>A short look at where things are on the Dashboard.</CardDescription>
      </CardHeader>
      <CardContent>
        <Button variant="outline" onClick={() => void replayTour(goTo)}>
          Show the tour again
        </Button>
      </CardContent>
    </Card>
  );
}
