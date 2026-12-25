/** @jsxImportSource @notcho/sdk */
import { type Child, ProgressRing } from "@notcho/sdk";
import { useTheme } from "../provider.tsx";

export interface SpinnerProps {
  /** What is busy; VoiceOver reads it, since the spinner has no text. */
  label: string;
  size?: "sm" | "md" | "lg";
}

/** A busy state: an indeterminate ring, read as a progress bar with its label. */
export function Spinner({ label, size = "md" }: SpinnerProps): Child {
  const t = useTheme();
  return <ProgressRing size={t.size.icon[size]} color={t.colors.muted} accessibilityRole="progressbar" accessibilityValue={label} />;
}
