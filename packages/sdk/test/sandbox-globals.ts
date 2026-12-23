import { expect } from "vitest";
import { allowedGlobals } from "./allowed-globals.ts";

/**
 * Whether the test tooling itself needs global `name`: Vitest needs `process` and `performance`; Vitest and Stryker
 * keep their state in `__`-prefixed globals. shortcut: SDK code can still reach `process` and `performance` under
 * Vitest; the QuickJS parity run (crates/notcho-sandbox/tests/sdk_parity.rs) is what catches those.
 */
export const isToolingGlobal = (name: string) => name === "process" || name === "performance" || name.startsWith("__");

/** Whether `testPath` is one of the SDK's tests, which see only what a plugin sees in QuickJS (spec §11.6). */
export const isSdkTest = (testPath: string | undefined) => /[\\/]packages[\\/]sdk[\\/]/.test(testPath ?? "");

// A setup file for every test file (vitest.config.ts); only the SDK's lose their extra globals.
if (isSdkTest(expect.getState().testPath)) {
  for (const name of Object.getOwnPropertyNames(globalThis)) {
    if (!allowedGlobals.includes(name) && !isToolingGlobal(name)) Reflect.deleteProperty(globalThis, name);
  }
}
