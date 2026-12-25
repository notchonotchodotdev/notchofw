/** @jsxImportSource @notcho/sdk */
import { type Child, type ComponentProps, Icon, Image, Overlay, Text } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

export interface AvatarProps extends LayoutProps {
  /** Who it shows: VoiceOver reads it, and its initials show until the image loads, or if it fails. */
  name: string;
  src?: ComponentProps<"Image">["src"];
  size?: "sm" | "md";
}

/** The first letters of the first and last words, in logical order (so right-to-left names stay right). */
export function initials(name: string): string {
  const words = name.split(/\s/).filter(Boolean);
  const first = (word: string | undefined) =>
    word === undefined ? "" : String.fromCodePoint(word.codePointAt(0) as number);
  return (first(words[0]) + (words.length > 1 ? first(words.at(-1)) : "")).toUpperCase();
}

/**
 * A person's picture in a circle. A failed image sends the plugin nothing (§10.5), so the initials are drawn under
 * the image: they show while it loads and stay if it fails.
 */
export function Avatar({ name, src, size = "md", ...layout }: AvatarProps): Child {
  const t = useTheme();
  const side = t.size.control[size];
  const mark = initials(name);
  return (
    <Overlay
      width={side}
      height={side}
      radius={t.radius.full}
      background={t.colors.surfaceRaised}
      accessibilityRole="image"
      accessibilityValue={name}
      {...layout}
    >
      {mark ? (
        <Text value={mark} style={t.text.caption.style} weight="semibold" color={t.colors.muted} accessibilityHidden />
      ) : (
        <Icon name="user" size={t.size.icon.md} color={t.colors.muted} accessibilityHidden />
      )}
      {src && <Image src={src} width={side} height={side} fit="cover" accessibilityHidden />}
    </Overlay>
  );
}
