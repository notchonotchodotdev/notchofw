import type { ComponentProps } from "@notcho/sdk";

/** A §10.5 colour name; each host maps it to its system colour. */
export type ColorName =
  | "primary"
  | "secondary"
  | "tertiary"
  | "accent"
  | "red"
  | "orange"
  | "yellow"
  | "green"
  | "mint"
  | "teal"
  | "cyan"
  | "blue"
  | "indigo"
  | "purple"
  | "pink"
  | "brown"
  | "gray"
  | "white"
  | "black";

/** A colour name or a hex value. The types check only the `#`; the core checks every colour on the wire (§10.2). */
export type ThemeColor = ColorName | `#${string}`;

/** A text role: one of `Text`'s styles and a weight, since the wire has no free font size (§10.5). */
export interface TextRole {
  style: NonNullable<ComponentProps<"Text">["style"]>;
  weight: NonNullable<ComponentProps<"Text">["weight"]>;
}

/** The design tokens every `@notcho/ui` component reads through `useTheme()` (ADR 0019). */
export interface Theme {
  colors: {
    foreground: ThemeColor;
    muted: ThemeColor;
    subtle: ThemeColor;
    accent: ThemeColor;
    surface: ThemeColor;
    surfaceRaised: ThemeColor;
    border: ThemeColor;
    success: ThemeColor;
    warning: ThemeColor;
    danger: ThemeColor;
    info: ThemeColor;
  };
  text: { title: TextRole; body: TextRole; label: TextRole; caption: TextRole };
  space: { xs: number; sm: number; md: number; lg: number; xl: number };
  radius: { sm: number; md: number; lg: number; full: number };
  size: { icon: { sm: number; md: number; lg: number }; control: { sm: number; md: number } };
}

/** Any subset of a theme's tokens, at any depth. */
export type ThemeOverrides = DeepPartial<Theme>;
type DeepPartial<T> = { [K in keyof T]?: T[K] extends object ? DeepPartial<T[K]> : T[K] };

/**
 * The dark theme, since the notch is always dark (§10.5). Colours are names where the host has a system colour, so it
 * draws them natively; the two raised greys have none, so they are macOS's dark `systemGray6` and `separator` in hex.
 */
export const defaultTheme: Theme = {
  colors: {
    foreground: "primary",
    muted: "secondary",
    subtle: "tertiary",
    accent: "accent",
    surface: "black",
    surfaceRaised: "#1c1c1e",
    border: "#38383a",
    success: "green",
    warning: "orange",
    danger: "red",
    info: "blue",
  },
  text: {
    title: { style: "headline", weight: "semibold" },
    body: { style: "body", weight: "regular" },
    label: { style: "subheadline", weight: "medium" },
    caption: { style: "caption", weight: "regular" },
  },
  space: { xs: 2, sm: 4, md: 8, lg: 12, xl: 16 },
  radius: { sm: 4, md: 8, lg: 12, full: 999 },
  size: { icon: { sm: 12, md: 16, lg: 24 }, control: { sm: 24, md: 32 } },
};

/** `base` with `overrides` merged in at every depth; neither is changed. */
export function mergeTheme(base: Theme, overrides: ThemeOverrides): Theme {
  return merge(base, overrides) as Theme;
}

function merge(base: object, overrides: object): object {
  const out: Record<string, unknown> = { ...base };
  for (const [key, value] of Object.entries(overrides)) {
    out[key] = typeof value === "object" ? merge(out[key] as object, value) : value;
  }
  return out;
}

/** `defaultTheme` with `overrides` merged in; tokens they leave out keep their defaults. */
export const createTheme = (overrides: ThemeOverrides): Theme => mergeTheme(defaultTheme, overrides);

/** The panel's colour scheme. Always `"dark"` today: the notch is always dark (§10.5). */
export const useColorScheme = (): "dark" | "light" => "dark";
