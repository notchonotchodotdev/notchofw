export interface GatesConfig {
  /** Dated nightly toolchain used for Rust branch coverage. */
  rustNightly: string;
  /** SwiftPM package folders, relative to the root. */
  swiftPackages: string[];
  /** Commands run from the root before the Swift packages are tested, e.g. to build a binary target. */
  swiftPrebuild: string[][];
  /** Globs never measured for coverage. */
  excludes: string[];
  /** Copyleft-licensed dependencies allowed anyway: package name → reason. */
  copyleftAllowed: Record<string, string>;
}

export class ConfigError extends Error {
  override name = "ConfigError";
}

export const DEFAULT_EXCLUDES = [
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
];

const isStringArray = (v: unknown): v is string[] => Array.isArray(v) && v.every((s) => typeof s === "string");

/** Parse gates.config.json (undefined when the file is absent). */
export function loadConfig(text: string | undefined): GatesConfig {
  const config: GatesConfig = {
    rustNightly: "nightly",
    swiftPackages: [],
    swiftPrebuild: [],
    excludes: DEFAULT_EXCLUDES,
    copyleftAllowed: {},
  };
  if (text === undefined) return config;
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    throw new ConfigError("gates.config.json is not valid JSON");
  }
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) throw new ConfigError("gates.config.json must be an object");
  for (const [key, value] of Object.entries(raw)) {
    if (key === "rustNightly") {
      if (typeof value !== "string" || value === "") throw new ConfigError("rustNightly must be a non-empty string");
      config.rustNightly = value;
    } else if (key === "swiftPackages") {
      if (!isStringArray(value)) throw new ConfigError("swiftPackages must be an array of strings");
      config.swiftPackages = value;
    } else if (key === "swiftPrebuild") {
      if (!Array.isArray(value) || !value.every((c) => isStringArray(c) && c.length > 0)) {
        throw new ConfigError("swiftPrebuild must be an array of non-empty commands");
      }
      config.swiftPrebuild = value;
    } else if (key === "excludes") {
      if (!isStringArray(value)) throw new ConfigError("excludes must be an array of strings");
      config.excludes = [...DEFAULT_EXCLUDES, ...value];
    } else if (key === "copyleftAllowed") {
      if (
        typeof value !== "object" ||
        value === null ||
        Array.isArray(value) ||
        !Object.values(value).every((r) => typeof r === "string" && r.trim() !== "")
      ) {
        throw new ConfigError("copyleftAllowed must map package names to a non-empty reason");
      }
      config.copyleftAllowed = value as Record<string, string>;
    } else {
      throw new ConfigError(`gates.config.json: unknown field: ${key}`);
    }
  }
  return config;
}
