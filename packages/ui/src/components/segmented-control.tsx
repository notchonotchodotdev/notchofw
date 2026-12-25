/** @jsxImportSource @notcho/sdk */
import { type Child, Pressable, Stack, Text } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

export interface SegmentedControlProps extends LayoutProps {
  /** The segments, in reading order; each `value` must be unique. A disabled one sends nothing and is announced dimmed. */
  options: readonly { value: string; label: string; disabled?: boolean }[];
  /** The selected segment's value; one that no option has selects none. */
  value: string | undefined;
  /** Called with a pressed segment's value; the control shows `value` until you pass the new one. */
  onChange: (value: string) => void;
}

/** A row of segments of which one is selected, for switching modes (expanded slot only). */
export function SegmentedControl({ options, value, onChange, ...layout }: SegmentedControlProps): Child {
  const t = useTheme();
  return (
    <Stack
      direction="row"
      spacing={t.space.xs}
      padding={t.space.xs}
      radius={t.radius.md}
      background={t.colors.surfaceRaised}
      {...layout}
    >
      {options.map((option, i) => {
        const selected = option.value === value;
        return (
          <Pressable
            key={option.value}
            onPress={() => onChange(option.value)}
            disabled={option.disabled ?? false}
            accessibilityRole="radio"
            accessibilityState={{ selected }}
            accessibilityValue={`${i + 1} of ${options.length}`}
          >
            <Stack
              height={t.size.icon.md}
              minWidth={t.size.control.sm}
              padding={t.space.sm}
              radius={t.radius.sm}
              align="center"
              justify="center"
              {...(selected && { background: t.colors.accent })}
            >
              <Text
                value={option.label}
                style={t.text.label.style}
                weight={t.text.label.weight}
                color={option.disabled ? t.colors.subtle : t.colors.foreground}
                lines={1}
              />
            </Stack>
          </Pressable>
        );
      })}
    </Stack>
  );
}
