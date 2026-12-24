import { describe, expect, it } from "vitest";
import { ConfigError, DEFAULT_EXCLUDES, loadConfig } from "../src/config.ts";

describe("loadConfig", () => {
  it("uses defaults when there is no config file", () => {
    expect(loadConfig(undefined)).toEqual({
      rustNightly: "nightly",
      swiftPackages: [],
      swiftPrebuild: [],
      excludes: DEFAULT_EXCLUDES,
      copyleftAllowed: {},
    });
  });

  it("reads every field", () => {
    const config = loadConfig(
      JSON.stringify({
        rustNightly: "nightly-2026-12-24",
        swiftPackages: ["hosts/macos/NotchoHostKit"],
        swiftPrebuild: [["bash", "hosts/macos/NotchoCoreFFI/build.sh"]],
        excludes: ["x/**"],
        copyleftAllowed: { gpl: "Runs as a separate process." },
      }),
    );
    expect(config).toEqual({
      rustNightly: "nightly-2026-12-24",
      swiftPackages: ["hosts/macos/NotchoHostKit"],
      swiftPrebuild: [["bash", "hosts/macos/NotchoCoreFFI/build.sh"]],
      excludes: [...DEFAULT_EXCLUDES, "x/**"],
      copyleftAllowed: { gpl: "Runs as a separate process." },
    });
  });

  it("always excludes generated code, build output, tests and benchmarks", () => {
    expect(DEFAULT_EXCLUDES).toEqual([
      "**/node_modules/**",
      "**/target/**",
      "**/.build/**",
      "**/generated/**",
      "**/coverage/**",
      "**/.fixtures-tmp/**",
      "**/*.test.ts",
      "**/*.test.tsx",
      "**/test/**",
      "**/tests/**",
      "**/Tests/**",
      "**/benches/**",
    ]);
  });

  it.each([
    ["{", "gates.config.json is not valid JSON"],
    ["[]", "gates.config.json must be an object"],
    ["1", "gates.config.json must be an object"],
    ["null", "gates.config.json must be an object"],
    ['{"swiftPackages": ["a", 1]}', "swiftPackages must be an array of strings"],
    ['{"rustNightly": 1}', "rustNightly must be a non-empty string"],
    ['{"rustNightly": ""}', "rustNightly must be a non-empty string"],
    ['{"swiftPackages": "x"}', "swiftPackages must be an array of strings"],
    ['{"excludes": [1]}', "excludes must be an array of strings"],
    ['{"swiftPrebuild": "x"}', "swiftPrebuild must be an array of non-empty commands"],
    ['{"swiftPrebuild": ["x"]}', "swiftPrebuild must be an array of non-empty commands"],
    ['{"swiftPrebuild": [[]]}', "swiftPrebuild must be an array of non-empty commands"],
    ['{"swiftPrebuild": [["a", 1]]}', "swiftPrebuild must be an array of non-empty commands"],
    ['{"swiftPrebuild": [["a"], []]}', "swiftPrebuild must be an array of non-empty commands"],
    ['{"unknown": true}', "unknown field: unknown"],
    ['{"copyleftAllowed": []}', "copyleftAllowed must map package names to a non-empty reason"],
    ['{"copyleftAllowed": null}', "copyleftAllowed must map package names to a non-empty reason"],
    ['{"copyleftAllowed": "x"}', "copyleftAllowed must map package names to a non-empty reason"],
    ['{"copyleftAllowed": {"a": " "}}', "copyleftAllowed must map package names to a non-empty reason"],
    ['{"copyleftAllowed": {"a": 1}}', "copyleftAllowed must map package names to a non-empty reason"],
    ['{"copyleftAllowed": {"a": "ok", "b": ""}}', "copyleftAllowed must map package names to a non-empty reason"],
  ])("rejects %s", (text, message) => {
    expect(() => loadConfig(text)).toThrow(expect.objectContaining({ name: "ConfigError" }));
    expect(() => loadConfig(text)).toThrow(ConfigError);
    expect(() => loadConfig(text)).toThrow(message);
  });
});
