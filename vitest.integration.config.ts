import { defineConfig } from "vitest/config";

// Slow end-to-end tests: gate self-tests on throwaway fixture projects, and the SDK built, packed and installed.
export default defineConfig({
  test: {
    include: ["{tooling,packages}/**/*.integration.test.ts"],
    allowOnly: false,
    testTimeout: 600_000,
    hookTimeout: 600_000,
    fileParallelism: false,
  },
});
