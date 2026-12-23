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

/** Why a `Button` fails §19: an `icon` without a non-empty `label` or `accessibilityLabel`. */
export function buttonProblem(element: JSXOpeningElement): string | undefined {
  const byName = props(element);
  const given = (name: string) => byName?.has(name) && literal(byName.get(name))?.trim() !== "";
  if (!byName?.has("icon") || given("label") || given("accessibilityLabel")) return undefined;
  return "an icon-only Button needs an accessibilityLabel for VoiceOver (spec §19)";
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
