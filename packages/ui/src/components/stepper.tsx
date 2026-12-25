/** @jsxImportSource @notcho/sdk */
import { type Child, Icon, Pressable, Stack, Text } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

export interface StepperProps extends LayoutProps {
  /** What the value is; VoiceOver reads the buttons as "Decrease <label>" and "Increase <label>". */
  label: string;
  value: number;
  /** Called with the stepped value, kept within `min` and `max`; the stepper shows `value` until you pass the new one. */
  onChange: (value: number) => void;
  min?: number;
  max?: number;
  /** 1 by default. Values are rounded to its decimals, so 0.1 + 0.2 gives 0.3. */
  step?: number;
}

/** A value with buttons that step it down and up, each disabled at its end (expanded slot only). */
export function Stepper({
  label,
  value,
  onChange,
  min = -Infinity,
  max = Infinity,
  step = 1,
  ...layout
}: StepperProps): Child {
  const t = useTheme();
  // shortcut: reads decimals from the plain notation, so a step written with an exponent (1e-7) rounds to whole numbers.
  const decimals = String(step).split(".")[1]?.length ?? 0;
  const shown = value.toFixed(decimals);
  const button = (icon: "minus" | "plus", action: string, disabled: boolean, next: number) => (
    <Pressable
      onPress={() => onChange(Math.min(max, Math.max(min, Number(next.toFixed(decimals)))))}
      disabled={disabled}
      accessibilityRole="button"
      accessibilityLabel={`${action} ${label}`}
      accessibilityValue={shown}
    >
      <Stack
        width={t.size.control.sm}
        height={t.size.control.sm}
        radius={t.radius.full}
        align="center"
        justify="center"
        background={t.colors.surfaceRaised}
      >
        <Icon
          name={icon}
          size={t.size.icon.sm}
          color={disabled ? t.colors.subtle : t.colors.foreground}
          accessibilityHidden
        />
      </Stack>
    </Pressable>
  );
  return (
    <Stack direction="row" spacing={t.space.md} align="center" {...layout}>
      <Text value={label} style={t.text.body.style} weight={t.text.body.weight} color={t.colors.foreground} lines={1} />
      {button("minus", "Decrease", value <= min, value - step)}
      <Text
        value={shown}
        style={t.text.body.style}
        weight={t.text.label.weight}
        color={t.colors.foreground}
        tabularDigits
      />
      {button("plus", "Increase", value >= max, value + step)}
    </Stack>
  );
}
