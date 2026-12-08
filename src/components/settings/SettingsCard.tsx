import type { ReactNode } from "react";
import { GoToAnchor } from "@/components/layout/GoToAnchor";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";

export function SettingsCard({
  title,
  description,
  children,
  anchor,
  onReveal,
}: {
  title: string;
  description: ReactNode;
  children: ReactNode;
  anchor: string;
  onReveal?: () => void;
}) {
  return (
    <GoToAnchor id={anchor} onReveal={onReveal}>
      <Card>
        <CardHeader>
          <CardTitle>{title}</CardTitle>
          <CardDescription>{description}</CardDescription>
        </CardHeader>
        <CardContent>{children}</CardContent>
      </Card>
    </GoToAnchor>
  );
}
