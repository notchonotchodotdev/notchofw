/** @jsxImportSource @notcho/sdk */
import { type Child, DateText, Stack, Text, useEffect, useReducer } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

export interface CountdownProps extends LayoutProps {
  /** When it reaches zero, in epoch ms; the host stops it there. */
  endsAt: number;
  label?: string;
  /** How long before zero, in ms, it turns to the warning tone: a minute by default. */
  warnWithin?: number;
}

/**
 * A timer the host draws each second (`DateText`), so the plugin renders only once more: when it turns to the
 * warning tone near zero.
 */
export function Countdown({ endsAt, label, warnWithin = 60_000, ...layout }: CountdownProps): Child {
  const t = useTheme();
  const [, rerender] = useReducer((n: number) => n + 1, 0);
  const warnAt = endsAt - warnWithin;
  useEffect(() => {
    const wait = warnAt - Date.now();
    if (wait <= 0) return;
    const timer = setTimeout(() => rerender(undefined), wait);
    return () => clearTimeout(timer);
  }, [warnAt]);
  return (
    <Stack direction="row" spacing={t.space.sm} align="center" {...layout}>
      {label && <Text value={label} style={t.text.body.style} color={t.colors.muted} />}
      <DateText
        date={endsAt}
        style="timer"
        countsDown
        textStyle={t.text.body.style}
        weight={t.text.title.weight}
        color={Date.now() >= warnAt ? t.colors.warning : t.colors.foreground}
      />
    </Stack>
  );
}
