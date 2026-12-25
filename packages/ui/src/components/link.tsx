/** @jsxImportSource @notcho/sdk */
import { type Child, openUrl, Pressable, Text } from "@notcho/sdk";
import { useTheme } from "../provider.tsx";

/** The URLs `openUrl` opens (§11.3). */
export type LinkUrl = `https://${string}` | `mailto:${string}`;

export interface LinkProps {
  href: LinkUrl;
  label: string;
}

/**
 * Text that opens `href` when pressed (expanded slot only). It needs the `openUrl` permission: without it a press
 * throws `PermissionNotDeclaredError`, as `openUrl` does.
 */
export function Link({ href, label }: LinkProps): Child {
  const t = useTheme();
  if (!/^(https:\/\/|mailto:)/.test(href)) throw new TypeError(`Link takes an https:// or mailto: URL, not ${JSON.stringify(href)}.`);
  return (
    <Pressable onPress={() => openUrl(href)} accessibilityRole="link">
      <Text value={label} style={t.text.body.style} weight={t.text.body.weight} color={t.colors.accent} />
    </Pressable>
  );
}
