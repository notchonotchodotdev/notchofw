/** @jsxImportSource @notcho/sdk */
import { type Child, Icon } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

export interface LiveDotProps extends LayoutProps {
  /** What is live or recording; VoiceOver reads it, since the dot has no text. */
  label: string;
  tone?: "accent" | "info" | "success" | "warning" | "danger";
}

/** A live or recording dot that the host pulses, still under Reduce Motion, read as an image with its label. */
export function LiveDot({ label, tone = "danger", ...layout }: LiveDotProps): Child {
  const t = useTheme();
  return (
    <Icon
      name="circle-filled"
      size={t.size.icon.sm}
      color={t.colors[tone]}
      animation="pulse"
      accessibilityRole="image"
      accessibilityValue={label}
      {...layout}
    />
  );
}
