import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PermissionDeniedError, PermissionNotDeclaredError, StorageQuotaError } from "../src/errors.ts";
import { bindHost } from "../src/host.ts";
import { storage } from "../src/storage.ts";
import { fakeHost } from "./fake-host.ts";

let fake = fakeHost();
const load = (options: Parameters<typeof fakeHost>[0] = {}) => {
  fake = fakeHost(options);
  bindHost(fake.host);
};
beforeEach(() => load());
afterEach(() => vi.restoreAllMocks());

describe("storage", () => {
  it("reads synchronously from the snapshot the host loaded", () => {
    expect(storage.get("visits")).toBe(4);
    expect(storage.get("missing")).toBeUndefined();
    expect(storage.keys()).toEqual(["visits"]);
    expect(fake.calls).toEqual([]);
  });

  it("writes through to the host and updates the snapshot at once", () => {
    storage.set("endsAt", { at: 5 });
    expect(storage.get("endsAt")).toEqual({ at: 5 });
    expect(storage.keys()).toEqual(["visits", "endsAt"]);
    expect(fake.calls).toEqual([["storage.set", { key: "endsAt", value: { at: 5 } }]]);
  });

  it("keeps a JSON copy, so changing the object afterwards changes nothing stored", () => {
    const value = { at: 5 };
    storage.set("endsAt", value);
    value.at = 6;
    expect(storage.get("endsAt")).toEqual({ at: 5 });
  });

  it("deletes through the host", () => {
    storage.delete("visits");
    expect(storage.get("visits")).toBeUndefined();
    expect(storage.keys()).toEqual([]);
    expect(fake.calls).toEqual([["storage.delete", "visits"]]);
  });

  it.each([
    ["empty", ""],
    ["over 256 characters", "k".repeat(257)],
  ])("refuses a key that is %s", (_, key) => {
    expect(() => storage.set(key, 1)).toThrow(new RangeError(`A storage key must be 1 to 256 characters; got ${key.length}.`));
    expect(() => storage.delete(key)).toThrow(RangeError);
    expect(fake.calls).toEqual([]);
  });

  it("takes a key of 1 or 256 characters", () => {
    load({ quotaBytes: 1000 });
    storage.set("k", 1);
    storage.set("k".repeat(256), 1);
    expect(fake.calls).toHaveLength(2);
  });

  it.each([
    ["a function", () => {}],
    ["NaN", Number.NaN],
    ["undefined", undefined],
    ["a nested function", { run: () => {} }],
  ])("refuses %s with a TypeError, leaving storage unchanged", (_, value) => {
    expect(() => storage.set("visits", value)).toThrow(TypeError);
    expect(storage.get("visits")).toBe(4);
    expect(fake.calls).toEqual([]);
  });

  it("refuses a value over the quota with StorageQuotaError, leaving storage unchanged", () => {
    // The quota is 100 bytes; "visits" + "4" takes 7 of them.
    const thrown = (() => {
      try {
        storage.set("big", "x".repeat(100));
      } catch (error) {
        return error;
      }
    })();
    expect(thrown).toBeInstanceOf(StorageQuotaError);
    expect(thrown).toMatchObject({ message: "Storing big would take 112 bytes, over the plugin's quota of 100 bytes." });
    expect(storage.get("big")).toBeUndefined();
    expect(fake.calls).toEqual([]);
  });

  it("counts the quota in UTF-8 bytes of each key and its JSON, a replaced value counting once", () => {
    load({ stored: {}, quotaBytes: 10 });
    storage.set("k", "é".repeat(3)); // 1 + 2 quotes + 6 bytes
    expect(() => storage.set("j", 1)).toThrow(StorageQuotaError);
    storage.set("k", 12345678); // 1 + 8, replacing the 9 bytes before
    storage.delete("k");
    storage.set("abcdefgh", 1); // 8 + 1, after the delete freed the room
    expect(storage.keys()).toEqual(["abcdefgh"]);
  });

  it("allows filling the quota exactly", () => {
    load({ stored: {}, quotaBytes: 10 });
    storage.set("k", 123456789); // 1 + 9
    expect(storage.get("k")).toBe(123456789);
  });

  it("frees nothing when deleting a key that isn't stored", () => {
    load({ stored: {}, quotaBytes: 10 });
    storage.delete("abc");
    expect(() => storage.set("k", 1234567890)).toThrow(StorageQuotaError); // 1 + 10
  });

  it("names storage.set in the TypeError for a value JSON can't hold", () => {
    expect(() => storage.set("a", () => {})).toThrow("storage.set: a function can't be sent to the host as JSON.");
  });

  it("throws PermissionNotDeclaredError at once when the manifest lacks storage", () => {
    load({ declared: [] });
    for (const use of [() => storage.get("visits"), () => storage.keys(), () => storage.set("a", 1), () => storage.delete("a")])
      expect(use).toThrow(PermissionNotDeclaredError);
    expect(() => storage.keys()).toThrow("storage needs the `storage` permission: add `storage` to permissions in notcho.json");
  });

  it("reports a write the core refuses later, since the snapshot already has it", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    fake.reject("storage.set", "PermissionDeniedError", "the user denied storage");
    storage.set("a", 1);
    await vi.waitFor(() => expect(error).toHaveBeenCalledWith(expect.any(PermissionDeniedError)));
  });

  it("is an error before the plugin loads", async () => {
    vi.resetModules();
    const fresh = await import("../src/storage.ts");
    expect(() => fresh.storage.get("a")).toThrow("storage was used before the plugin loaded. Use it in a component, a handler or onLoad.");
  });
});
