import { beforeEach, describe, expect, it, vi } from "vitest";
import { PermissionNotDeclaredError, StorageQuotaError } from "../src/errors.ts";
import { bindHost } from "../src/host.ts";
import { persistedStore } from "../src/persisted.ts";
import { storage } from "../src/storage.ts";
import { fakeHost } from "./fake-host.ts";

let fake = fakeHost({ stored: {} });
beforeEach(() => {
  fake = fakeHost({ stored: {} });
  bindHost(fake.host);
});
const writes = () => fake.calls.filter(([api]) => api === "storage.set").length;

describe("persistedStore", () => {
  it("starts from the initial value when storage has none", () => {
    expect(persistedStore("count", 3).get()).toBe(3);
  });

  it("starts from the stored value when storage has one", () => {
    fake = fakeHost({ stored: { count: 7 } });
    bindHost(fake.host);
    expect(persistedStore("count", 3).get()).toBe(7);
  });

  it("writes each new value through to storage, a value or a function of the current one", () => {
    const count = persistedStore("count", 0);
    const listener = vi.fn();
    count.subscribe(listener);
    count.set(1);
    count.set((n) => n + 1);
    expect(storage.get("count")).toBe(2);
    expect(listener.mock.calls).toEqual([[1], [2]]);
  });

  it("doesn't write the same value", () => {
    const name = persistedStore("name", "a");
    name.set("a");
    expect(writes()).toBe(0);
  });

  it.each([
    ["isn't JSON-serialisable", () => {}, TypeError],
    ["exceeds the quota", "x".repeat(200), StorageQuotaError],
  ])("throws when the value %s, leaving the value unchanged", (_, value, error) => {
    const kept = persistedStore<unknown>("kept", "before");
    const listener = vi.fn();
    kept.subscribe(listener);
    expect(() => kept.set(value)).toThrow(error);
    expect(kept.get()).toBe("before");
    expect(listener).not.toHaveBeenCalled();
  });

  it("throws synchronously when the storage permission is missing", () => {
    bindHost(fakeHost({ declared: [] }).host);
    const locked = persistedStore("locked", 0);
    expect(() => locked.get()).toThrow(PermissionNotDeclaredError);
    expect(() => locked.set(1)).toThrow(PermissionNotDeclaredError);
  });

  it("reads storage once, on first use, so it can be created before the plugin loads", () => {
    const get = vi.spyOn(storage, "get");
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
      "storage was used before the plugin loaded. Use it in a component, a handler or onLoad.",
    );
  });
});
