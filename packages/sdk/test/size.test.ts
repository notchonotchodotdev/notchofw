import { expect, it } from "vitest";
import { RUNTIME_LIMIT_BYTES, runtimeSizeError } from "../scripts/size.ts";

it("allows a runtime of exactly 30 KB minified", () => {
  expect(RUNTIME_LIMIT_BYTES).toBe(30 * 1024);
  expect(runtimeSizeError(RUNTIME_LIMIT_BYTES)).toBeNull();
});

it("fails a runtime of 30 KB + 1 byte, naming both sizes", () => {
  expect(runtimeSizeError(RUNTIME_LIMIT_BYTES + 1)).toBe("the SDK runtime is 30721 bytes minified; the limit is 30720 (spec §11.7)");
});
