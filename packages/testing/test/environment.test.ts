import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { describe, expect, it } from "vitest";
import {
  CONFIG,
  checkConfig,
  type EnvPorts,
  EnvSyntaxError,
  envFiles,
  environment,
  flavored,
  loadEnv,
  modeProblem,
  parseEnv,
  publicDefines,
} from "../src/environment.ts";

const project = join("/", "work", "my plugin");
const at = (name: string) => join(project, name);

/** Ports over in-memory files; `bun --print` of the config answers `config` (a string is its stdout, a number its exit code). */
function ports(files: Record<string, string> = {}, env: Record<string, string | undefined> = {}, config?: unknown) {
  const runs: { command: string; args: readonly string[]; cwd: string }[] = [];
  const fake: EnvPorts = {
    env,
    exists: (path) => path in files,
    readText: (path) => files[path],
    async run(command, args, cwd) {
      runs.push({ command, args, cwd });
      if (typeof config === "number") return { code: config, stdout: "", stderr: "error: boom\n" };
      return { code: 0, stdout: `${typeof config === "string" ? config : JSON.stringify(config)}\n`, stderr: "" };
    },
  };
  return { fake, runs };
}

describe("parseEnv", () => {
  it("reads NAME=value lines, skipping blank lines and comments, with export allowed", () => {
    const text = "# a comment\n\nA=1\n  export B = two words  \nC=\n_D9=x\nexport  E=spaced";
    expect(parseEnv(text, ".env")).toEqual({ A: "1", B: "two words", C: "", _D9: "x", E: "spaced" });
  });

  it("ends an unquoted value at a comment, and keeps a # inside a word", () => {
    expect(parseEnv("A=one  # note\nB=#hash\nC=a#b\nD= # only a comment", ".env")).toEqual({ A: "one", B: "", C: "a#b", D: "" });
  });

  it("takes single-quoted values literally, over several lines", () => {
    expect(parseEnv("A='a \\n \"b\" # c'\nB='line 1\nline 2' # note\nC='ends in \\'", ".env")).toEqual({
      A: 'a \\n "b" # c',
      B: "line 1\nline 2",
      C: "ends in \\",
    });
  });

  it("unescapes double-quoted values, over several lines", () => {
    expect(parseEnv('A="say \\"hi\\"\\n\\ttab \\\\ \\x"\nB="one\ntwo"', ".env")).toEqual({ A: 'say "hi"\n\ttab \\ \\x', B: "one\ntwo" });
  });

  it("reads empty quoted values, and \\r", () => {
    expect(parseEnv('A=""\nB=\'\'\nC="x\\ry"', ".env")).toEqual({ A: "", B: "", C: "x\ry" });
  });

  it("reads Windows line endings", () => {
    expect(parseEnv('A=1\r\nB="x\r\ny"\r\n', ".env")).toEqual({ A: "1", B: "x\ny" });
  });

  it("lets a later line win", () => {
    expect(parseEnv("A=1\nA=2", ".env")).toEqual({ A: "2" });
  });

  it("refuses a line that isn't an assignment, naming the file and line", () => {
    expect(() => parseEnv("A=1\nnot a line", ".env.local")).toThrow(new EnvSyntaxError(".env.local", 2, "expected NAME=value"));
    expect(() => parseEnv("1A=x", ".env")).toThrow("expected NAME=value");
    const error = (() => {
      try {
        parseEnv("\n\nA-B=1", ".env");
      } catch (thrown) {
        return thrown as EnvSyntaxError;
      }
    })();
    expect(error).toMatchObject({ file: ".env", line: 3, reason: "expected NAME=value", message: ".env:3: expected NAME=value" });
  });

  it("refuses an unclosed quote at the line it opened on", () => {
    expect(() => parseEnv('A=1\nB="open\nC=2', ".env")).toThrow(new EnvSyntaxError(".env", 2, "the value's \" quote isn't closed"));
    expect(() => parseEnv("B='open", ".env")).toThrow("the value's ' quote isn't closed");
    expect(() => parseEnv('B="ends in \\"', ".env")).toThrow("quote isn't closed");
  });

  it("refuses text after a closing quote, except a comment", () => {
    expect(() => parseEnv('A="x" y', ".env")).toThrow(new EnvSyntaxError(".env", 1, "unexpected text after the value's closing quote"));
    expect(parseEnv('A="x"   ', ".env")).toEqual({ A: "x" });
  });
});

