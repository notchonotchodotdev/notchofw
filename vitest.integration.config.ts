import { defineConfig } from "vitest/config";

// Gate self-tests: build throwaway fixture projects and run the real gates against them.
export default defineConfig({
  test: {
    include: ["tooling/**/*.integration.test.ts"],
    allowOnly: false,
    testTimeout: 600_000,
    hookTimeout: 600_000,
    fileParallelism: false,
  },
});
