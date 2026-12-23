import { createStore, type Store } from "./stores.ts";

/** The plugin's storage as the host provides it (§11.5): reads come from a snapshot loaded before `onLoad`, so they are synchronous. */
export interface SyncStorage {
  /** The stored value, or `undefined` when the key has none. */
  get(key: string): unknown;
  /** Throws, storing nothing, when the value isn't JSON-serialisable, the quota is exceeded or the permission is missing. */
  set(key: string, value: unknown): void;
}

let bound: SyncStorage | undefined;

/** Gives persisted stores the plugin's storage; the runtime does this when the plugin loads. */
export function bindStorage(storage: SyncStorage): void {
  bound = storage;
}

const storageFor = (key: string) => {
  if (bound === undefined) {
    throw new Error(`persistedStore "${key}" was used before the plugin loaded. Read it in a component, a handler or onLoad.`);
  }
  return bound;
};

/**
 * A store saved under `key` in the plugin's storage (requires the `storage` permission, §11.4). It starts from the
 * stored value, else `initial`, read on first use. Each set is written through first, so a value storage rejects
 * throws and leaves the store unchanged; the core debounces the disk writes.
 */
export function persistedStore<T>(key: string, initial: T): Store<T> {
  return createStore(
    () => {
      const stored = storageFor(key).get(key);
      return stored === undefined ? initial : (stored as T);
    },
    (value) => storageFor(key).set(key, value),
  );
}
