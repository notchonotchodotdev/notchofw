/** @jsxImportSource @notcho/sdk */
import { type Child, Icon, Pressable, Stack, Text } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

export interface CheckboxProps extends LayoutProps {
  label: string;
  checked: boolean;
  /** Called with the state a press asks for; the checkbox shows `checked` until you pass the new one. */
  onChange: (checked: boolean) => void;
  /** Sends nothing and is announced dimmed. */
  disabled?: boolean;
}

/** A box VoiceOver reads as a checked or unchecked checkbox, beside its label (expanded slot only). */
export function Checkbox({ label, checked, onChange, disabled = false, ...layout }: CheckboxProps): Child {
  const t = useTheme();
  return (
    <Pressable
      onPress={() => onChange(!checked)}
      disabled={disabled}
      accessibilityRole="checkbox"
      accessibilityState={{ checked }}
      {...layout}
    >
      <Stack
        direction="row"
        spacing={t.space.md}
        align="center"
        height={t.size.control.sm}
        minWidth={t.size.control.sm}
      >
        <Stack
          width={t.size.icon.md}
          height={t.size.icon.md}
          radius={t.radius.sm}
          align="center"
          justify="center"
          background={checked ? t.colors.accent : t.colors.surfaceRaised}
          borderColor={t.colors.border}
          borderWidth={1}
        >
          {checked && <Icon name="check" size={t.size.icon.sm} color={t.colors.foreground} accessibilityHidden />}
        </Stack>
        <Text
          value={label}
          style={t.text.body.style}
          weight={t.text.body.weight}
          color={disabled ? t.colors.subtle : t.colors.foreground}
          lines={1}
        />
      </Stack>
    </Pressable>
  );
}
