import { defineConfig } from "vitest/config";

// Unit tests only. Slow gate self-tests live in vitest.integration.config.ts.
export default defineConfig({
  test: {
    include: ["{tooling,packages,apps,examples}/**/*.test.{ts,tsx}"],
    exclude: ["**/node_modules/**", "**/.fixtures-tmp/**", "**/*.integration.test.ts"],
    allowOnly: false,
    passWithNoTests: true,
    // The SDK runs in the plugin sandbox, so its suite runs with only the sandbox's globals (T-717).
    setupFiles: ["packages/sdk/test/sandbox-globals.ts"],
    coverage: {
      provider: "v8",
      include: ["{tooling,packages,apps,examples}/**/src/**/*.{ts,tsx}"],
      exclude: ["**/*.test.{ts,tsx}", "**/generated/**"],
    },
  },
});
