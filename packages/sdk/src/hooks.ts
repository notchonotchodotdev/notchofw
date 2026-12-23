import { hookSlot } from "./reconciler.ts";

/** A dependency list: the hook reruns when any item changes (`Object.is`) or the length changes; no list means every render. */
export type Deps = readonly unknown[];

const changed = (before: Deps | undefined, after: Deps | undefined) =>
  before === undefined || after === undefined || before.length !== after.length || before.some((dep, i) => !Object.is(dep, after[i]));

/** State that survives re-renders. Setting it asks for a render, unless the value is the same; after unmount it does nothing. */
export function useState<S>(initial: S | (() => S)): [S, (next: S | ((current: S) => S)) => void] {
  const state = hookSlot("useState", (instance) => {
    const slot = {
      value: typeof initial === "function" ? (initial as () => S)() : initial,
      set: (next: S | ((current: S) => S)) => {
        const value = typeof next === "function" ? (next as (current: S) => S)(slot.value) : next;
        if (!instance.mounted || Object.is(value, slot.value)) return;
        slot.value = value;
        instance.root.update();
      },
    };
    return slot;
  });
  return [state.value, state.set];
}

/** Runs `effect` after the render when `deps` change (every render without deps), first running the cleanup function it last returned. */
export function useEffect(effect: () => unknown, deps?: Deps): void {
  const state = hookSlot("useEffect", (instance) => {
    const slot: { instance: typeof instance; deps?: Deps | undefined; cleanup?: (() => void) | undefined } = { instance };
    instance.disposers.push(() => slot.cleanup?.());
    return slot;
  });
  if (!changed(state.deps, deps)) return;
  state.instance.pending.push(() => {
    state.deps = deps; // only once it runs: a render that throws never runs its effects
    state.cleanup?.();
    const cleanup = effect();
    state.cleanup = typeof cleanup === "function" ? (cleanup as () => void) : undefined;
  });
}

/** A mutable box that survives re-renders without causing them. */
export function useRef<T>(initial: T): { current: T } {
  return hookSlot("useRef", () => ({ current: initial }));
}

/** The value `compute` returns, recomputed only when `deps` change. */
export function useMemo<T>(compute: () => T, deps: Deps): T {
  const state = hookSlot("useMemo", () => ({ deps: undefined as Deps | undefined, value: undefined as T }));
  if (changed(state.deps, deps)) {
    state.deps = deps;
    state.value = compute();
  }
  return state.value;
}

/** `callback` itself, kept the same function until `deps` change. */
export function useCallback<T extends (...args: never[]) => unknown>(callback: T, deps: Deps): T {
  return useMemo(() => callback, deps);
}
