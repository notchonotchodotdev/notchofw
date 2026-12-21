import { defineConfig } from "vitest/config";

// Unit tests only. Slow gate self-tests live in vitest.integration.config.ts.
export default defineConfig({
  test: {
    include: ["{tooling,packages,apps,examples}/**/*.test.{ts,tsx}"],
    exclude: ["**/node_modules/**", "**/.fixtures-tmp/**", "**/*.integration.test.ts"],
    allowOnly: false,
    passWithNoTests: true,
    coverage: {
      provider: "v8",
      include: ["{tooling,packages,apps,examples}/**/src/**/*.{ts,tsx}"],
      exclude: ["**/*.test.{ts,tsx}", "**/generated/**"],
    },
  },
});
