/** @jsxImportSource @notcho/sdk */
import { type Child, openUrl, Pressable, Stack, Text } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

// A refused open is the user's choice, not the plugin's bug: nothing opens, and an unhandled rejection would report one.
const ignore = () => {};

/** The URLs `openUrl` opens (§11.3). */
export type LinkUrl = `https://${string}` | `mailto:${string}`;

export interface LinkProps extends LayoutProps {
  href: LinkUrl;
  label: string;
  /** Called when the open is refused: the user denied `openUrl`, or the press fell outside the gesture window. */
  onError?: (error: unknown) => void;
}

/**
 * Text that opens `href` when pressed (expanded slot only). It needs the `openUrl` permission: without it a press
 * throws `PermissionNotDeclaredError`, as `openUrl` does; a later refusal goes to `onError`.
 */
export function Link({ href, label, onError = ignore, ...layout }: LinkProps): Child {
  const t = useTheme();
  if (!/^(https:\/\/|mailto:)/.test(href))
    throw new TypeError(`Link takes an https:// or mailto: URL, not ${JSON.stringify(href)}.`);
  return (
    <Pressable onPress={() => openUrl(href).catch(onError)} accessibilityRole="link" {...layout}>
      <Stack height={t.size.control.sm} minWidth={t.size.control.sm} justify="center">
        <Text value={label} style={t.text.body.style} weight={t.text.body.weight} color={t.colors.accent} />
      </Stack>
    </Pressable>
  );
}
