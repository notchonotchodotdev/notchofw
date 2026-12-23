import type { Color, PlainProps } from "../protocol.ts";

/** A colour (§10.5): a semantic name maps to the simulator's CSS variable for it; a hex value is used as it is. */
export const color = (value: Color | undefined) => (value === undefined ? "" : value.startsWith("#") ? value : `var(--notcho-${value})`);

export const px = (value: number | undefined) => (value === undefined ? "" : `${value}px`);

/** The layout props every component takes (§10.6); a prop left out clears its style. */
export function applyLayout(el: HTMLElement, props: PlainProps) {
  el.style.padding = px(props.padding);
  el.style.width = px(props.width);
  el.style.height = px(props.height);
  el.style.minWidth = px(props.minWidth);
  el.style.maxWidth = px(props.maxWidth);
  el.style.flexGrow = props.grow === undefined ? "" : String(props.grow);
  attribute(el, "aria-hidden", props.accessibilityHidden ? "true" : undefined);
}

/** Sets `name`, or removes it when `value` is undefined. */
export function attribute(el: Element, name: string, value: string | undefined) {
  if (value === undefined) el.removeAttribute(name);
  else el.setAttribute(name, value);
}
