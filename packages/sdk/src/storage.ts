import { PermissionNotDeclaredError, StorageQuotaError } from "./errors.ts";
import { call, loaded, toJson } from "./host.ts";
import type { StorageSnapshot } from "./protocol.ts";

const encoder = new TextEncoder();
const bytes = (text: string) => encoder.encode(text).length;
/** What an entry counts against the quota: the UTF-8 bytes of its key and its JSON (§11.5). */
const size = (key: string, value: unknown) => bytes(key) + bytes(JSON.stringify(value));

const MAX_KEY_LENGTH = 256;

let held: { from: StorageSnapshot; values: Map<string, unknown>; used: number } | undefined;

/** The loaded plugin's snapshot. Throws at once when the manifest doesn't declare `storage`. */
function snapshot() {
  const { storage } = loaded("storage");
  if (storage === null)
    throw new PermissionNotDeclaredError("storage needs the `storage` permission: add `storage` to permissions in notcho.json");
  if (held?.from !== storage) {
    const values = new Map(Object.entries(storage.values));
    let used = 0;
    for (const [key, value] of values) used += size(key, value);
    held = { from: storage, values, used };
  }
  return held;
}

function checkKey(key: string) {
  if (key.length < 1 || key.length > MAX_KEY_LENGTH)
    throw new RangeError(`A storage key must be 1 to ${MAX_KEY_LENGTH} characters; got ${key.length}.`);
}

// The snapshot already has the write, so a later refusal from the core can only be reported.
const report = (error: unknown) => console.error(error);

/**
 * The plugin's key-value storage (requires `storage`, §11.5). Reads come from the snapshot the host loaded, so
 * they are synchronous; writes update it at once and go to the core, which saves them.
 */
export const storage = {
  /** The stored value, or `undefined` when the key has none. */
  get(key: string): unknown {
    return snapshot().values.get(key);
  },
  /** Stores a JSON copy of `value`. Throws, storing nothing, for a value JSON can't hold or one over the quota. */
  set(key: string, value: unknown): void {
    const held = snapshot();
    checkKey(key);
    const copy: unknown = JSON.parse(toJson(value, "storage.set"));
    const previous = held.values.has(key) ? size(key, held.values.get(key)) : 0;
    const used = held.used - previous + size(key, copy);
    const quota = held.from.quotaBytes;
    if (used > quota) throw new StorageQuotaError(`Storing ${key} would take ${used} bytes, over the plugin's quota of ${quota} bytes.`);
    call("storage.set", { key, value: copy }).catch(report);
    held.values.set(key, copy);
    held.used = used;
  },
  delete(key: string): void {
    const held = snapshot();
    checkKey(key);
    call("storage.delete", key).catch(report);
    if (held.values.has(key)) held.used -= size(key, held.values.get(key));
    held.values.delete(key);
  },
  keys(): string[] {
    return [...snapshot().values.keys()];
  },
};
