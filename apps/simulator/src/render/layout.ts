import type { Color, PlainProps, StackProps } from "../protocol.ts";

/** A colour (§10.5): a semantic name maps to the simulator's CSS variable for it; a hex value is used as it is. */
export const color = (value: Color | undefined) => (value === undefined ? "" : value.startsWith("#") ? value : `var(--notcho-${value})`);

export const px = (value: number | undefined) => (value === undefined ? "" : `${value}px`);

/** The layout props every component takes (§10.6); a prop left out clears its style. */
export function applyLayout(el: HTMLElement, props: PlainProps) {
  el.style.padding = px(props.padding);
  el.style.width = px(props.width);
  el.style.height = px(props.height);
  // As SwiftUI sizes it (docs/parity.md): a set size never shrinks, and nothing else has a smallest size of its own,
  // not CSS's min-content (a text's longest word).
  el.style.minWidth = px(
    props.width === undefined ? (props.minWidth ?? 0) : Math.max(props.minWidth ?? 0, Math.min(props.width, props.maxWidth ?? props.width)),
  );
  el.style.minHeight = px(props.height ?? 0);
  el.style.maxWidth = px(props.maxWidth);
  el.style.flexGrow = props.grow === undefined ? "" : String(props.grow);
  el.style.opacity = props.opacity === undefined ? "" : String(props.opacity);
  attribute(el, "aria-hidden", props.accessibilityHidden ? "true" : undefined);
}

/** The box style a container takes (§10.5); `Stack` and `Overlay` take the same props. */
type BoxProps = Pick<StackProps, "background" | "radius" | "borderColor" | "borderWidth">;

/** A container's box style (§10.5); a prop left out clears its style. */
export function applyBox(el: HTMLElement, { background, radius, borderColor, borderWidth }: BoxProps) {
  el.style.backgroundColor = color(background);
  el.style.borderRadius = px(radius);
  // A rounded box clips its children to its corners, as SwiftUI's `clipShape` does.
  el.style.overflow = radius ? "hidden" : "";
  const width = borderWidth ?? (borderColor === undefined ? 0 : 1);
  // An outline inset by its width is a border inside the box, as SwiftUI's `strokeBorder`: it moves no layout.
  el.style.outlineStyle = width ? "solid" : "";
  el.style.outlineWidth = width ? px(width) : "";
  el.style.outlineColor = width ? color(borderColor ?? "tertiary") : "";
  el.style.outlineOffset = width ? px(-width) : "";
}

/** Sets `name`, or removes it when `value` is undefined. */
export function attribute(el: Element, name: string, value: string | undefined) {
  if (value === undefined) el.removeAttribute(name);
  else el.setAttribute(name, value);
}
