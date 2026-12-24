import type { Child, FunctionComponent } from "./element.ts";
import { hookSlot, providing } from "./reconciler.ts";

/** A value passed down the tree without props: a `Provider` sets it for its children, and `useContext` reads it. */
export interface Context<T> {
  /** Gives `value` to every `useContext(this)` below it, until a nearer `Provider` of the same context. */
  readonly Provider: FunctionComponent<{ value: T; children?: Child }>;
  /** What `useContext` returns with no `Provider` above it. */
  readonly defaultValue: T;
}

/** A new context whose consumers read `defaultValue` until a `Provider` above them gives another value. */
export function createContext<T>(defaultValue: T): Context<T> {
  const values: unknown[] = [defaultValue];
  const Provider = (props: { children?: Child }): Child => props.children;
  providing.set(Provider, values);
  return { Provider, defaultValue };
}

/**
 * The value of the nearest `context.Provider` above this component in its slot, else the context's default. A hook
 * (§11.8): call it while rendering, in the same order every render. Each slot has its own root, so a provider in one
 * slot does not reach another.
 */
export function useContext<T>(context: Context<T>): T {
  hookSlot("useContext", () => undefined);
  const values = providing.get(context.Provider) as T[];
  return values[values.length - 1] as T;
}
