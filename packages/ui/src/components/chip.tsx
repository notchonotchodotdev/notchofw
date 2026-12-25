/** @jsxImportSource @notcho/sdk */
import { type Child, type ComponentProps, Icon, Pressable, Stack, Text } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

export interface ChipProps extends LayoutProps {
  label: string;
  icon?: ComponentProps<"Icon">["name"];
  selected?: boolean;
  /** Makes it a button (expanded slot only); without it the chip is a static tag. */
  onPress?: () => void;
}

/** A tag or filter in a capsule; pressable when it has `onPress`. */
export function Chip({ label, icon, selected = false, onPress, ...layout }: ChipProps): Child {
  const t = useTheme();
  const chip = (
    <Stack
      direction="row"
      spacing={t.space.xs}
      align="center"
      height={t.size.icon.md}
      padding={t.space.sm}
      radius={t.radius.full}
      background={selected ? t.colors.accent : t.colors.surfaceRaised}
      borderColor={t.colors.border}
      borderWidth={1}
      {...(onPress ? {} : layout)}
    >
      {icon && <Icon name={icon} size={t.size.icon.sm} color={t.colors.foreground} accessibilityHidden />}
      <Text
        value={label}
        style={t.text.label.style}
        weight={t.text.label.weight}
        color={t.colors.foreground}
        lines={1}
      />
    </Stack>
  );
  if (!onPress) return chip;
  return (
    <Pressable onPress={onPress} accessibilityRole="button" accessibilityState={{ selected }} {...layout}>
      {chip}
    </Pressable>
  );
}