describe("loadEnv", () => {
  it("reads .env, .env.local, .env.<mode> and .env.<mode>.local, each overriding the one before", () => {
    expect(envFiles("staging")).toEqual([".env", ".env.local", ".env.staging", ".env.staging.local"]);
    const files = {
      [at(".env")]: "NOTCHO_PUBLIC_A=env\nNOTCHO_PUBLIC_B=env\nNOTCHO_PUBLIC_C=env\nNOTCHO_PUBLIC_D=env",
      [at(".env.local")]: "NOTCHO_PUBLIC_B=local\nNOTCHO_PUBLIC_C=local\nNOTCHO_PUBLIC_D=local",
      [at(".env.staging")]: "NOTCHO_PUBLIC_C=staging\nNOTCHO_PUBLIC_D=staging",
      [at(".env.staging.local")]: "NOTCHO_PUBLIC_D=staging-local",
      [at(".env.production")]: "NOTCHO_PUBLIC_E=production",
    };
    expect(loadEnv(project, "staging", ports(files).fake)).toEqual({
      NOTCHO_PUBLIC_A: "env",
      NOTCHO_PUBLIC_B: "local",
      NOTCHO_PUBLIC_C: "staging",
      NOTCHO_PUBLIC_D: "staging-local",
    });
  });

  it("lets the shell's environment win over every file, as Vite and Expo do", () => {
    const files = { [at(".env.production.local")]: "NOTCHO_PUBLIC_A=file" };
    const env = { NOTCHO_PUBLIC_A: "shell", NOTCHO_PUBLIC_B: "shell only", NOTCHO_PUBLIC_C: undefined };
    expect(loadEnv(project, "production", ports(files, env).fake)).toStrictEqual({
      NOTCHO_PUBLIC_A: "shell",
      NOTCHO_PUBLIC_B: "shell only",
    });
  });

  it("keeps only NOTCHO_PUBLIC_ variables, from the files and the shell", () => {
    const files = { [at(".env")]: "SECRET=1\nNOTCHO_PUBLIC=2\nnotcho_public_x=3\nNOTCHO_PUBLIC_OK=4" };
    expect(loadEnv(project, "development", ports(files, { HOME: "/home/me", API_TOKEN: "t" }).fake)).toEqual({ NOTCHO_PUBLIC_OK: "4" });
  });

  it("is empty without env files", () => {
    expect(loadEnv(project, "development", ports().fake)).toEqual({});
  });
});

describe("publicDefines", () => {
  it("inlines the mode, NODE_ENV and each variable as JSON, and leaves every other process.env read undefined", () => {
    expect(publicDefines("staging", { NOTCHO_PUBLIC_B: 'a "quoted"\nline', NOTCHO_PUBLIC_A: "x" })).toEqual([
      "--define",
      '__NOTCHO_MODE__="staging"',
      "--define",
      'process.env.NODE_ENV="development"',
      "--define",
      'process.env.NOTCHO_PUBLIC_A="x"',
      "--define",
      'process.env.NOTCHO_PUBLIC_B="a \\"quoted\\"\\nline"',
      "--define",
      "process.env={}",
    ]);
  });

  it("names NODE_ENV production only in the production mode", () => {
    expect(publicDefines("production", {})).toContain('process.env.NODE_ENV="production"');
    expect(publicDefines("development", {})).toContain('process.env.NODE_ENV="development"');
  });
});

describe("modeProblem", () => {
  it("takes lowercase names that can be part of a file name", () => {
    for (const mode of ["development", "production", "staging", "qa-2"]) expect(modeProblem(mode)).toBeUndefined();
  });

  it("refuses other names, and local, which .env.local already means", () => {
    for (const mode of ["", "Dev", "2nd", "a.b", "a/b", "a b", "-x"]) {
      expect(modeProblem(mode)).toBe(`"${mode}" can't name a mode: use lowercase letters, digits and dashes, starting with a letter`);
    }
    expect(modeProblem("local")).toBe('"local" can\'t name a mode: .env.local is read in every mode');
  });
});

