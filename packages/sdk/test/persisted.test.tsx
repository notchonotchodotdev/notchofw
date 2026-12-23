import { beforeEach, describe, expect, it, vi } from "vitest";
import { bindStorage, persistedStore, type SyncStorage } from "../src/persisted.ts";

/** An in-memory storage that enforces §11.5 the way the host's does: JSON only, a quota, and the permission. */
function fakeStorage(quota = 100) {
  const saved = new Map<string, string>();
  const storage = {
    declared: true,
    writes: 0,
    get(key: string) {
      if (!storage.declared) throw new Error("add `storage` to permissions in notcho.json");
      const json = saved.get(key);
      return json === undefined ? undefined : JSON.parse(json);
    },
    set(key: string, value: unknown) {
      if (!storage.declared) throw new Error("add `storage` to permissions in notcho.json");
      const json = JSON.stringify(value);
      if (json === undefined || Number.isNaN(value)) throw new TypeError("not JSON-serialisable");
      if (json.length > quota) throw new Error("StorageQuotaError");
      storage.writes++;
      saved.set(key, json);
    },
  } satisfies SyncStorage & Record<string, unknown>;
  return { storage, saved };
}

let fake = fakeStorage();
beforeEach(() => {
  fake = fakeStorage();
  bindStorage(fake.storage);
});

describe("persistedStore", () => {
  it("starts from the initial value when storage has none", () => {
    expect(persistedStore("count", 3).get()).toBe(3);
  });

  it("starts from the stored value when storage has one", () => {
    fake.saved.set("count", "7");
    expect(persistedStore("count", 3).get()).toBe(7);
  });

  it("writes each new value through to storage, a value or a function of the current one", () => {
    const count = persistedStore("count", 0);
    const listener = vi.fn();
    count.subscribe(listener);
    count.set(1);
    count.set((n) => n + 1);
    expect(fake.saved.get("count")).toBe("2");
    expect(listener.mock.calls).toEqual([[1], [2]]);
  });

  it("doesn't write the same value", () => {
    const name = persistedStore("name", "a");
    name.set("a");
    expect(fake.storage.writes).toBe(0);
  });

  it.each([
    ["isn't JSON-serialisable", () => {}, "not JSON-serialisable"],
    ["exceeds the quota", "x".repeat(200), "StorageQuotaError"],
  ])("throws when the value %s, leaving the value unchanged", (_, value, error) => {
    const kept = persistedStore<unknown>("kept", "before");
    const listener = vi.fn();
    kept.subscribe(listener);
    expect(() => kept.set(value)).toThrow(error);
    expect(kept.get()).toBe("before");
    expect(listener).not.toHaveBeenCalled();
  });

  it("throws synchronously when the storage permission is missing", () => {
    fake.storage.declared = false;
    const locked = persistedStore("locked", 0);
    expect(() => locked.get()).toThrow("add `storage` to permissions");
    expect(() => locked.set(1)).toThrow("add `storage` to permissions");
  });

  it("reads storage once, on first use, so it can be created before the plugin loads", () => {
    const get = vi.spyOn(fake.storage, "get");
    const early = persistedStore("early", 0);
    expect(get).not.toHaveBeenCalled();
    early.get();
    early.get();
    expect(get).toHaveBeenCalledTimes(1);
  });

  it("is an error to use before the host gives the plugin its storage", async () => {
    vi.resetModules();
    const fresh = await import("../src/persisted.ts");
    expect(() => fresh.persistedStore("soon", 0).get()).toThrow(
      'persistedStore "soon" was used before the plugin loaded. Read it in a component, a handler or onLoad.',
    );
  });
});
