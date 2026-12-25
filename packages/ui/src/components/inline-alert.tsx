/** @jsxImportSource @notcho/sdk */
import { Button, type Child, Icon, Stack, Text } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

const ICONS = { info: "info", success: "check-circle", warning: "alert", danger: "x-circle" } as const;

export interface InlineAlertProps extends LayoutProps {
  tone?: keyof typeof ICONS;
  title: string;
  message?: string;
  /** A button beside the text (expanded slot only). */
  action?: { label: string; onPress: () => void };
}

/** A short message in its tone's colour, announced as an alert; its action stays a button of its own. */
export function InlineAlert({ tone = "info", title, message, action, ...layout }: InlineAlertProps): Child {
  const t = useTheme();
  return (
    <Stack
      direction="row"
      spacing={t.space.md}
      align="center"
      padding={t.space.md}
      radius={t.radius.md}
      background={t.colors.surfaceRaised}
      borderColor={t.colors[tone]}
      borderWidth={1}
      {...layout}
    >
      <Icon name={ICONS[tone]} size={t.size.icon.md} color={t.colors[tone]} accessibilityHidden />
      <Stack spacing={t.space.xs} grow={1} accessibilityRole="alert">
        <Text value={title} style={t.text.label.style} weight={t.text.label.weight} color={t.colors.foreground} />
        {message && <Text value={message} style={t.text.caption.style} color={t.colors.muted} />}
      </Stack>
      {action && (
        <Button
          label={action.label}
          variant="plain"
          onPress={action.onPress}
          height={t.size.control.sm}
          minWidth={t.size.control.sm}
        />
      )}
    </Stack>
  );
}
