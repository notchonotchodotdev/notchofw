/** @jsxImportSource @notcho/sdk */
// The pragma lets a plugin's bundler compile this file from node_modules, where the plugin's tsconfig doesn't apply.
import { type Child, createContext, useContext } from "@notcho/sdk";
import { defaultTheme, mergeTheme, type Theme, type ThemeOverrides } from "./theme.ts";

const ThemeContext = createContext(defaultTheme);

/** The nearest `ThemeProvider`'s theme, else `defaultTheme`. A hook: call it while rendering. */
export const useTheme = (): Theme => useContext(ThemeContext);

/** Overrides tokens for its children: merged over the theme above it, so an inner provider wins where it sets a token. */
export function ThemeProvider({ theme, children }: { theme: ThemeOverrides; children?: Child }): Child {
  return <ThemeContext.Provider value={mergeTheme(useTheme(), theme)}>{children}</ThemeContext.Provider>;
}