describe("checkConfig", () => {
  const error = (value: unknown) => {
    try {
      checkConfig(value);
    } catch (thrown) {
      return (thrown as Error).message;
    }
  };

  it("takes flavors with each override", () => {
    const flavor = {
      idSuffix: ".staging",
      name: "Focus (Staging)",
      versionSuffix: "-staging",
      icon: "assets/icon-staging.png",
      network: { hosts: ["staging.example.com"] },
      mode: "staging",
      app: { name: "Focus Staging" },
    };
    expect(checkConfig({ flavors: { staging: flavor, prod: {} } })).toEqual({ flavors: { staging: flavor, prod: {} } });
    expect(checkConfig({})).toEqual({});
  });

  it("refuses what isn't a config, naming the field", () => {
    expect(error(null)).toBe(`${CONFIG} must export default an object, e.g. export default { flavors: { staging: {} } }`);
    expect(error([])).toBe(`${CONFIG} must export default an object, e.g. export default { flavors: { staging: {} } }`);
    expect(error({ flavours: {} })).toBe(`${CONFIG}: unknown field "flavours"; the fields are flavors`);
    expect(error({ flavors: [] })).toBe(`${CONFIG}: flavors must be an object of flavors by name`);
    expect(error({ flavors: { Staging: {} } })).toBe(
      `${CONFIG}: the flavor "Staging" needs another name: use lowercase letters, digits and dashes, starting with a letter`,
    );
    expect(error({ flavors: { staging: "x" } })).toBe(`${CONFIG}: flavors.staging must be an object`);
    expect(error({ flavors: { staging: { suffix: "x" } } })).toBe(
      `${CONFIG}: flavors.staging: unknown field "suffix"; the fields are idSuffix, name, versionSuffix, icon, network, mode and app`,
    );
    for (const field of ["idSuffix", "name", "versionSuffix", "icon", "mode"]) {
      expect(error({ flavors: { staging: { [field]: 1 } } })).toBe(`${CONFIG}: flavors.staging.${field} must be a string`);
    }
    for (const field of ["network", "app"]) {
      expect(error({ flavors: { staging: { [field]: [] } } })).toBe(`${CONFIG}: flavors.staging.${field} must be an object`);
      expect(error({ flavors: { staging: { [field]: null } } })).toBe(`${CONFIG}: flavors.staging.${field} must be an object`);
    }
    expect(error({ flavors: { staging: { mode: "local" } } })).toBe(
      `${CONFIG}: flavors.staging.mode: "local" can't name a mode: .env.local is read in every mode`,
    );
  });
});

describe("flavored", () => {
  const manifest = { id: "com.example.focus", name: "Focus", version: "1.0.0", network: { hosts: ["example.com"] }, other: 1 };

  it("suffixes the id and version, and replaces the name and network allowlist", () => {
    const flavor = { idSuffix: ".dev", versionSuffix: "-dev.1", name: "Focus Dev", network: { hosts: ["localhost"] } };
    expect(flavored(manifest, flavor)).toEqual({
      id: "com.example.focus.dev",
      name: "Focus Dev",
      version: "1.0.0-dev.1",
      network: { hosts: ["localhost"] },
      other: 1,
    });
  });

  it("leaves what the flavor doesn't override, and what isn't a string for the manifest check to report", () => {
    expect(flavored(manifest, {})).toEqual(manifest);
    expect(flavored(manifest, undefined)).toBe(manifest);
    expect(flavored({ id: 1, version: null }, { idSuffix: ".x", versionSuffix: "-x" })).toEqual({ id: 1, version: null });
  });
});

describe("flavored merges into the manifest's app section (spec §12.2)", () => {
  const manifest = { id: "com.example.focus", version: "1.0.0" };
  const app = { name: "Focus", bundleId: "com.example.FocusApp", icon: "assets/icon.png", category: "productivity" };

  it("merges the flavor's app fields over the manifest's, field by field", () => {
    expect(flavored({ ...manifest, app }, { app: { name: "Focus Beta", category: "utilities" } })).toEqual({
      ...manifest,
      app: { name: "Focus Beta", bundleId: "com.example.FocusApp", icon: "assets/icon.png", category: "utilities" },
    });
  });

  it("puts the flavor's icon in the app section, under an app icon of its own", () => {
    expect(flavored({ ...manifest, app }, { icon: "assets/icon-beta.png" }).app).toEqual({ ...app, icon: "assets/icon-beta.png" });
    expect(flavored(manifest, { icon: "assets/icon-beta.png" }).app).toEqual({ icon: "assets/icon-beta.png" });
    expect(flavored(manifest, { icon: "assets/a.png", app: { icon: "assets/b.png" } }).app).toEqual({ icon: "assets/b.png" });
  });

  it("creates the section from a flavor when the manifest has none, or null", () => {
    expect(flavored(manifest, { app: { name: "Beta" } })).toEqual({ ...manifest, app: { name: "Beta" } });
    expect(flavored({ ...manifest, app: null }, { app: { name: "Beta" } })).toEqual({ ...manifest, app: { name: "Beta" } });
  });

  it("suffixes the app's own bundle id as it does the id, so the flavor's app installs beside the others", () => {
    expect(flavored({ ...manifest, app }, { idSuffix: ".beta" }).app).toEqual({ ...app, bundleId: "com.example.FocusApp.beta" });
    expect(flavored({ ...manifest, app }, { idSuffix: ".beta", app: { bundleId: "com.example.Beta" } }).app).toEqual({
      ...app,
      bundleId: "com.example.Beta",
    });
  });

  it("leaves the section alone when the flavor doesn't touch it, or it isn't an object for the manifest check to report", () => {
    expect(flavored(manifest, { name: "Beta" })).not.toHaveProperty("app");
    expect(flavored({ ...manifest, app: "Focus" }, { app: { name: "Beta" } }).app).toBe("Focus");
    expect(flavored({ ...manifest, app: { bundleId: 7 } }, { idSuffix: ".beta" }).app).toEqual({ bundleId: 7 });
  });
});

