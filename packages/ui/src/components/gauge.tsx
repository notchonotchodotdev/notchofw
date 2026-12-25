/** @jsxImportSource @notcho/sdk */
import { type Child, Overlay, ProgressRing, Text } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

type Tone = "accent" | "info" | "success" | "warning" | "danger";

export interface GaugeProps extends LayoutProps {
  /** 0 to 1, held within it: 1.4 draws full, a negative value or `NaN` empty. */
  value: number;
  /** What it measures; VoiceOver reads it, with the text in the middle. */
  label: string;
  /** The text in the middle; the value as a whole percent, in the user's locale, by default. */
  display?: string;
  /** The tone from each `at` up: the highest one the value reaches wins, the accent below them all. */
  thresholds?: readonly { at: number; tone: Tone }[];
  /** Its side, in points: 40 by default. */
  size?: number;
}

/** A ring filled to a value, with the value in the middle: battery, CPU or a goal. */
export function Gauge({ value, label, display, thresholds = [], size = 40, ...layout }: GaugeProps): Child {
  const t = useTheme();
  const level = Number.isNaN(value) ? 0 : Math.min(1, Math.max(0, value));
  const reached = thresholds.filter((threshold) => level >= threshold.at).sort((a, b) => a.at - b.at);
  const text = {
    style: t.text.caption.style,
    weight: t.text.label.weight,
    color: t.colors.foreground,
    tabularDigits: true,
  };
  return (
    <Overlay width={size} height={size} accessibilityRole="progressbar" accessibilityValue={label} {...layout}>
      <ProgressRing
        value={level}
        size={size}
        lineWidth={t.space.sm}
        color={t.colors[reached.at(-1)?.tone ?? "accent"]}
        accessibilityHidden
      />
      {display === undefined ? (
        <Text format={{ number: { value: level, style: "percent", maximumFractionDigits: 0 } }} {...text} />
      ) : (
        <Text value={display} {...text} />
      )}
    </Overlay>
  );
}
