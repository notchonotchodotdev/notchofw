import { join } from "node:path";
import { REFRESH_BANNER } from "@notcho/sdk/sandbox-lib";
import { publicDefines } from "@notcho/test/environment";
import { describe, expect, it } from "vitest";
import { buildCommand, build as buildIn, HOT_FLAGS, TARGET_FLAGS } from "../src/build.ts";
import { EXIT } from "../src/cli.ts";
import type { RunResult } from "../src/ports.ts";
import { fakePorts, type Run } from "./fakes.ts";

const root = join("/", "Users", "me", "my plugin");
const at = (path: string) => join(root, ...path.split("/"));
const manifest = {
  schemaVersion: 1,
  id: "com.example.focus",
  name: "Focus",
  version: "1.0.0",
  category: "widget",
  presentation: "on-demand",
  engines: { notcho: "^1.0.0" },
};
const BUNDLE = "export default {};";

type Script = (call: Run) => Partial<RunResult> | undefined;
/** A project whose `bun build` writes `bundle`, plus `files` (undefined removes one). */
function project(files: Record<string, string | undefined> = {}, script: Script = () => undefined, bundle = BUNDLE) {
  const all: Record<string, string | undefined> = {
    "notcho.json": JSON.stringify(manifest),
    "tsconfig.json": "{}",
    "src/index.tsx": "export default {};",
    "node_modules/@notcho/sdk/package.json": JSON.stringify({ name: "@notcho/sdk", version: "0.4.2" }),
    ...files,
  };
  const entries = Object.entries(all).filter((e): e is [string, string] => e[1] !== undefined);
  const fake = fakePorts({
    cwd: root,
    files: Object.fromEntries(entries.map(([name, text]) => [at(name), text])),
    run: (call) => {
      const scripted = script(call);
      if (scripted) return scripted;
      if (call.args[0] === "--version") return { stdout: "1.4.5\n" };
      if (call.args[0] === "build") fake.files.set(at("dist/index.js"), bundle);
      return undefined;
    },
  });
  return fake;
}

async function build(fake: ReturnType<typeof project>, flags: string[] = [], values?: Map<string, string>) {
  const code = await buildCommand(fake.ports).run({
    project: root,
    projects: [root],
    flags: new Set(flags),
    operands: [],
    ...(values && { values }),
  });
  return { code, out: fake.out, err: fake.err };
}

