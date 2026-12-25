import { hookSlot, markDirty } from "./reconciler.ts";

/** A dependency list: the hook reruns when any item changes (`Object.is`) or the length changes; no list means every render. */
export type Deps = readonly unknown[];

const changed = (before: Deps | undefined, after: Deps | undefined) =>
  before === undefined || after === undefined || before.length !== after.length || before.some((dep, i) => !Object.is(dep, after[i]));

/** State that survives re-renders. Setting it asks for a render, unless the value is the same; after unmount it does nothing. */
export function useState<S>(initial: S | (() => S)): [S, (next: S | ((current: S) => S)) => void] {
  return reducerHook(
    "useState",
    (current: S, next: S | ((current: S) => S)) => (typeof next === "function" ? (next as (current: S) => S)(current) : next),
    () => (typeof initial === "function" ? (initial as () => S)() : initial),
  );
}

/**
 * State changed by actions: `dispatch(action)` sets it to `reducer(state, action)`, using the latest render's `reducer`.
 * It starts as `init(initialArg)` when `init` is given, else `initialArg`. `dispatch` is the same function every render;
 * a reducer that returns the same state (`Object.is`) causes no render, and after unmount `dispatch` does nothing.
 */
export function useReducer<S, A>(reducer: (state: S, action: A) => S, initialArg: S): [S, (action: A) => void];
export function useReducer<S, A, I>(reducer: (state: S, action: A) => S, initialArg: I, init: (arg: I) => S): [S, (action: A) => void];
export function useReducer<S, A, I>(reducer: (state: S, action: A) => S, initialArg: I, init?: (arg: I) => S): [S, (action: A) => void] {
  return reducerHook("useReducer", reducer, () => (init === undefined ? (initialArg as unknown as S) : init(initialArg)));
}

function reducerHook<S, A>(kind: string, reducer: (state: S, action: A) => S, initial: () => S): [S, (action: A) => void] {
  const state = hookSlot(kind, (instance, restored) => {
    const slot = {
      value: restored === undefined ? initial() : (restored.value as S),
      reducer,
      dispatch: (action: A) => {
        if (!instance.mounted) return;
        const value = slot.reducer(slot.value, action);
        if (Object.is(value, slot.value)) return;
        slot.value = value;
        markDirty(instance);
        instance.root.update();
      },
    };
    return slot;
  });
  state.reducer = reducer;
  return [state.value, state.dispatch];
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
  return hookSlot("useRef", (_, restored) => ({ current: restored === undefined ? initial : (restored.value as T) }));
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
