import { join } from "node:path";
import semver from "semver";
import { developerFile, NOT_RUNNING, openApp } from "./app.ts";
import { MIN_BUN, sdkVersion } from "./build.ts";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import { BUILD_UI, devHostMissing, simulatorUi } from "./dev.ts";
import type { Ports } from "./ports.ts";
import { inProject, MANIFEST, parseObject } from "./project.ts";
import { nativeTestHost } from "./test-host.ts";

type Level = "ok" | "warn" | "fail";
type Check = [Level, string];

const NOT_FOUND = 127;
// shortcut: only NOTCHO_APP and the usual install location are read; look the app up by its bundle id if users install it elsewhere.
const INSTALLED_APP = join("/", "Applications", "notcho.app");
const UNCHECKED = "engines.notcho isn't checked against it";

/** `notcho doctor`: Bun, the CLI and SDK versions, notcho.app, the hosts and the simulator UI (§18). Only failures exit 1. */
export function doctorCommand(ports: Ports): Command {
  return {
    name: "doctor",
    summary: "check Bun, the package versions, the dev and test hosts, the simulator UI and notcho.app (in /Applications, or NOTCHO_APP)",
    flags: { "--json": "print the checks as JSON, for tools and coding agents" },
    async run({ project, flags }) {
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
      const ok = !checks.some(([level]) => level === "fail");
      if (flags.has("--json")) ports.out(JSON.stringify({ ok, checks: checks.map(([level, message]) => ({ level, message })) }, null, 2));
      else for (const [level, message] of checks) ports.out(`${level.padEnd(6)}${message}`);
      return ok ? EXIT.ok : EXIT.failure;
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

/** Opens the app's developer connection with the file's token, as `notcho dev --app` does, and closes it at once: with no `dev.load` sent, the app asks nothing. Only loopback is tried, so being offline changes nothing. */
async function app(ports: Ports): Promise<Check> {
  if (ports.platform !== "darwin") return ["warn", "notcho.app runs on macOS only: its developer connection isn't checked"];
  const file = developerFile(ports);
  if (file === undefined) return ["warn", NOT_RUNNING];
  const opened = await openApp(ports, file);
  if (typeof opened === "string") return ["warn", opened];
  opened.close();
  return ["ok", `notcho.app's developer connection is on, and the token in ${file} opens it`];
}

/** The dev host `notcho dev` starts, run with `--help` (which it refuses at once) to see that it starts at all. */
async function devHost(project: string, ports: Ports): Promise<Check> {
  const named = ports.env.NOTCHO_DEV_HOST;
  const command = named ?? "notcho-dev-host";
  const { code } = await ports.run(command, ["--help"], project);
  return code === NOT_FOUND ? ["fail", devHostMissing(named)] : ["ok", `the dev host is ${command}`];
}

/** The test host @notcho/test starts: `NOTCHO_TEST_HOST`, else the one `notcho test-host` runs. */
function testHost(ports: Ports): Check {
  const named = ports.env.NOTCHO_TEST_HOST;
  if (named !== undefined) {
    if (ports.exists(named)) return ["ok", `the test host is ${named}`];
    const build = "in a checkout of the notcho repository, build it with cargo build --release -p notcho-test-host";
    return ["fail", `NOTCHO_TEST_HOST is ${named}, which doesn't exist: fix the path (${build})`];
  }
  const native = nativeTestHost(ports);
  return "error" in native ? ["fail", native.error] : ["ok", `the test host is ${[native.path, ...native.args].join(" ")}`];
}

function ui(ports: Ports): Check {
  const folder = simulatorUi(ports);
  return ports.exists(join(folder, "index.html"))
    ? ["ok", `the simulator UI is built, in ${folder}`]
    : ["fail", `the simulator UI isn't built: no index.html in ${folder}; build it with: ${BUILD_UI}`];
}

/** Whether notcho.app (`NOTCHO_APP`, else the installed one) runs this plugin: its version against the manifest's `engines.notcho` (§12.2). */
async function engines(project: string, ports: Ports): Promise<Check> {
  const range = (parseObject(ports.readText(inProject(project, MANIFEST)))?.engines as { notcho?: unknown } | undefined)?.notcho;
  // validRange refuses what isn't a range string, a missing one or a number included.
  const valid = semver.validRange(range as string);
  if (valid === null) return ["warn", `${MANIFEST} has no valid engines.notcho: run notcho validate`];
  const named = ports.env.NOTCHO_APP;
  if (named !== undefined && !ports.exists(named)) {
    const fix = "fix the path (bash hosts/macos/smoke.sh builds one in a checkout), or unset it to check /Applications/notcho.app";
    return ["fail", `NOTCHO_APP is ${named}, which doesn't exist: ${fix}`];
  }
  const plist = join(named ?? INSTALLED_APP, "Contents", "Info.plist");
  if (named === undefined && !ports.exists(plist))
    return ["warn", `notcho.app isn't in /Applications (set NOTCHO_APP to one built elsewhere): ${UNCHECKED}`];
  const read = await ports.run("plutil", ["-extract", "CFBundleShortVersionString", "raw", "-o", "-", plist], project);
  const version = read.stdout.trim();
  if (read.code !== 0 || !semver.valid(version)) return ["warn", `notcho.app's version can't be read from ${plist}: ${UNCHECKED}`];
  return semver.satisfies(version, valid)
    ? ["ok", `notcho.app ${version} meets ${MANIFEST}'s engines.notcho ${range}`]
    : [
        "fail",
        `notcho.app ${version} won't run this plugin: ${MANIFEST}'s engines.notcho is ${range}; set it to ^${version}, or install a notcho.app it allows`,
      ];
}
