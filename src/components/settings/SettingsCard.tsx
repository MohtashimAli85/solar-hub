import type { ReactNode } from "react";
import { SectionTitle } from "@/components/automation/shared";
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

export function SettingsGroup({
  eyebrow,
  title,
  aside,
  description,
  children,
}: {
  eyebrow: string;
  title: string;
  aside?: ReactNode;
  description: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="space-y-6">
      <div className="space-y-2 border-b border-border pb-3">
        <SectionTitle eyebrow={eyebrow} title={title} aside={aside} />
        <p className="text-sm text-muted-foreground">{description}</p>
      </div>
      {children}
    </section>
  );
}
