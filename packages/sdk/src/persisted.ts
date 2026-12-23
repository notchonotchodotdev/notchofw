import { storage } from "./storage.ts";
import { createStore, type Store } from "./stores.ts";

/**
 * A store saved under `key` in the plugin's storage (requires the `storage` permission, §11.4). It starts from the
 * stored value, else `initial`, read on first use. Each set is written through first, so a value storage rejects
 * throws and leaves the store unchanged; the core debounces the disk writes.
 */
export function persistedStore<T>(key: string, initial: T): Store<T> {
  return createStore(
    () => {
      const stored = storage.get(key);
      return stored === undefined ? initial : (stored as T);
    },
    (value) => storage.set(key, value),
  );
}
