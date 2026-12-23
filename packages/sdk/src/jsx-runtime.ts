import type { ComponentPropsMap } from "./components.ts";
import type { Child, ComponentType, Element as SdkElement } from "./element.ts";

export { Fragment, jsx, jsx as jsxDEV, jsxs } from "./element.ts";

/** Type checking for JSX: built-in components are string tags (§10.5). */
export declare namespace JSX {
  type Element = SdkElement;
  /** Plugin components may return any child, not only an element. */
  type ElementType = ComponentType | ((props: never) => Child);
  interface IntrinsicAttributes {
    key?: string | number;
  }
  interface ElementChildrenAttribute {
    children: unknown;
  }
  interface IntrinsicElements extends ComponentPropsMap {}
}
