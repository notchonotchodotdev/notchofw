import { hookSlot, markDirty } from "./reconciler.ts";

/** State shared outside components, e.g. between slots (§11.4). */
export interface Store<T> {
  get(): T;
  /** Sets the value, or a function of the current one. Setting the same value (`Object.is`) does nothing. */
  set(next: T | ((current: T) => T)): void;
  /** Calls `listener` with each new value; returns the unsubscribe function. */
  subscribe(listener: (value: T) => void): () => void;
}

/** Every keyed store, by its key, so two stores can't share one and hot reload can carry their values over. */
const keyed = new Map<string, Store<unknown>>();

/** A store holding `initial`. A `key` lets hot reload keep its value, so it must be unique. */
export function store<T>(initial: T, options: { key?: string } = {}): Store<T> {
  const { key } = options;
  const made = createStore(
    () => initial,
    () => {},
  );
  if (key !== undefined) {
    if (key.startsWith("$notcho.")) throw new Error(`The store key "${key}" is notcho's: start keys with anything but $notcho.`);
    if (keyed.has(key))
      throw new Error(`Two stores have the key "${key}". Give each store its own key, so hot reload keeps the right value.`);
    keyed.set(key, made as Store<unknown>);
  }
  return made;
}

/** The keyed stores' values, for the plugin's next copy after a hot reload; one JSON can't hold is left out (§16). */
export function keptStores(): Record<string, unknown> {
  const kept: Record<string, unknown> = {};
  for (const [key, made] of keyed) {
    try {
      // `JSON.parse` of `undefined` throws too.
      kept[key] = JSON.parse(JSON.stringify(made.get()) as string);
    } catch {
      // A BigInt, a cycle or undefined: that store starts again from its initial value.
    }
  }
  return kept;
}

/** Gives each keyed store the value its last copy had; keys no store has any more are ignored. */
export function restoreStores(values: Record<string, unknown>): void {
  for (const [key, value] of Object.entries(values)) keyed.get(key)?.set(() => value);
}

/** A store whose value `load` reads on first use, and that hands each new value to `save` before taking it, so a throw leaves it unchanged. */
export function createStore<T>(load: () => T, save: (value: T) => void): Store<T> {
  let state: { value: T } | undefined;
  const current = () => (state ??= { value: load() });
  const listeners = new Set<(value: T) => void>();
  return {
    get: () => current().value,
    set(next) {
      const held = current();
      const value = typeof next === "function" ? (next as (current: T) => T)(held.value) : next;
      if (Object.is(value, held.value)) return;
      save(value);
      held.value = value;
      // A snapshot, so listeners added or removed while notifying don't change who hears this value.
      for (const listener of [...listeners]) listener(value);
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

/** The store's value, re-rendering the component whenever it changes. */
export function useStore<T>(source: Store<T>): T {
  const state = hookSlot("useStore", (instance) => {
    const slot = {
      source: undefined as Store<T> | undefined,
      update: () => {
        markDirty(instance);
        instance.root.update();
      },
      unsubscribe: () => {},
    };
    instance.disposers.push(() => slot.unsubscribe());
    return slot;
  });
  if (state.source !== source) {
    state.unsubscribe();
    state.source = source;
    state.unsubscribe = source.subscribe(state.update);
  }
  return source.get();
}
