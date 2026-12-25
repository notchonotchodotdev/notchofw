import { defineConfig } from "vitest/config";

// Slow end-to-end tests: gate self-tests on throwaway fixture projects, the SDK built, packed and installed, and the examples.
export default defineConfig({
  test: {
    include: ["{tooling,packages,apps,examples}/**/*.integration.test.ts"],
    allowOnly: false,
    testTimeout: 600_000,
    hookTimeout: 600_000,
    fileParallelism: false,
  },
});
