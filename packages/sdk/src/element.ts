import type { Component } from "./protocol.ts";

/** A built-in component's name (§10.5), e.g. `"Stack"`. */
export type ComponentType = Component["type"];

/** A plugin's own component: a function of its props that returns what to render. */
export type FunctionComponent<P = Record<string, unknown>> = (props: P) => Child;

/** What JSX evaluates to: a description of a component to render, not yet rendered. */
export interface Element {
  readonly type: ComponentType | FunctionComponent<never>;
  readonly props: Readonly<Record<string, unknown>>;
  readonly key?: string;
}

/** Anything JSX accepts as a child. `null`, `undefined` and booleans render nothing. */
export type Child = Element | string | number | boolean | null | undefined | readonly Child[];

/** The automatic JSX runtime's element factory. */
export function jsx(type: Element["type"], props: Record<string, unknown>, key?: string | number): Element {
  return key === undefined ? { type, props } : { type, props, key: String(key) };
}

/** Like `jsx`; the compiler calls it for static child lists. */
export const jsxs = jsx;

/** Groups children without adding a node. */
export function Fragment(props: { children?: Child }): Child {
  return props.children;
}
