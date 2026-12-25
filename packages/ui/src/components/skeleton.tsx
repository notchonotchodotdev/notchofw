/** @jsxImportSource @notcho/sdk */
import { type Child, Stack } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

export interface SkeletonProps extends LayoutProps {
  width: number;
  radius?: number;
}

/** A placeholder block while data loads, shimmering (still under Reduce Motion), hidden from VoiceOver. */
export function Skeleton({ height, radius, ...layout }: SkeletonProps): Child {
  const t = useTheme();
  return (
    <Stack
      height={height ?? t.size.icon.md}
      radius={radius ?? t.radius.sm}
      background={t.colors.surfaceRaised}
      animation="shimmer"
      accessibilityHidden
      {...layout}
    />
  );
}
