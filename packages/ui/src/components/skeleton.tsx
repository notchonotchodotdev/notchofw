/** @jsxImportSource @notcho/sdk */
import { type Child, Stack } from "@notcho/sdk";
import { useTheme } from "../provider.tsx";

export interface SkeletonProps {
  width: number;
  height?: number;
  radius?: number;
}

/** A static placeholder block while data loads, hidden from VoiceOver. */
export function Skeleton({ width, height, radius }: SkeletonProps): Child {
  const t = useTheme();
  return (
    <Stack
      width={width}
      height={height ?? t.size.icon.md}
      radius={radius ?? t.radius.sm}
      background={t.colors.surfaceRaised}
      accessibilityHidden
    />
  );
}
