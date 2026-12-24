import { join } from "node:path";
import semver from "semver";
import { developerFile, NOT_RUNNING, RESTART, readConnection } from "./app.ts";
import { MIN_BUN, parseObject, sdkVersion } from "./build.ts";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import { BUILD_UI, devHostMissing, simulatorUi } from "./dev.ts";
import { nativeBinary } from "./native.ts";
import type { Ports } from "./ports.ts";
import { inProject, MANIFEST } from "./project.ts";
import { TEST_HOST_HINT } from "./test-host.ts";

type Level = "ok" | "warn" | "fail";
type Check = [Level, string];

const NOT_FOUND = 127;
// shortcut: only the usual install location is read; look the app up by its bundle id if users install it elsewhere.
const APP_PLIST = join("/", "Applications", "Notcho.app", "Contents", "Info.plist");
const UNCHECKED = "engines.notcho isn't checked against it";

/** `notcho doctor`: Bun, the CLI and SDK versions, Notcho.app, the hosts and the simulator UI (§18). Only failures exit 1. */
export function doctorCommand(ports: Ports): Command {
  return {
    name: "doctor",
    summary: "check Bun, the package versions, the dev and test hosts, the simulator UI and Notcho.app",
    flags: {},
    async run({ project }) {
      const checks = [
        await bun(project, ports),
        versions(project, ports),
        await app(ports),
        await devHost(project, ports),
        testHost(ports),
        ui(ports),
        // Off macOS, the app check above already says there is no app.
        ...(ports.platform === "darwin" ? [await engines(project, ports)] : []),
      ];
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

/** The dev host `notcho dev` starts, run with `--help` (which it refuses at once) to see that it starts at all. */
async function devHost(project: string, ports: Ports): Promise<Check> {
  const named = ports.env.NOTCHO_DEV_HOST;
  const command = named ?? "notcho-dev-host";
  const { code } = await ports.run(command, ["--help"], project);
  return code === NOT_FOUND ? ["fail", devHostMissing(named)] : ["ok", `the dev host is ${command}`];
}

/** The test host @notcho/test starts: `NOTCHO_TEST_HOST`, else the installed notcho's `test-host`. */
function testHost(ports: Ports): Check {
  const named = ports.env.NOTCHO_TEST_HOST;
  if (named !== undefined) {
    if (ports.exists(named)) return ["ok", `the test host is ${named}`];
    const build = "in a checkout of the Notcho repository, build it with cargo build --release -p notcho-test-host";
    return ["fail", `NOTCHO_TEST_HOST is ${named}, which doesn't exist: fix the path (${build})`];
  }
  const native = nativeBinary(ports);
  return "error" in native ? ["fail", `${native.error}. ${TEST_HOST_HINT}`] : ["ok", `the test host is ${native.path} test-host`];
}

function ui(ports: Ports): Check {
  const folder = simulatorUi(ports);
  return ports.exists(join(folder, "index.html"))
    ? ["ok", `the simulator UI is built, in ${folder}`]
    : ["fail", `the simulator UI isn't built: no index.html in ${folder}; build it with: ${BUILD_UI}`];
}

/** Whether the installed Notcho.app runs this plugin: its version against the manifest's `engines.notcho` (§12.2). */
async function engines(project: string, ports: Ports): Promise<Check> {
  const range = (parseObject(ports.readText(inProject(project, MANIFEST)))?.engines as { notcho?: unknown } | undefined)?.notcho;
  // validRange refuses what isn't a range string, a missing one or a number included.
  const valid = semver.validRange(range as string);
  if (valid === null) return ["warn", `${MANIFEST} has no valid engines.notcho: run notcho validate`];
  if (!ports.exists(APP_PLIST)) return ["warn", `Notcho.app isn't in /Applications: ${UNCHECKED}`];
  const read = await ports.run("plutil", ["-extract", "CFBundleShortVersionString", "raw", "-o", "-", APP_PLIST], project);
  const version = read.stdout.trim();
  if (read.code !== 0 || !semver.valid(version)) return ["warn", `Notcho.app's version can't be read from ${APP_PLIST}: ${UNCHECKED}`];
  return semver.satisfies(version, valid)
    ? ["ok", `Notcho.app ${version} meets ${MANIFEST}'s engines.notcho ${range}`]
    : [
        "fail",
        `Notcho.app ${version} won't run this plugin: ${MANIFEST}'s engines.notcho is ${range}; set it to ^${version}, or install a Notcho.app it allows`,
      ];
}