describe("environment", () => {
  const config = { flavors: { staging: { idSuffix: ".staging", mode: "staging" }, dev: { name: "Dev" } } };

  it("builds in the default mode without a flavor, reading no config", async () => {
    const { fake, runs } = ports({ [at(".env")]: "NOTCHO_PUBLIC_A=1" });
    expect(await environment(project, {}, "production", fake)).toEqual({
      mode: "production",
      flavor: undefined,
      flags: [...publicDefines("production", { NOTCHO_PUBLIC_A: "1" }), "--minify-syntax"],
    });
    expect(runs).toEqual([]);
  });

  it("takes --mode over the default", async () => {
    expect(await environment(project, { mode: "qa" }, "production", ports().fake)).toMatchObject({ mode: "qa" });
  });

  it("loads notcho.config.ts with Bun for a flavor, which picks its mode", async () => {
    const files = { [at(CONFIG)]: "", [at(".env.staging")]: "NOTCHO_PUBLIC_API=https://staging.example.com" };
    const { fake, runs } = ports(files, {}, config);
    expect(await environment(project, { flavor: "staging" }, "production", fake)).toEqual({
      mode: "staging",
      flavor: config.flavors.staging,
      flags: publicDefines("staging", { NOTCHO_PUBLIC_API: "https://staging.example.com" }),
    });
    const url = pathToFileURL(at(CONFIG)).href;
    expect(url).toContain("my%20plugin");
    expect(runs).toEqual([
      { command: "bun", args: ["--print", `JSON.stringify((await import(${JSON.stringify(url)})).default)`], cwd: project },
    ]);
  });

  it("takes --mode over the flavor's, and the default when the flavor has none", async () => {
    const { fake } = ports({ [at(CONFIG)]: "" }, {}, config);
    expect(await environment(project, { flavor: "staging", mode: "production" }, "development", fake)).toMatchObject({
      mode: "production",
    });
    expect(await environment(project, { flavor: "dev" }, "development", fake)).toMatchObject({ mode: "development" });
  });

  it("explains a flavor it can't find: no config, no such flavor, a config that fails or isn't valid", async () => {
    const cases: [Record<string, string>, unknown, string][] = [
      [{}, config, `--flavor staging needs ${CONFIG} in ${project}, with a staging flavor`],
      [{ [at(CONFIG)]: "" }, config, '--flavor stagin: notcho.config.ts has no flavor "stagin"; its flavors are staging and dev'],
      [{ [at(CONFIG)]: "" }, {}, '--flavor stagin: notcho.config.ts has no flavor "stagin"; it has no flavors'],
      [{ [at(CONFIG)]: "" }, 1, `${CONFIG} didn't load: error: boom`],
      [{ [at(CONFIG)]: "" }, "not json", `${CONFIG} didn't load: it must export default plain data (JSON)`],
      [{ [at(CONFIG)]: "" }, { flavors: [] }, `${CONFIG}: flavors must be an object of flavors by name`],
    ];
    for (const [files, answer, error] of cases) {
      const flavor = error.includes("stagin:") ? "stagin" : "staging";
      expect(await environment(project, { flavor }, "production", ports(files, {}, answer).fake)).toEqual({ error });
    }
  });

  it("doesn't take an object's inherited names for flavors", async () => {
    const { fake } = ports({ [at(CONFIG)]: "" }, {}, { flavors: { dev: {} } });
    expect(await environment(project, { flavor: "toString" }, "production", fake)).toMatchObject({
      error: expect.stringContaining('no flavor "toString"'),
    });
  });

  it("lists one flavor without a conjunction", async () => {
    const { fake } = ports({ [at(CONFIG)]: "" }, {}, { flavors: { dev: {} } });
    expect(await environment(project, { flavor: "x" }, "production", fake)).toEqual({
      error: '--flavor x: notcho.config.ts has no flavor "x"; its flavors are dev',
    });
  });

  it("refuses a bad mode and a broken env file", async () => {
    expect(await environment(project, { mode: "Prod" }, "production", ports().fake)).toEqual({
      error: `--mode: "Prod" can't name a mode: use lowercase letters, digits and dashes, starting with a letter`,
    });
    expect(await environment(project, {}, "production", ports({ [at(".env.production")]: "oops" }).fake)).toEqual({
      error: ".env.production:1: expected NAME=value",
    });
  });
});
