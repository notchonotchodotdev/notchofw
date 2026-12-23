import { describe, expect, it } from "vitest";
import { allowedGlobals } from "./allowed-globals.ts";
import { isSdkTest, isToolingGlobal } from "./sandbox-globals.ts";

describe("the SDK suite's globals", () => {
  it("are the sandbox's, so a test that leans on Node fails here as the plugin would in QuickJS", () => {
    const global = globalThis as Record<string, unknown>;
    // Vitest's RPC puts back `setImmediate` and `clearImmediate` as `undefined` after each call.
    const extra = Object.getOwnPropertyNames(global).filter(
      (name) => !allowedGlobals.includes(name) && !isToolingGlobal(name) && global[name] !== undefined,
    );
    expect(extra).toEqual([]);
    for (const name of ["Intl", "setImmediate", "Buffer", "eval", "require", "navigator", "WebAssembly"]) {
      expect(global[name], name).toBeUndefined();
    }
  });

  it("are cut only for the SDK's tests, on every platform", () => {
    expect(isSdkTest("/repo/packages/sdk/test/hooks.test.tsx")).toBe(true);
    expect(isSdkTest("C:\\repo\\packages\\sdk\\test\\hooks.test.tsx")).toBe(true);
    expect(isSdkTest("/repo/packages/cli/test/pack.test.ts")).toBe(false);
    expect(isSdkTest("/repo/tooling/gates/test/sdk.test.ts")).toBe(false);
    expect(isSdkTest(undefined)).toBe(false);
  });
});
