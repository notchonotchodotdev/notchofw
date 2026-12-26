import { defineConfig } from "vitest/config";

// Slow end-to-end tests: gate self-tests on throwaway fixture projects, the SDK built, packed and installed, the examples, and on
// Windows and Linux the app launched (the Mac's needs Xcode and is a CI step of its own).
const hosts = process.platform === "win32" || process.platform === "linux" ? ["hosts/smoke.integration.test.ts"] : [];

export default defineConfig({
  test: {
    include: ["{tooling,packages,apps,examples}/**/*.integration.test.ts", ...hosts],
    allowOnly: false,
    testTimeout: 600_000,
    hookTimeout: 600_000,
    fileParallelism: false,
  },
});
