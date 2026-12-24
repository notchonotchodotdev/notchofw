import semver from "semver";
import { developerFile, NOT_RUNNING, RESTART, readConnection } from "./app.ts";
import { MIN_BUN, sdkVersion } from "./build.ts";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import type { Ports } from "./ports.ts";

type Level = "ok" | "warn" | "fail";
type Check = [Level, string];

const NOT_FOUND = 127;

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
  const file = developerFile(ports);
  if (file === undefined) return ["warn", NOT_RUNNING];
  const port = readConnection(ports.readText(file))?.port;
  if (port === undefined) return ["warn", `${file} isn't a developer connection file: ${RESTART}`];
  // shortcut: reachability only, so a stale token on a reused port passes; connect with the token (NOT-344).
  if (!(await ports.listening(port))) return ["warn", `${file} is stale: nothing listens on 127.0.0.1:${port}; ${RESTART}`];
  return ["ok", `Notcho.app's developer connection is on (127.0.0.1:${port})`];
}
