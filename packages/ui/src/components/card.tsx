/** @jsxImportSource @notcho/sdk */
import { type Child, Stack } from "@notcho/sdk";
import { useTheme } from "../provider.tsx";
import { variants } from "../variants.ts";

export interface CardProps {
  variant?: "raised" | "outline";
  children?: Child;
}

/** Groups content on a raised or outlined surface. */
export function Card({ variant = "raised", children }: CardProps): Child {
  const t = useTheme();
  const card = variants({
    base: { spacing: t.space.md, padding: t.space.lg, radius: t.radius.lg, background: t.colors.surfaceRaised },
    variants: {
      variant: { raised: {}, outline: { background: t.colors.surface, borderColor: t.colors.border, borderWidth: 1 } },
    },
  });
  return <Stack {...card({ variant })}>{children}</Stack>;
}
