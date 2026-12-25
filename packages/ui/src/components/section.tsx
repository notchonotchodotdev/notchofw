/** @jsxImportSource @notcho/sdk */
import { type Child, Stack, Text } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";
import { Card } from "./card.tsx";

export interface SectionProps extends LayoutProps {
  title: string;
  children?: Child;
}

/** A card under a header VoiceOver announces as one. */
export function Section({ title, children, ...layout }: SectionProps): Child {
  const t = useTheme();
  return (
    <Stack spacing={t.space.sm} align="stretch" {...layout}>
      <Text
        value={title}
        style={t.text.label.style}
        weight={t.text.label.weight}
        color={t.colors.muted}
        accessibilityRole="header"
      />
      <Card>{children}</Card>
    </Stack>
  );
}
