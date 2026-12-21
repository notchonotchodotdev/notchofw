import { describe, expect, it } from "vitest";
import { ConfigError, DEFAULT_EXCLUDES, loadConfig } from "../src/config.ts";

describe("loadConfig", () => {
  it("uses defaults when there is no config file", () => {
    expect(loadConfig(undefined)).toEqual({ rustNightly: "nightly", swiftPackages: [], excludes: DEFAULT_EXCLUDES });
  });

  it("reads every field", () => {
    const config = loadConfig(
      JSON.stringify({ rustNightly: "nightly-2026-12-20", swiftPackages: ["hosts/macos/NotchHostKit"], excludes: ["x/**"] }),
    );
    expect(config).toEqual({
      rustNightly: "nightly-2026-12-20",
      swiftPackages: ["hosts/macos/NotchHostKit"],
      excludes: [...DEFAULT_EXCLUDES, "x/**"],
    });
  });

  it("always excludes generated code, build output and tests", () => {
    expect(DEFAULT_EXCLUDES).toEqual(
      expect.arrayContaining(["**/generated/**", "**/node_modules/**", "**/target/**", "**/.build/**", "**/*.test.ts", "**/Tests/**"]),
    );
  });

  it.each([
    ["{", "gates.config.json is not valid JSON"],
    ["[]", "gates.config.json must be an object"],
    ['{"rustNightly": 1}', "rustNightly must be a non-empty string"],
    ['{"rustNightly": ""}', "rustNightly must be a non-empty string"],
    ['{"swiftPackages": "x"}', "swiftPackages must be an array of strings"],
    ['{"excludes": [1]}', "excludes must be an array of strings"],
    ['{"unknown": true}', "unknown field: unknown"],
  ])("rejects %s", (text, message) => {
    expect(() => loadConfig(text)).toThrow(ConfigError);
    expect(() => loadConfig(text)).toThrow(message);
  });
});
