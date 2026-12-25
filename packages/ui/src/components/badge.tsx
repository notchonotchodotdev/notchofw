/** @jsxImportSource @notcho/sdk */
import { type Child, Stack, Text } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

export interface BadgeProps extends LayoutProps {
  /** A count, hidden at 0 or less and shown as "99+" above 99, or a short label. */
  value: number | string;
  tone?: "accent" | "info" | "success" | "warning" | "danger";
}

/** A count or a short status in a capsule, small enough for a compact slot. */
export function Badge({ value, tone = "danger", ...layout }: BadgeProps): Child {
  const t = useTheme();
  if (typeof value === "number" && value <= 0) return null;
  const text = typeof value === "number" && value > 99 ? "99+" : String(value);
  return (
    <Stack
      direction="row"
      align="center"
      justify="center"
      height={t.size.icon.md}
      minWidth={t.size.icon.md}
      padding={t.space.xs}
      radius={t.radius.full}
      background={t.colors[tone]}
      {...layout}
    >
      <Text value={text} style={t.text.caption.style} weight="semibold" color={t.colors.surface} tabularDigits />
    </Stack>
  );
}
