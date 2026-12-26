/** @jsxImportSource @notcho/sdk */
import { type Child, Icon, Stack, Text } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

export interface StatProps extends LayoutProps {
  label: string;
  /** The figure, formatted as you want it shown. */
  value: string;
  /** The change since last time: a rise is green with an up arrow, a fall red with a down arrow, 0 muted; none shows unless finite. */
  delta?: number;
  /** How the change reads: a percent (0.12 is 12 %), the default, or a plain number. */
  deltaStyle?: "percent" | "decimal";
}

/** A label, a large figure and its change, for dashboard-style plugins. */
export function Stat({ label, value, delta: given, deltaStyle = "percent", ...layout }: StatProps): Child {
  const t = useTheme();
  // JSON sends NaN and Infinity as null, which the core refuses.
  const delta = Number.isFinite(given) ? given : undefined;
  const direction = delta === undefined || delta === 0 ? undefined : delta > 0 ? "up" : "down";
  const color = direction === undefined ? t.colors.muted : direction === "up" ? t.colors.success : t.colors.danger;
  return (
    <Stack spacing={t.space.xs} {...layout}>
      <Text value={label} style={t.text.caption.style} color={t.colors.muted} />
      <Text
        value={value}
        style={t.text.title.style}
        weight={t.text.title.weight}
        color={t.colors.foreground}
        tabularDigits
      />
      {delta !== undefined && (
        // The arrow is the sign, and the host formats the size of the change, so it reads alike in either direction of text.
        <Stack
          direction="row"
          spacing={t.space.xs}
          align="center"
          {...(direction && { accessibilityValue: direction === "up" ? "Up" : "Down" })}
        >
          {direction && <Icon name={`arrow-${direction}`} size={t.size.icon.sm} color={color} accessibilityHidden />}
          <Text
            format={{ number: { value: Math.abs(delta), style: deltaStyle, maximumFractionDigits: 1 } }}
            style={t.text.caption.style}
            color={color}
            tabularDigits
          />
        </Stack>
      )}
    </Stack>
  );
}
