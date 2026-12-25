import { dirname, join } from "node:path";
import { REFRESH_BANNER, sandboxLib } from "@notcho/sdk/sandbox-lib";
import { BUNDLE_FLAGS } from "@notcho/test/bundling";
import { environment, flavored, type Target } from "@notcho/test/environment";
import semver from "semver";
import type { Command, Invocation } from "./cli.ts";
import { EXIT } from "./cli.ts";
import { writeEnvTypes } from "./env.ts";
import type { Finding } from "./findings.ts";
import type { Ports } from "./ports.ts";
import { BUNDLE, ENTRIES, findEntry, inProject, MANIFEST, OUT_DIR, PACKAGED_MANIFEST, parseObject } from "./project.ts";
import { BRIDGE_ABI } from "./protocol.ts";
import { report, validate } from "./validate.ts";

const TITLE = "notcho build";
/** The oldest Bun whose bundler `notcho build` is tested with. */
export const MIN_BUN = "1.2.0";
const NOT_FOUND = 127;
/** The ES2023 library without what the sandbox lacks, which the project's tsconfig lists. */
export const SANDBOX_LIB = ".notcho/es2023.d.ts";

/** What a hot-reloaded build adds: Fast Refresh's component signatures, and the functions they call (ADR 0029). */
export const HOT_FLAGS = ["--react-fast-refresh", `--banner=${REFRESH_BANNER}`];

/** The flags of the commands that build: the mode and the flavor (§18). */
export const TARGET_FLAGS = {
  "--mode <name>": "build in this mode, reading its .env files (default: production; development for dev and test)",
  "--flavor <name>": "build this flavor of notcho.config.ts: its id, name, version and network, and its mode",
} as const;

/** The mode and flavor the command line asks for. */
export const targetOf = ({ values }: Invocation): Target => ({ mode: values?.get("--mode"), flavor: values?.get("--flavor") });

/** `notcho build`: type-check, bundle to one ESM file with a source map, write the build section, validate (§18). */
export function buildCommand(ports: Ports): Command {
  return {
    name: "build",
    summary: "type-check, bundle to dist/index.js with a source map, write the build section, then validate",
    flags: { "--json": "print what it finds as JSON, for tools and coding agents", ...TARGET_FLAGS },
    run: (invocation) => build(invocation.project, ports, { json: invocation.flags.has("--json"), target: targetOf(invocation) }),
  };
}

/** How to build a project; every field is optional. */
export interface BuildOptions {
  /** The folder the build goes in; by default the project's dist/. */
  out?: string | undefined;
  /** Print only the report, as JSON, a tool's failure included. */
  json?: boolean;
  /** The mode and flavor the command line asks for. */
  target?: Target;
  /** The mode when the target names none, nor its flavor; by default production. */
  mode?: string;
  /** Sign each component for hot reload's state (React Fast Refresh's transform), as `notcho dev` does (§16). */
  hot?: boolean;
}

