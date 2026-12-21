export interface GatesConfig {
  /** Dated nightly toolchain used for Rust branch coverage. */
  rustNightly: string;
  /** SwiftPM package folders, relative to the root. */
  swiftPackages: string[];
  /** Globs never measured for coverage. */
  excludes: string[];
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
  const config: GatesConfig = { rustNightly: "nightly", swiftPackages: [], excludes: DEFAULT_EXCLUDES };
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
    } else if (key === "excludes") {
      if (!isStringArray(value)) throw new ConfigError("excludes must be an array of strings");
      config.excludes = [...DEFAULT_EXCLUDES, ...value];
    } else {
      throw new ConfigError(`gates.config.json: unknown field: ${key}`);
    }
  }
  return config;
}
