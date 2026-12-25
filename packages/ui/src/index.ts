// @notcho/ui (spec §11.9): theme tokens, the theme provider and the variants helper for composed components.
export { ThemeProvider, useTheme } from "./provider.tsx";
export {
  type ColorName,
  createTheme,
  defaultTheme,
  type TextRole,
  type Theme,
  type ThemeColor,
  type ThemeOverrides,
  useColorScheme,
} from "./theme.ts";
export { type VariantProps, type VariantSelection, variants } from "./variants.ts";
