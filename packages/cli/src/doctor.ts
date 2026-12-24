import { join } from "node:path";
import semver from "semver";
import { MIN_BUN, sdkVersion } from "./build.ts";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import type { Ports } from "./ports.ts";

type Level = "ok" | "warn" | "fail";
type Check = [Level, string];

const NOT_FOUND = 127;
const BUNDLE_ID = "dev.notchonotcho.notcho";
const SUPPORT = ["Library", "Application Support", BUNDLE_ID, "developer.json"];
/** Where Notcho.app writes its developer connection file (§13.4), under the user's home: sandboxed, then not. */
export const DEVELOPER_FILES: readonly (readonly string[])[] = [["Library", "Containers", BUNDLE_ID, "Data", ...SUPPORT], SUPPORT];
const RESTART = "turn the developer connection off and on in Notcho.app";

/** `notcho doctor`: Bun, the CLI and SDK versions, and Notcho.app's developer connection (§18). Only failures exit 1. */
export function doctorCommand(ports: Ports): Command {
  return {
    name: "doctor",
    summary: "check Bun, the CLI and SDK versions, and Notcho.app's developer connection",
    flags: {},
    async run({ project }) {
      const checks = [await bun(project, ports), versions(project, ports), await app(ports)];
      for (const [level, message] of checks) ports.out(`${level.padEnd(6)}${message}`);
      return checks.some(([level]) => level === "fail") ? EXIT.failure : EXIT.ok;
    },
  };
}

async function bun(project: string, ports: Ports): Promise<Check> {
  const { code, stdout, stderr } = await ports.run("bun", ["--version"], project);
  if (code === NOT_FOUND) return ["fail", "Bun isn't installed: get it from https://bun.sh"];
  if (code !== 0) {
    const why = stderr.trim();
    return ["fail", `bun --version failed (exit ${code})${why ? `: ${why}` : ""}`];
  }
  const version = stdout.trim();
  if (!semver.valid(version) || semver.lt(version, MIN_BUN)) {
    return ["fail", `Bun ${version} is too old: notcho needs Bun ${MIN_BUN} or later (run bun upgrade)`];
  }
  return ["ok", `Bun ${version}`];
}

function versions(project: string, ports: Ports): Check {
  const cli = ports.version;
  const sdk = sdkVersion(project, ports);
  if (sdk === undefined) return ["fail", "@notcho/sdk isn't installed in this project: run bun install"];
  if (sdk === cli) return ["ok", `@notcho/cli and @notcho/sdk ${cli}`];
  const pair = `@notcho/cli ${cli} and @notcho/sdk ${sdk}`;
  return semver.satisfies(sdk, `^${cli}`)
    ? ["warn", `${pair} differ: install the same version of both`]
    : ["fail", `${pair} don't match: install the same version of both`];
}

/** Reads the connection file and knocks on its loopback port. Nothing leaves the machine, so being offline changes nothing. */
async function app(ports: Ports): Promise<Check> {
  if (ports.platform !== "darwin") return ["warn", "Notcho.app runs on macOS only: its developer connection isn't checked"];
  const home = ports.env.HOME;
  const file = home === undefined ? undefined : DEVELOPER_FILES.map((parts) => join(home, ...parts)).find((path) => ports.exists(path));
  if (file === undefined) return ["warn", "Notcho.app isn't running, or its developer connection is off (Settings → Developer)"];
  const port = connectionPort(ports.readText(file));
  if (port === undefined) return ["warn", `${file} isn't a developer connection file: ${RESTART}`];
  // shortcut: reachability only; approved/pending needs the app's hello (NOT-111), add it there.
  if (!(await ports.listening(port))) return ["warn", `${file} is stale: nothing listens on 127.0.0.1:${port}; ${RESTART}`];
  return ["ok", `Notcho.app's developer connection is on (127.0.0.1:${port})`];
}

/** The port of a `{ port, token }` connection file, or undefined when it isn't one. */
function connectionPort(text: string | undefined): number | undefined {
  let value: unknown;
  try {
    value = JSON.parse(text as string);
  } catch {
    return undefined;
  }
  const { port, token } = (typeof value === "object" && value !== null ? value : {}) as { port?: unknown; token?: unknown };
  const valid = Number.isInteger(port) && (port as number) >= 1 && (port as number) <= 65535 && typeof token === "string" && token !== "";
  return valid ? (port as number) : undefined;
}
