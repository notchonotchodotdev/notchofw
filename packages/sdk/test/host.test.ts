import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  GestureRequiredError,
  NetworkBlockedError,
  PermissionDeniedError,
  PermissionNotDeclaredError,
  StorageQuotaError,
} from "../src/errors.ts";
import { bindHost, call } from "../src/host.ts";
import { fakeHost, named } from "./fake-host.ts";

let fake = fakeHost();
beforeEach(() => {
  fake = fakeHost();
  bindHost(fake.host);
});

describe("call", () => {
  it("sends the call through the bridge and resolves with the core's value", async () => {
    fake.replies.set("notch.expand", () => true);
    await expect(call("notch.expand", { duration: 3000 })).resolves.toBe(true);
    expect(fake.calls).toEqual([["notch.expand", { duration: 3000 }]]);
  });

  it("throws PermissionNotDeclaredError at once when the manifest lacks the permission", () => {
    fake = fakeHost({ declared: [] });
    bindHost(fake.host);
    const thrown = (() => {
      try {
        void call("openUrl", "https://notcho.dev");
      } catch (error) {
        return error;
      }
    })();
    expect(thrown).toBeInstanceOf(PermissionNotDeclaredError);
    expect(thrown).toMatchObject({ name: "PermissionNotDeclaredError", message: expect.stringContaining("add `openUrl` to permissions") });
    expect(fake.calls).toEqual([]);
  });

  it.each([
    ["PermissionDeniedError", PermissionDeniedError],
    ["GestureRequiredError", GestureRequiredError],
    ["NetworkBlockedError", NetworkBlockedError],
    ["StorageQuotaError", StorageQuotaError],
    ["TypeError", TypeError],
  ])("rejects with the SDK's %s when the core answers with that error", async (name, type) => {
    fake.reject("clipboard.readText", name, "because");
    const rejected = await call("clipboard.readText", null).catch((error: unknown) => error);
    expect(rejected).toBeInstanceOf(type);
    expect(rejected).toMatchObject({ name, message: "because" });
  });

  it("passes on an error it has no class for unchanged", async () => {
    const odd = named("FutureError", "from a newer core");
    fake.replies.set("notch.collapse", () => {
      throw odd;
    });
    await expect(call("notch.collapse", null)).rejects.toBe(odd);
    fake.replies.set("notch.collapse", () => {
      throw "not an error";
    });
    await expect(call("notch.collapse", null)).rejects.toBe("not an error");
  });

  it("passes on an error the bridge throws at once that it has no class for", () => {
    fake.host.call = () => {
      throw new RangeError("too deep");
    };
    expect(() => call("notch.collapse", null)).toThrow(RangeError);
  });

  it.each([
    ["NaN", { radius: Number.NaN }, "NaN"],
    ["Infinity", { width: Number.POSITIVE_INFINITY }, "Infinity"],
    ["a function", { onDone: () => {} }, "a function"],
    ["a symbol", [Symbol("s")], "a symbol"],
    ["undefined", undefined, "undefined"],
  ])("refuses arguments holding %s with a TypeError, sending nothing", (_, args, what) => {
    expect(() => call("notch.setAppearance", args)).toThrow(
      new TypeError(`notch.setAppearance: ${what} can't be sent to the host as JSON.`),
    );
    expect(fake.calls).toEqual([]);
  });

  it("refuses cycles and BigInts with a TypeError, as JSON does", () => {
    const cyclic: { self?: unknown } = {};
    cyclic.self = cyclic;
    expect(() => call("notch.setAppearance", cyclic)).toThrow(TypeError);
    expect(() => call("notch.setAppearance", { n: 1n })).toThrow(TypeError);
    expect(fake.calls).toEqual([]);
  });

  it("allows undefined inside an object, which JSON leaves out", async () => {
    await call("notch.expand", { duration: undefined });
    expect(fake.calls).toEqual([["notch.expand", { duration: undefined }]]);
  });

  it("is an error before the plugin loads", async () => {
    vi.resetModules();
    const fresh = await import("../src/host.ts");
    expect(() => fresh.call("notch.collapse", null)).toThrow(
      "notch.collapse was used before the plugin loaded. Use it in a component, a handler or onLoad.",
    );
  });
});
