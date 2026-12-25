import { dirname, join } from "node:path";
import { sandboxLib } from "@notcho/sdk/sandbox-lib";
import { BUNDLE_FLAGS } from "@notcho/test/bundling";
import semver from "semver";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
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

/** `notcho build`: type-check, bundle to one ESM file with a source map, write the build section, validate (§18). */
export function buildCommand(ports: Ports): Command {
  return {
    name: "build",
    summary: "type-check, bundle to dist/index.js with a source map, write the build section, then validate",
    flags: { "--json": "print what it finds as JSON, for tools and coding agents" },
    run: (invocation) => build(invocation.project, ports, undefined, invocation.flags.has("--json")),
  };
}

/**
 * Runs `notcho build` in `project`, writing to `out` (default: its dist/), and returns its exit code. With `json`, it
 * prints only the report, as JSON, a tool's failure included.
 */
export async function build(project: string, ports: Ports, out?: string, json = false): Promise<number> {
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
    ["build", entry, "--outdir", out ?? OUT_DIR, "--entry-naming", "index.js", ...BUNDLE_FLAGS, "--sourcemap=external"],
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
  const manifest = parseObject(ports.readText(inProject(project, MANIFEST)));
  if (manifest) ports.writeText(join(dir, MANIFEST), `${JSON.stringify({ ...manifest, build: { sdk, abi: BRIDGE_ABI } }, null, 2)}\n`);
  if (!json) ports.out(`${TITLE}: wrote ${bundle}${manifest ? `, ${bundle}.map and ${packaged}` : ` and ${bundle}.map`}`);
  return report(validate(project, ports, out), ports, TITLE, json);
}

/**
 * Writes the library plugins compile against with `noLib` (§11.6), built from the project's own TypeScript so it
 * matches tsc; false when the project has no TypeScript.
 */
export async function writeSandboxLib(project: string, ports: Ports): Promise<boolean> {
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
