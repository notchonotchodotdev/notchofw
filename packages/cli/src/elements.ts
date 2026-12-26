import type { JSXOpeningElement, Node } from "@babel/types";

/** An element's props by name (null for a bare `<X prop />`), or undefined when a spread hides some. */
function props(element: JSXOpeningElement): Map<string, Node | null> | undefined {
  const byName = new Map<string, Node | null>();
  for (const attribute of element.attributes) {
    if (attribute.type === "JSXSpreadAttribute") return undefined;
    byName.set(attribute.name.type === "JSXIdentifier" ? attribute.name.name : "", attribute.value ?? null);
  }
  return byName;
}

/** A prop's value when it is written as a string literal (`"x"` or `{"x"}`). */
function literal(value: Node | null | undefined): string | undefined {
  const node = value?.type === "JSXExpressionContainer" ? value.expression : value;
  return node?.type === "StringLiteral" ? node.value : undefined;
}

/** Why a `Button` or a `Menu` fails §19: an `icon` without a non-empty `label` or `accessibilityLabel`. */
export function buttonProblem(component: string, element: JSXOpeningElement): string | undefined {
  const byName = props(element);
  const given = (name: string) => byName?.has(name) && literal(byName.get(name))?.trim() !== "";
  if (!byName?.has("icon") || given("label") || given("accessibilityLabel")) return undefined;
  return `an icon-only ${component} needs an accessibilityLabel for VoiceOver`;
}

/** Whether a prop is written `{false}`. */
function isFalse(value: Node | null | undefined): boolean {
  return value?.type === "JSXExpressionContainer" && value.expression.type === "BooleanLiteral" && !value.expression.value;
}

/** Why a `Pressable` or an `Image` fails §19: VoiceOver has no name for it, and it isn't hidden (`{false}` shows it). */
export function nameProblem(component: string, element: JSXOpeningElement): string | undefined {
  const byName = props(element);
  if (byName === undefined || (byName.has("accessibilityHidden") && !isFalse(byName.get("accessibilityHidden")))) return undefined;
  const given = (name: string) => byName.has(name) && literal(byName.get(name))?.trim() !== "";
  if (component === "Pressable" && !given("accessibilityLabel")) {
    return "a Pressable needs an accessibilityLabel for VoiceOver, or accessibilityHidden";
  }
  if (component === "Image" && !given("accessibilityValue")) {
    return "an Image needs an accessibilityValue saying what it shows, for VoiceOver, or accessibilityHidden if it is decoration";
  }
  return undefined;
}

/** A prop as written: its string literal; null when it is something else or a spread may hide it; undefined when absent. */
export function stringProp(element: JSXOpeningElement, name: string): string | null | undefined {
  const byName = props(element);
  if (byName === undefined) return null;
  return byName.has(name) ? (literal(byName.get(name)) ?? null) : undefined;
}

/** An opaque hex colour's sRGB channels, 0 to 1; undefined for a name, a translucent colour or no colour. */
function opaque(color: string | null): number[] | undefined {
  const digits = /^#([0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{6}ff)$/i.exec(color ?? "")?.[1];
  if (digits === undefined) return undefined;
  const full = digits.length === 3 ? [...digits].map((d) => d + d).join("") : digits;
  return [0, 2, 4].map((at) => Number.parseInt(full.slice(at, at + 2), 16) / 255);
}

/** WCAG's relative luminance. */
const luminance = (rgb: number[]) => {
  const [r, g, b] = rgb.map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};

/**
 * Why `color` on `background` fails WCAG AA (§19): under 4.5:1 for text, 3:1 for an icon; undefined when it passes or
 * either isn't an opaque hex colour, whose contrast can't be known.
 */
export function contrastProblem(color: string, background: string | null, text: boolean): string | undefined {
  const [fg, bg] = [opaque(color), opaque(background)];
  if (fg === undefined || bg === undefined) return undefined;
  const [light, dark] = [luminance(fg), luminance(bg)].sort((a, b) => b - a) as [number, number];
  const ratio = (light + 0.05) / (dark + 0.05);
  const needed = text ? 4.5 : 3;
  if (ratio >= needed) return undefined;
  return `${color} on ${background} has a contrast of ${ratio.toFixed(2)}:1; WCAG AA needs ${needed}:1 for ${text ? "text" : "icons"}`;
}

/** The package file an `Image` shows, or why its `src` can't be one (§10.5); undefined for URLs and unknown values. */
export function imageAsset(element: JSXOpeningElement): { asset: string } | { problem: string } | undefined {
  const src = literal(props(element)?.get("src"));
  if (src === undefined || /^[a-z][a-z0-9+.-]*:/.test(src)) return undefined;
  if (/^([\\/]|[A-Za-z]:)/.test(src) || src.split(/[\\/]/).includes("..")) {
    return { problem: "an Image src is a path inside the package (no `..`, not absolute) or an https: URL" };
  }
  return { asset: src };
}
