import { afterEach, expect, it, vi } from "vitest";

// `notcho build` defines __NOTCHO_MODE__; a bundle built without it, as the SDK's own tests are, runs as production.
const load = async (mode?: string) => {
  vi.resetModules();
  if (mode !== undefined) vi.stubGlobal("__NOTCHO_MODE__", mode);
  const { mode: built, isDevelopment } = await import("../src/mode.ts");
  return { mode: built, isDevelopment };
};

afterEach(() => vi.unstubAllGlobals());

it("is the mode the build defined, development included", async () => {
  expect(await load("development")).toEqual({ mode: "development", isDevelopment: true });
  expect(await load("staging")).toEqual({ mode: "staging", isDevelopment: false });
});

it("is production when nothing defined it", async () => {
  expect(await load()).toEqual({ mode: "production", isDevelopment: false });
});