describe("notcho build (spec §18)", () => {
  it("is described for --help", () => {
    const command = buildCommand(project().ports);
    expect(command.name).toBe("build");
    expect(command.summary).toBe("type-check, bundle to dist/index.js with a source map, write the build section, then validate");
    expect(command.flags).toEqual({ "--json": "print what it finds as JSON, for tools and coding agents", ...TARGET_FLAGS });
    expect(Object.keys(TARGET_FLAGS)).toEqual(["--mode <name>", "--flavor <name>"]);
  });

  it("prints only the report as JSON for --json, as validate does", async () => {
    expect(await build(project(), ["--json"])).toEqual({
      code: EXIT.ok,
      out: [JSON.stringify({ ok: true, errors: 0, warnings: 0, findings: [] }, null, 2)],
      err: [],
    });
    const failing = await build(project({ "src/index.tsx": undefined }), ["--json"]);
    expect(failing.code).toBe(EXIT.failure);
    expect(JSON.parse(failing.out[0] as string)).toEqual({
      ok: false,
      errors: 1,
      warnings: 0,
      findings: [{ level: "error", file: "src/index.tsx", message: "no entry point: add src/index.tsx (or .ts, .jsx, .js)" }],
    });
  });

  it("reports a tool's failure as a finding without a file for --json", async () => {
    const noBun = project({}, (call) => (call.args[0] === "--version" ? { code: 127 } : undefined));
    const stderr = 'error: Could not resolve: "./missing"\n';
    const bundling = project({}, (call) => (call.args[0] === "build" ? { code: 1, stderr } : undefined));
    for (const [fake, message] of [
      [noBun, "Bun is needed to build plugins: install it from https://bun.sh"],
      [bundling, 'bun build failed: error: Could not resolve: "./missing"'],
    ] as const) {
      const { code, out, err } = await build(fake, ["--json"]);
      expect(code).toBe(EXIT.failure);
      expect(err).toEqual([]);
      expect(JSON.parse(out[0] as string)).toEqual({ ok: false, errors: 1, warnings: 0, findings: [{ level: "error", message }] });
    }
  });

  it("type-checks, bundles to one ESM file with a source map, writes the build section and validates", async () => {
    const fake = project();
    expect(await build(fake)).toEqual({
      code: EXIT.ok,
      out: ["notcho build: wrote dist/index.js, dist/index.js.map and dist/notcho.json", "notcho build: no problems found"],
      err: [],
    });
    expect(fake.runs).toEqual([
      { command: "bun", args: ["--version"], cwd: root },
      { command: "bun", args: ["x", "tsc", "--noEmit", "--pretty", "false", "-p", "tsconfig.json"], cwd: root },
      {
        command: "bun",
        args: [
          "build",
          "src/index.tsx",
          "--outdir",
          "dist",
          "--entry-naming",
          "index.js",
          "--target",
          "browser",
          "--format",
          "esm",
          ...publicDefines("production", {}),
          "--minify-syntax",
          "--sourcemap=external",
        ],
        cwd: root,
      },
    ]);
    expect(JSON.parse(fake.files.get(at("dist/notcho.json")) as string)).toEqual({ ...manifest, build: { sdk: "0.4.2", abi: 1 } });
    expect(fake.files.get(at("dist/notcho.json"))).toMatch(/^\{\n {2}"schemaVersion": 1,[\s\S]*\}\n$/);
  });

  it("inlines the mode's NOTCHO_PUBLIC_ variables: production by default, else --mode's", async () => {
    const env = { ".env": "NOTCHO_PUBLIC_A=base", ".env.production": "NOTCHO_PUBLIC_A=prod", ".env.qa": "NOTCHO_PUBLIC_A=qa\nSECRET=x" };
    const defines = async (values?: Map<string, string>) => {
      const fake = project(env);
      expect((await build(fake, [], values)).code).toBe(EXIT.ok);
      return fake.runs.at(-1)?.args.slice(10, -1);
    };
    expect(await defines()).toEqual([...publicDefines("production", { NOTCHO_PUBLIC_A: "prod" }), "--minify-syntax"]);
    expect(await defines(new Map([["--mode", "qa"]]))).toEqual(publicDefines("qa", { NOTCHO_PUBLIC_A: "qa" }));
  });

  it("builds a flavor: its manifest goes in dist/ and is the one validated", async () => {
    const config = {
      flavors: { staging: { idSuffix: ".staging", name: "Focus Staging", versionSuffix: "-staging" }, long: { name: "x".repeat(41) } },
    };
    const script: Script = (call) => (call.args[0] === "--print" ? { stdout: JSON.stringify(config) } : undefined);
    const fake = project({ "notcho.config.ts": "export default {}" }, script);
    expect((await build(fake, [], new Map([["--flavor", "staging"]]))).code).toBe(EXIT.ok);
    expect(JSON.parse(fake.files.get(at("dist/notcho.json")) as string)).toEqual({
      ...manifest,
      id: "com.example.focus.staging",
      name: "Focus Staging",
      version: "1.0.0-staging",
      build: { sdk: "0.4.2", abi: 1 },
    });
    const long = project({ "notcho.config.ts": "" }, script);
    const { code, out } = await build(long, [], new Map([["--flavor", "long"]]));
    expect(code).toBe(EXIT.failure);
    expect(out).toContain("dist/notcho.json: error: name: a name is 1 to 40 characters");
  });

  it("stops before bundling when the flavor or the env files can't be read", async () => {
    const fake = project({ ".env": "oops" });
    expect(await build(fake)).toEqual({ code: EXIT.failure, out: [], err: ["notcho build: .env:1: expected NAME=value"] });
    expect(fake.runs.map((call) => call.args[0])).toEqual(["--version"]);
    const flavor = project();
    expect((await build(flavor, [], new Map([["--flavor", "beta"]]))).err).toEqual([
      `notcho build: --flavor beta needs notcho.config.ts in ${root}, with a beta flavor`,
    ]);
  });

  it("warns of a public variable that looks like a secret", async () => {
    const { code, out } = await build(project({ ".env": "NOTCHO_PUBLIC_API_TOKEN=x" }));
    expect(code).toBe(EXIT.ok);
    expect(out).toContain(
      ".env: warning: NOTCHO_PUBLIC_API_TOKEN looks like a secret, but every NOTCHO_PUBLIC_ variable is bundled into the plugin, where anyone can read it: keep secrets on a server",
    );
  });

  it("signs each component for hot reload when asked, as notcho dev does, with the functions Fast Refresh calls first", async () => {
    const fake = project();
    expect(await buildIn(root, fake.ports, { hot: true, mode: "development" })).toBe(EXIT.ok);
    const args = fake.runs.at(-1)?.args as string[];
    expect(args.slice(-HOT_FLAGS.length - 1)).toEqual([...HOT_FLAGS, "--sourcemap=external"]);
    expect(HOT_FLAGS).toEqual(["--react-fast-refresh", `--banner=${REFRESH_BANNER}`]);
    expect(args).toContain('__NOTCHO_MODE__="development"');
  });

  it("bundles into another folder when given one, leaving the project's dist/ alone", async () => {
    const out = join("/", "var", "my temp", "notcho-fixtures-1", "compact");
    const fake = project({}, (call) => {
      if (call.args[0] !== "build") return undefined;
      fake.files.set(join(call.args[call.args.indexOf("--outdir") + 1] as string, "index.js"), BUNDLE);
      return {};
    });
    expect(await buildIn(root, fake.ports, { out })).toBe(EXIT.ok);
    expect(fake.runs.at(-1)?.args.slice(0, 4)).toEqual(["build", "src/index.tsx", "--outdir", out]);
    expect(JSON.parse(fake.files.get(join(out, "notcho.json")) as string)).toEqual({ ...manifest, build: { sdk: "0.4.2", abi: 1 } });
    expect([...fake.files.keys()].filter((file) => file.startsWith(at("dist")))).toEqual([]);
    expect(fake.out).toEqual([
      `notcho build: wrote ${join(out, "index.js")}, ${join(out, "index.js.map")} and ${join(out, "notcho.json")}`,
      "notcho build: no problems found",
    ]);
  });

  it("writes the sandbox's ES2023 library from the project's TypeScript before type-checking", async () => {
    const fake = project();
    const libs = {
      "lib.es2023.d.ts": '/// <reference lib="es5" />\ninterface A {}',
      "lib.es5.d.ts": "declare function eval(x: string): any;\ninterface B {}",
    };
    fake.ports.typescriptLib = async (dir) => (dir === root ? (file) => libs[file as keyof typeof libs] : undefined);
    const tsc = fake.ports.run;
    fake.ports.run = async (command, args, cwd) => {
      if (args[0] === "x") expect(fake.files.get(at(".notcho/es2023.d.ts"))).toBe("interface B {}\ninterface A {}\n");
      return tsc(command, args, cwd);
    };
    expect((await build(fake)).code).toBe(EXIT.ok);
    expect(fake.runs.some((r) => r.args[0] === "x")).toBe(true);
  });

  it("leaves the library to tsc to miss when the project has no TypeScript, and needs none without a tsconfig", async () => {
    const fake = project();
    expect((await build(fake)).code).toBe(EXIT.ok);
    expect(fake.files.has(at(".notcho/es2023.d.ts"))).toBe(false);

    const plain = project({ "tsconfig.json": undefined });
    let asked = false;
    plain.ports.typescriptLib = async () => {
      asked = true;
      return undefined;
    };
    expect((await build(plain)).code).toBe(EXIT.ok);
    expect(asked).toBe(false);
  });

  it("finds the SDK in a parent folder's node_modules (a workspace) and replaces an authored build section", async () => {
    const fake = project({
      "notcho.json": JSON.stringify({ ...manifest, build: { sdk: "9.9.9", abi: 7 } }),
      "node_modules/@notcho/sdk/package.json": undefined,
    });
    fake.files.set(join(root, "..", "node_modules", "@notcho", "sdk", "package.json"), JSON.stringify({ version: "1.0.0-beta.2" }));
    expect((await build(fake)).code).toBe(EXIT.ok);
    expect(JSON.parse(fake.files.get(at("dist/notcho.json")) as string).build).toEqual({ sdk: "1.0.0-beta.2", abi: 1 });
  });

  it("needs Bun", async () => {
    const fake = project({}, (call) => (call.args[0] === "--version" ? { code: 127 } : undefined));
    expect(await build(fake)).toEqual({
      code: EXIT.failure,
      out: [],
      err: ["notcho build: Bun is needed to build plugins: install it from https://bun.sh"],
    });
    expect(fake.runs).toHaveLength(1);
  });

  it.each(["1.1.9", "0.9.0", "garbage", ""])("refuses Bun %j as too old", async (version) => {
    const fake = project({}, (call) => (call.args[0] === "--version" ? { stdout: `${version}\n` } : undefined));
    expect(await build(fake)).toEqual({
      code: EXIT.failure,
      out: [],
      err: [`notcho build: Bun ${version} is too old; notcho build needs Bun 1.2.0 or later (run bun upgrade)`],
    });
  });

  it("accepts Bun 1.2.0 and pre-release builds of later versions", async () => {
    for (const version of ["1.2.0", "1.3.0-canary.12+abc", "2.0.0"]) {
      const fake = project({}, (call) => (call.args[0] === "--version" ? { stdout: version } : undefined));
      expect((await build(fake)).code, version).toBe(EXIT.ok);
    }
  });

  it("fails on TypeScript errors, with their locations, and doesn't bundle", async () => {
    const stdout = [
      "src/index.tsx(3,7): error TS2322: Type 'string' is not assignable to type 'number'.",
      "src\\ui\\a b.tsx(10,1): error TS2304: Cannot find name 'x'.",
      "  Some detail of the error above.",
      "error TS5083: Cannot read file 'base.json'.",
      "",
    ].join("\n");
    const fake = project({}, (call) => (call.args[1] === "tsc" ? { code: 2, stdout } : undefined));
    expect(await build(fake)).toEqual({
      code: EXIT.failure,
      out: [
        "src/index.tsx:3:7: error: TS2322: Type 'string' is not assignable to type 'number'.",
        "src/ui/a b.tsx:10:1: error: TS2304: Cannot find name 'x'. Some detail of the error above.",
        "tsconfig.json: error: TS5083: Cannot read file 'base.json'.",
        "notcho build: 3 errors, 0 warnings",
      ],
      err: [],
    });
    expect(fake.runs.map((r) => r.args[0])).toEqual(["--version", "x"]);
  });

  it("says the sandbox has no DOM instead of tsc's advice to include it", async () => {
    const stdout =
      "src/index.tsx(2,11): error TS2584: Cannot find name 'document'. Do you need to change your target library? Try changing the 'lib' compiler option to include 'dom'.\n";
    const fake = project({}, (call) => (call.args[1] === "tsc" ? { code: 2, stdout } : undefined));
    expect((await build(fake)).out[0]).toBe("src/index.tsx:2:11: error: TS2584: Cannot find name 'document': the sandbox has no document");
  });

  it("also reports validate's errors in the sources when the type check fails, but not its warnings", async () => {
    const stdout = "src/index.tsx(3,7): error TS2322: Type 'string' is not assignable to type 'number'.\n";
    const source = 'import { notch, Button } from "@notcho/sdk";\nnotch.expand();\nexport const b = <Button icon="play" />;';
    const permissions = JSON.stringify({ ...manifest, permissions: ["storage"] });
    const fake = project({ "src/index.tsx": source, "notcho.json": permissions }, (call) =>
      call.args[1] === "tsc" ? { code: 2, stdout } : undefined,
    );
    expect(await build(fake)).toEqual({
      code: EXIT.failure,
      out: [
        "src/index.tsx:3:7: error: TS2322: Type 'string' is not assignable to type 'number'.",
        "src/index.tsx:3:18: error: an icon-only Button needs an accessibilityLabel for VoiceOver",
        "src/index.tsx:2:1: error: `notch.expand` needs the `notch.alert` permission: add `notch.alert` to permissions in notcho.json",
        "notcho build: 3 errors, 0 warnings",
      ],
      err: [],
    });
  });

  it("reports a failing type check even when its output can't be read", async () => {
    const fake = project({}, (call) =>
      call.args[1] === "tsc" ? { code: 1, stdout: "", stderr: "bun x: could not install typescript\n" } : undefined,
    );
    expect((await build(fake)).out).toEqual([
      "tsconfig.json: error: tsc failed: bun x: could not install typescript",
      "notcho build: 1 error, 0 warnings",
    ]);
  });

  it("type-checks the sources with tsconfig.src.json when the project has one, naming it in its errors", async () => {
    const stdout =
      "src/index.tsx(3,7): error TS2322: Type 'string' is not assignable to type 'number'.\nerror TS5083: Cannot read file 'base.json'.\n";
    const fake = project({ "tsconfig.src.json": "{}" }, (call) => (call.args[1] === "tsc" ? { code: 2, stdout } : undefined));
    expect((await build(fake)).out).toEqual([
      "src/index.tsx:3:7: error: TS2322: Type 'string' is not assignable to type 'number'.",
      "tsconfig.src.json: error: TS5083: Cannot read file 'base.json'.",
      "notcho build: 2 errors, 0 warnings",
    ]);
    expect(fake.runs[1]?.args).toEqual(["x", "tsc", "--noEmit", "--pretty", "false", "-p", "tsconfig.src.json"]);
    const quiet = project({ "tsconfig.src.json": "{}" }, (call) => (call.args[1] === "tsc" ? { code: 1, stderr: "boom\n" } : undefined));
    expect((await build(quiet)).out[0]).toBe("tsconfig.src.json: error: tsc failed: boom");
  });

  it("skips the type check in a project without a tsconfig.json", async () => {
    const fake = project({ "tsconfig.json": undefined, "src/index.tsx": undefined, "src/index.js": "export default {};" });
    expect((await build(fake)).code).toBe(EXIT.ok);
    expect(fake.runs.map((r) => r.args[0])).toEqual(["--version", "build"]);
    expect(fake.runs[1]?.args[1]).toBe("src/index.js");
  });

  it("passes on what bun build reports when it fails", async () => {
    const stderr = 'error: Could not resolve: "./missing"\n    at src/index.tsx:1:8\n';
    const fake = project({}, (call) => (call.args[0] === "build" ? { code: 1, stderr } : undefined));
    expect(await build(fake)).toEqual({
      code: EXIT.failure,
      out: [],
      err: ['error: Could not resolve: "./missing"', "    at src/index.tsx:1:8", "notcho build: bun build failed"],
    });
    expect(fake.files.has(at("dist/notcho.json"))).toBe(false);
  });

  it("needs an entry point", async () => {
    const fake = project({ "src/index.tsx": undefined });
    expect(await build(fake)).toEqual({
      code: EXIT.failure,
      out: ["src/index.tsx: error: no entry point: add src/index.tsx (or .ts, .jsx, .js)", "notcho build: 1 error, 0 warnings"],
      err: [],
    });
    expect(fake.runs.map((r) => r.args[0])).toEqual(["--version"]);
  });

  it("needs the SDK installed to record its version", async () => {
    const fake = project({ "node_modules/@notcho/sdk/package.json": undefined });
    expect((await build(fake)).out).toEqual([
      "package.json: error: @notcho/sdk is not installed: add it to dependencies and run bun install",
      "notcho build: 1 error, 0 warnings",
    ]);
    expect(fake.files.has(at("dist/notcho.json"))).toBe(false);
  });

  it("validates after bundling and fails on what validation finds, such as an import left in the bundle", async () => {
    const fake = project({}, () => undefined, 'import x from "y";\nexport default x;');
    expect(await build(fake)).toEqual({
      code: EXIT.failure,
      out: [
        "notcho build: wrote dist/index.js, dist/index.js.map and dist/notcho.json",
        'dist/index.js:1:1: error: import of "y": a bundle is one file with no imports, since the sandbox has no module loader',
        "notcho build: 1 error, 0 warnings",
      ],
      err: [],
    });
  });

  it("counts a permission @notcho/ui's Link uses for the plugin, and warns about one no component it uses needs", async () => {
    const ui = {
      "node_modules/@notcho/ui/package.json": JSON.stringify({ exports: "./index.tsx", dependencies: { "@notcho/sdk": "*" } }),
      "node_modules/@notcho/ui/index.tsx": 'export * from "./link.ts";\nexport * from "./badge.ts";',
      "node_modules/@notcho/ui/link.ts": 'import { openUrl } from "@notcho/sdk";\nexport const Link = () => openUrl("https://x.dev");',
      "node_modules/@notcho/ui/badge.ts": "export const Badge = () => null;",
      "notcho.json": JSON.stringify({ ...manifest, permissions: ["openUrl"] }),
    };
    const wrote = "notcho build: wrote dist/index.js, dist/index.js.map and dist/notcho.json";
    const link = project({ ...ui, "src/index.tsx": 'import { Link } from "@notcho/ui";\nexport default Link;' });
    expect(await build(link)).toEqual({ code: EXIT.ok, out: [wrote, "notcho build: no problems found"], err: [] });
    const badge = project({ ...ui, "src/index.tsx": 'import { Badge } from "@notcho/ui";\nexport default Badge;' });
    expect((await build(badge)).out).toEqual([
      wrote,
      "notcho.json: warning: the `openUrl` permission is declared but never used",
      "notcho build: 0 errors, 1 warning",
    ]);
  });

  it("names the bundle where it is when validation fails a build in another folder", async () => {
    const out = join("/", "var", "my temp", "notcho-fixtures-1", "compact");
    const fake = project({}, (call) => {
      if (call.args[0] !== "build") return undefined;
      fake.files.set(join(out, "index.js"), 'import x from "y";\nexport default x;');
      return {};
    });
    expect(await buildIn(root, fake.ports, { out })).toBe(EXIT.failure);
    expect(fake.out.slice(1)).toEqual([
      `${join(out, "index.js")}:1:1: error: import of "y": a bundle is one file with no imports, since the sandbox has no module loader`,
      "notcho build: 1 error, 0 warnings",
    ]);
  });

  it("leaves a manifest it can't read to validation, without writing the build section", async () => {
    const fake = project({ "notcho.json": "[]" });
    expect((await build(fake)).out).toEqual([
      "notcho build: wrote dist/index.js and dist/index.js.map",
      "notcho.json: error: the manifest must be a JSON object",
      "notcho build: 1 error, 0 warnings",
    ]);
    expect(fake.files.has(at("dist/notcho.json"))).toBe(false);
    for (const text of ["null", "3", "{", '"x"']) {
      const other = project({ "notcho.json": text });
      await build(other);
      expect(other.files.has(at("dist/notcho.json")), text).toBe(false);
    }
  });
});