/** Runs `notcho build` in `project` and returns its exit code. */
export async function build(project: string, ports: Ports, options: BuildOptions = {}): Promise<number> {
  const { out, json = false, target = {}, mode = "production", hot = false } = options;
  const fail = (message: string) => {
    if (json) return report([{ level: "error", message }], ports, TITLE, true);
    ports.err(`${TITLE}: ${message}`);
    return EXIT.failure;
  };
  const bun = await ports.run("bun", ["--version"], project);
  if (bun.code === NOT_FOUND) return fail("Bun is needed to build plugins: install it from https://bun.sh");
  const version = bun.stdout.trim();
  if (!semver.valid(version) || semver.lt(version, MIN_BUN)) {
    return fail(`Bun ${version} is too old; notcho build needs Bun ${MIN_BUN} or later (run bun upgrade)`);
  }

  const env = await environment(project, target, mode, ports);
  if ("error" in env) return fail(env.error);

  const entry = findEntry(project, ports);
  if (entry === undefined) {
    return report(
      [{ level: "error", file: ENTRIES[0] as string, message: "no entry point: add src/index.tsx (or .ts, .jsx, .js)" }],
      ports,
      TITLE,
      json,
    );
  }

  // A new project's tsconfig.json only refers editors to the sources' and the tests' configs; older ones are the sources'.
  const config = ["tsconfig.src.json", "tsconfig.json"].find((name) => ports.exists(inProject(project, name)));
  if (config !== undefined) {
    await writeSandboxLib(project, ports);
    const tsc = await ports.run("bun", ["x", "tsc", "--noEmit", "--pretty", "false", "-p", config], project);
    if (tsc.code !== 0) {
      // What validate would also find in the sources, so one build shows every error; its warnings wait for a bundle.
      const errors = validate(project, ports, out, false).filter((f) => f.level === "error");
      return report([...typeErrors(tsc.stdout, tsc.stderr, config), ...errors], ports, TITLE, json);
    }
  }

  const bundled = await ports.run(
    "bun",
    [
      "build",
      entry,
      "--outdir",
      out ?? OUT_DIR,
      "--entry-naming",
      "index.js",
      ...BUNDLE_FLAGS,
      ...env.flags,
      ...(hot ? HOT_FLAGS : []),
      "--sourcemap=external",
    ],
    project,
  );
  if (bundled.code !== 0) {
    if (json) return fail(`bun build failed: ${bundled.stderr.trim()}`);
    for (const line of bundled.stderr.trimEnd().split("\n")) ports.err(line);
    return fail("bun build failed");
  }

  const sdk = sdkVersion(project, ports);
  if (sdk === undefined) {
    const message = "@notcho/sdk is not installed: add it to dependencies and run bun install";
    return report([{ level: "error", file: "package.json", message }], ports, TITLE, json);
  }
  const dir = out ?? inProject(project, OUT_DIR);
  // What the messages call the outputs: project-relative in dist/, else where they are.
  const [bundle, packaged] = out === undefined ? [BUNDLE, PACKAGED_MANIFEST] : [join(out, "index.js"), join(out, MANIFEST)];
  const authored = parseObject(ports.readText(inProject(project, MANIFEST)));
  const manifest = authored && `${JSON.stringify({ ...flavored(authored, env.flavor), build: { sdk, abi: BRIDGE_ABI } }, null, 2)}\n`;
  if (manifest) ports.writeText(join(dir, MANIFEST), manifest);
  if (!json) ports.out(`${TITLE}: wrote ${bundle}${manifest ? `, ${bundle}.map and ${packaged}` : ` and ${bundle}.map`}`);
  // A flavor's manifest is the one checked: its id, name or version may break a rule the authored one keeps.
  const built = env.flavor && manifest ? { text: manifest, file: packaged } : undefined;
  return report(validate(project, ports, out, true, built), ports, TITLE, json);
}

/**
 * Writes the library plugins compile against with `noLib` (§11.6), built from the project's own TypeScript so it
 * matches tsc, and the types of the variables the bundle inlines; false when the project has no TypeScript.
 */
export async function writeSandboxLib(project: string, ports: Ports): Promise<boolean> {
  writeEnvTypes(project, ports);
  const lib = await ports.typescriptLib(project);
  if (lib) ports.writeText(inProject(project, SANDBOX_LIB), sandboxLib(lib));
  return lib !== undefined;
}

/** The version of the `@notcho/sdk` the bundle includes, from the nearest node_modules up from the project. */
export function sdkVersion(project: string, ports: Ports): string | undefined {
  for (let dir = project; ; dir = dirname(dir)) {
    const version = parseObject(ports.readText(join(dir, "node_modules", "@notcho", "sdk", "package.json")))?.version;
    if (typeof version === "string") return version;
    if (dirname(dir) === dir) return undefined;
  }
}

/** tsc's `--pretty false` diagnostics as findings: `file(line,col): error TSxxxx: message`, indented lines continuing one. */
function typeErrors(stdout: string, stderr: string, config: string): Finding[] {
  const findings: Finding[] = [];
  for (const line of stdout.split("\n")) {
    const located = /^(.+?)\((\d+),(\d+)\): error (TS\d+: .*)$/.exec(line);
    const global = /^error (TS\d+: .*)$/.exec(line);
    const last = findings.at(-1);
    if (located) {
      const [, file, row, column, message] = located as unknown as [string, string, string, string, string];
      // tsc's advice to include the DOM doesn't apply: plugins run in the sandbox.
      const text = message.replace(/^(TS2584: Cannot find name '(.+?)')\..*$/, "$1: the sandbox has no $2");
      findings.push({ level: "error", file: file.replaceAll("\\", "/"), line: Number(row), column: Number(column), message: text });
    } else if (global) findings.push({ level: "error", file: config, message: global[1] as string });
    else if (last && /^\s+\S/.test(line)) last.message += ` ${line.trim()}`;
  }
  if (findings.length === 0) findings.push({ level: "error", file: config, message: `tsc failed: ${`${stdout}${stderr}`.trim()}` });
  return findings;
}
