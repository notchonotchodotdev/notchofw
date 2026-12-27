import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { EXIT } from "../src/cli.ts";
import { BUNDLED_UI } from "../src/dev.ts";
import { doctorCommand } from "../src/doctor.ts";
import { fakePorts } from "./fakes.ts";

const home = join("/", "Users", "me with space");
const root = join(home, "my plugin");
const sdkJson = join(root, "node_modules", "@notcho", "sdk", "package.json");
const support = ["Library", "Application Support", "dev.notchonotcho.notcho", "developer.json"];
const containerFile = join(home, "Library", "Containers", "dev.notchonotcho.notcho", "Data", ...support);
const plainFile = join(home, ...support);

const ui = join("/", "opt", "notcho ui");
const testHost = join("/", "opt", "notcho hosts", "notcho-test-host");
const devHost = join("/", "opt", "notcho hosts", "notcho-dev-host");
const plist = join("/", "Applications", "notcho.app", "Contents", "Info.plist");
const nativeFolder = join(root, "node_modules", "@notcho", "cli-darwin-arm64");
const native = join(nativeFolder, "bin", "notcho");

function doctor(
  init: {
    bun?: { code?: number; stdout?: string; stderr?: string };
    sdk?: string | undefined;
    files?: Record<string, string>;
    /** Whether the app's socket opens with the file's token (the default). */
    opens?: boolean;
    /** The status the app answers an upgrade with when it turns the socket away. */
    status?: number;
    platform?: NodeJS.Platform;
    env?: Record<string, string | undefined>;
    /** The dev host's exit code when run with --help: 127 when it isn't found. */
    devHost?: number;
    /** What plutil reads as notcho.app's version. */
    plutil?: { code?: number; stdout?: string };
    /** The manifest, `{}` without engines. */
    manifest?: string;
    packages?: Record<string, string>;
  } = {},
) {
  const sdk = "sdk" in init ? init.sdk : "1.2.3";
  return fakePorts({
    cwd: root,
    version: "1.2.3",
    env: { HOME: home, NOTCHO_SIMULATOR_UI: ui, NOTCHO_TEST_HOST: testHost, NOTCHO_DEV_HOST: devHost, ...init.env },
    platform: init.platform ?? "darwin",
    connect: () => init.opens ?? true,
    upgradeStatus: () => init.status,
    packages: init.packages ?? {},
    files: {
      [join(root, "notcho.json")]: init.manifest ?? JSON.stringify({ engines: { notcho: "^1.0.0" } }),
      [join(ui, "index.html")]: "<!doctype html>",
      [testHost]: "",
      [plist]: "",
      ...(sdk === undefined ? {} : { [sdkJson]: JSON.stringify({ version: sdk }) }),
      ...init.files,
    },
    run: ({ command }) => {
      if (command === "bun") return init.bun ?? { code: 0, stdout: "1.2.20\n" };
      if (command === "plutil") return init.plutil ?? { stdout: "1.0.0\n" };
      return { code: init.devHost ?? 2 };
    },
  });
}

const run = (fake: ReturnType<typeof doctor>) =>
  doctorCommand(fake.ports).run({ project: root, projects: [root], flags: new Set(), operands: [] });

const connection = (port: unknown, token: unknown = "secret") => JSON.stringify({ port, token });

describe("notcho doctor (spec §13.4, §18)", () => {
  it("is described for --help", () => {
    const command = doctorCommand(doctor().ports);
    expect(command.name).toBe("doctor");
    expect(command.summary).toBe(
      "check Bun, the package versions, the dev and test hosts, the simulator UI and notcho.app (in /Applications, or NOTCHO_APP)",
    );
    expect(command.flags).toEqual({ "--json": "print the checks as JSON, for tools and coding agents" });
    expect(command.operands).toBeUndefined();
  });

  it("prints the checks as JSON for --json, ok only when none fails", async () => {
    for (const [sdk, ok] of [
      ["1.2.3", true],
      [undefined, false],
    ] as const) {
      const fake = doctor({ sdk, platform: "linux" });
      const code = await doctorCommand(fake.ports).run({ project: root, projects: [root], flags: new Set(["--json"]), operands: [] });
      expect(code).toBe(ok ? EXIT.ok : EXIT.failure);
      expect(fake.out).toHaveLength(1);
      const printed = JSON.parse(fake.out[0] as string);
      expect(printed.ok).toBe(ok);
      expect(printed.checks[1]).toEqual(
        ok
          ? { level: "ok", message: "@notcho/cli and @notcho/sdk 1.2.3" }
          : { level: "fail", message: "@notcho/sdk isn't installed in this project: run bun install" },
      );
      expect(printed.checks).toHaveLength(6);
    }
  });

  it("passes every check when all is well, finding the sandboxed app's connection file", async () => {
    const fake = doctor({ files: { [containerFile]: connection(4321) } });
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.runs).toEqual([
      { command: "bun", args: ["--version"], cwd: root },
      { command: devHost, args: ["--help"], cwd: root },
      { command: "plutil", args: ["-extract", "CFBundleShortVersionString", "raw", "-o", "-", plist], cwd: root },
    ]);
    expect(fake.out).toEqual([
      "ok    Bun 1.2.20",
      "ok    @notcho/cli and @notcho/sdk 1.2.3",
      `ok    notcho.app's developer connection is on, and the token in ${containerFile} opens it`,
      `ok    the dev host is ${devHost}`,
      `ok    the test host is ${testHost}`,
      `ok    the simulator UI is built, in ${ui}`,
      "ok    notcho.app 1.0.0 meets notcho.json's engines.notcho ^1.0.0",
    ]);
    expect(fake.err).toEqual([]);
    // It connected with the token, then closed at once, sending nothing, so the app asks nothing.
    const [socket] = fake.sockets;
    expect(socket?.url).toBe("ws://127.0.0.1:4321/developer?token=secret");
    expect(socket?.closed).toBe(true);
    expect(socket?.sent).toEqual([]);
  });

  it.each([1, 65535])("finds the connection file of an app outside the App Sandbox (port %i)", async (port) => {
    const fake = doctor({ files: { [plainFile]: connection(port) } });
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.out[2]).toBe(`ok    notcho.app's developer connection is on, and the token in ${plainFile} opens it`);
  });

  it("fails without Bun, saying how to get it", async () => {
    const fake = doctor({ bun: { code: 127 } });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out[0]).toBe("fail  Bun isn't installed: get it from https://bun.sh");
  });

  it.each([
    [{ code: 1, stderr: "bun: bad CPU type\n" }, "fail  bun --version failed (exit 1): bun: bad CPU type"],
    [{ code: 134, stderr: " " }, "fail  bun --version failed (exit 134)"],
  ])("reports a failing bun --version as the failure it is (%j)", async (bun, line) => {
    const fake = doctor({ bun });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out[0]).toBe(line);
  });

  it.each(["1.1.9", "garbage", ""])("fails with a Bun older than 1.2.0 or an unreadable version (%j)", async (version) => {
    const fake = doctor({ bun: { code: 0, stdout: version } });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out[0]).toBe(`fail  Bun ${version} is too old: notcho needs Bun 1.2.0 or later (run bun upgrade)`);
  });

  it("accepts Bun 1.2.0 exactly", async () => {
    const fake = doctor({ bun: { code: 0, stdout: "1.2.0" } });
    await run(fake);
    expect(fake.out[0]).toBe("ok    Bun 1.2.0");
  });

  it("warns when the SDK differs from the CLI within the same ^ range", async () => {
    const fake = doctor({ sdk: "1.4.0", files: { [containerFile]: connection(1) } });
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.out[1]).toBe("warn  @notcho/cli 1.2.3 and @notcho/sdk 1.4.0 differ: install the same version of both");
  });

  it.each(["2.0.0", "1.2.2"])("fails when the SDK (%s) is outside the CLI's ^ range", async (sdk) => {
    const fake = doctor({ sdk });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out[1]).toBe(`fail  @notcho/cli 1.2.3 and @notcho/sdk ${sdk} don't match: install the same version of both`);
  });

  it("fails when the SDK isn't installed", async () => {
    const fake = doctor({ sdk: undefined });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out[1]).toBe("fail  @notcho/sdk isn't installed in this project: run bun install");
  });

  it("warns, without failing, when the app isn't running or its connection is off", async () => {
    const fake = doctor();
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.out[2]).toBe("warn  notcho.app isn't running, or its developer connection is off (Settings → Developer)");
  });

  it("warns as if it weren't running when HOME isn't set", async () => {
    const fake = doctor({ env: { HOME: undefined }, files: { [containerFile]: connection(4321) } });
    await run(fake);
    expect(fake.out[2]).toBe("warn  notcho.app isn't running, or its developer connection is off (Settings → Developer)");
  });

  it.each([
    [undefined, "notcho.app isn't running, or its developer connection is off (Settings → Developer)"],
    [401, `notcho.app refused the token in ${containerFile}: it's stale; turn the developer connection off and on in notcho.app`],
    [404, `notcho.app refused the token in ${containerFile}: it's stale; turn the developer connection off and on in notcho.app`],
    [
      503,
      "notcho.app has too many developer sessions open (8 at most): quit another notcho dev --app, or disconnect one in Settings → Developer",
    ],
  ])(
    "warns as notcho dev --app says when the socket is turned away (status %s; offline is fine: only loopback is tried)",
    async (status, why) => {
      const fake = doctor({ files: { [containerFile]: connection(4321) }, opens: false, ...(status === undefined ? {} : { status }) });
      expect(await run(fake)).toBe(EXIT.ok);
      expect(fake.out[2]).toBe(`warn  ${why}`);
    },
  );

  it.each([
    ["not JSON", "{"],
    ["not an object", "[]"],
    ["null", "null"],
    ["no port", JSON.stringify({ token: "t" })],
    ["port 0", connection(0)],
    ["port too big", connection(65536)],
    ["fractional port", connection(1.5)],
    ["string port", connection("4321")],
    ["no token", JSON.stringify({ port: 4321 })],
    ["empty token", connection(4321, "")],
  ])("warns about an unreadable connection file (%s)", async (_, text) => {
    const fake = doctor({ files: { [containerFile]: text } });
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.out[2]).toBe(
      `warn  ${containerFile} isn't a developer connection file: turn the developer connection off and on in notcho.app`,
    );
    expect(fake.sockets).toEqual([]);
  });

  it.each([
    ["linux", {}, join(home, ".local", "share", "notcho", "developer.json")],
    ["win32", { LOCALAPPDATA: join("C:", "App Data") }, join("C:", "App Data", "notcho", "developer.json")],
  ] as const)("checks notcho's connection on %s, but not its version, which only a macOS bundle says", async (platform, env, file) => {
    const fake = doctor({ platform, env, files: { [containerFile]: connection(4321), [file]: connection(4321) } });
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.out[2]).toBe(`ok    notcho's developer connection is on, and the token in ${file} opens it`);
    expect(fake.out).toHaveLength(6);
    expect(fake.runs.map((r) => r.command)).not.toContain("plutil");
  });

  it("warns that notcho isn't running off macOS when it has written no connection file", async () => {
    const fake = doctor({ platform: "linux", files: { [containerFile]: connection(4321) } });
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.out[2]).toBe("warn  notcho isn't running, or its developer connection is off (Settings → Developer)");
  });

  it("runs every check even when an earlier one fails", async () => {
    const fake = doctor({ bun: { code: 127 }, sdk: undefined });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out).toHaveLength(7);
  });

  it("finds the dev host on the PATH when NOTCHO_DEV_HOST isn't set", async () => {
    const fake = doctor({ env: { NOTCHO_DEV_HOST: undefined } });
    await run(fake);
    expect(fake.runs[1]).toEqual({ command: "notcho-dev-host", args: ["--help"], cwd: root });
    expect(fake.out[3]).toBe("ok    the dev host is notcho-dev-host");
  });

  it("fails when the dev host isn't on the PATH, saying how to build it", async () => {
    const fake = doctor({ env: { NOTCHO_DEV_HOST: undefined }, devHost: 127 });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out[3]).toBe(
      "fail  notcho-dev-host wasn't found: put it on the PATH or set NOTCHO_DEV_HOST to it (in a checkout of the notcho repository, build it with cargo build --release -p notcho-dev-host)",
    );
  });

  it("fails when NOTCHO_DEV_HOST names a program that can't be run", async () => {
    const fake = doctor({ devHost: 127 });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out[3]).toBe(
      `fail  NOTCHO_DEV_HOST is ${devHost}, which can't be run: fix the path (in a checkout of the notcho repository, build it with cargo build --release -p notcho-dev-host)`,
    );
  });

  it("fails when NOTCHO_TEST_HOST names a file that doesn't exist", async () => {
    const missing = join("/", "nowhere", "notcho-test-host");
    const fake = doctor({ env: { NOTCHO_TEST_HOST: missing } });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out[4]).toBe(
      `fail  NOTCHO_TEST_HOST is ${missing}, which doesn't exist: fix the path (in a checkout of the notcho repository, build it with cargo build --release -p notcho-test-host)`,
    );
  });

  it("without NOTCHO_TEST_HOST, finds the installed notcho's test host", async () => {
    const fake = doctor({
      env: { NOTCHO_TEST_HOST: undefined },
      packages: { "@notcho/cli-darwin-arm64": nativeFolder },
      files: { [native]: "" },
    });
    await run(fake);
    expect(fake.out[4]).toBe(`ok    the test host is ${native} test-host`);
  });

  it("without NOTCHO_TEST_HOST or the installed notcho, fails saying both ways to a test host", async () => {
    const fake = doctor({ env: { NOTCHO_TEST_HOST: undefined } });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out[4]).toBe(
      "fail  @notcho/cli-darwin-arm64 isn't installed: reinstall @notcho/cli with its optional dependencies (not --omit=optional or --no-optional). Or set NOTCHO_TEST_HOST to a test host (in a checkout of the notcho repository, build it with cargo build --release -p notcho-test-host; it lands in target/release/).",
    );
  });

  it("without NOTCHO_TEST_HOST, in a checkout, finds the test host built there", async () => {
    const checkout = join("/", "Users", "me", "my repos", "notchofw");
    const built = join(checkout, "target", "release", "notcho-test-host");
    const fake = doctor({
      env: { NOTCHO_TEST_HOST: undefined },
      packages: { "@notcho/cli-darwin-arm64": join(checkout, "packaging", "npm", "darwin-arm64") },
      files: { [built]: "" },
    });
    await run(fake);
    expect(fake.out[4]).toBe(`ok    the test host is ${built}`);
  });

  it("without NOTCHO_TEST_HOST, in a checkout without a built test host, fails saying to set it", async () => {
    const checkout = join("/", "Users", "me", "my repos", "notchofw");
    const fake = doctor({
      env: { NOTCHO_TEST_HOST: undefined },
      packages: { "@notcho/cli-darwin-arm64": join(checkout, "packaging", "npm", "darwin-arm64") },
    });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out[4]).toBe(
      `fail  set NOTCHO_TEST_HOST to a test host: this @notcho/cli comes from a checkout of the notcho repository, which has no prebuilt notcho. Build one with cargo build --release -p notcho-test-host in ${checkout}, then set NOTCHO_TEST_HOST=${join(checkout, "target", "release", "notcho-test-host")}`,
    );
  });

  it("fails when the simulator UI isn't built, saying how to build it", async () => {
    // A folder without the page, as an unbuilt apps/simulator is.
    const nowhere = join("/", "nowhere");
    const fake = doctor({ env: { NOTCHO_SIMULATOR_UI: nowhere }, files: { [join(nowhere, "src", "main.ts")]: "" } });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out[5]).toBe(
      `fail  the simulator UI isn't built: no index.html in ${nowhere}; build it with: bun run --cwd apps/simulator build (or set NOTCHO_SIMULATOR_UI to its folder)`,
    );
  });

  it("looks for the bundled simulator UI without NOTCHO_SIMULATOR_UI", async () => {
    const fake = doctor({ env: { NOTCHO_SIMULATOR_UI: undefined }, files: { [join(BUNDLED_UI, "index.html")]: "" } });
    await run(fake);
    expect(fake.out[5]).toBe(`ok    the simulator UI is built, in ${BUNDLED_UI}`);
  });

  it("fails when notcho.app's version is outside engines.notcho, saying what to set", async () => {
    const fake = doctor({ manifest: JSON.stringify({ engines: { notcho: "^2.0.0" } }), plutil: { stdout: "1.4.0\n" } });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out[6]).toBe(
      "fail  notcho.app 1.4.0 won't run this plugin: notcho.json's engines.notcho is ^2.0.0; set it to ^1.4.0, or install a notcho.app it allows",
    );
  });

  it("warns, without failing, when notcho.app isn't installed", async () => {
    const fake = doctor();
    fake.files.delete(plist);
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.out[6]).toBe(
      "warn  notcho.app isn't in /Applications (set NOTCHO_APP to one built elsewhere): engines.notcho isn't checked against it",
    );
    expect(fake.runs.map((r) => r.command)).not.toContain("plutil");
  });

  it("checks the notcho.app NOTCHO_APP names, in a path with spaces, ahead of /Applications", async () => {
    const app = join("/", "Users", "me", "my repos", "notchofw", "hosts", "macos", "build", "Debug", "notcho.app");
    const built = join(app, "Contents", "Info.plist");
    const fake = doctor({ env: { NOTCHO_APP: app }, files: { [app]: "", [built]: "" }, plutil: { stdout: "1.2.0\n" } });
    fake.files.delete(plist);
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.runs.find((r) => r.command === "plutil")?.args).toEqual([
      "-extract",
      "CFBundleShortVersionString",
      "raw",
      "-o",
      "-",
      built,
    ]);
    expect(fake.out[6]).toBe("ok    notcho.app 1.2.0 meets notcho.json's engines.notcho ^1.0.0");
  });

  it("warns that the version can't be read when NOTCHO_APP names a folder that isn't an app", async () => {
    const folder = join("/", "Users", "me", "my repos");
    const fake = doctor({ env: { NOTCHO_APP: folder }, files: { [folder]: "" }, plutil: { code: 1, stdout: "" } });
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.out[6]).toBe(
      `warn  notcho.app's version can't be read from ${join(folder, "Contents", "Info.plist")}: engines.notcho isn't checked against it`,
    );
  });

  it("fails when NOTCHO_APP names a path that doesn't exist, without falling back to /Applications", async () => {
    const app = join("/", "Users", "me", "my repos", "gone", "notcho.app");
    const fake = doctor({ env: { NOTCHO_APP: app } });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out[6]).toBe(
      `fail  NOTCHO_APP is ${app}, which doesn't exist: fix the path (bash hosts/macos/smoke.sh builds one in a checkout), or unset it to check /Applications/notcho.app`,
    );
    expect(fake.runs.map((r) => r.command)).not.toContain("plutil");
  });

  it.each([
    ["plutil fails", { code: 1, stdout: "1.0.0" }],
    ["not a version", { stdout: "dev\n" }],
  ])("warns when notcho.app's version can't be read (%s)", async (_, plutil) => {
    const fake = doctor({ plutil });
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.out[6]).toBe(`warn  notcho.app's version can't be read from ${plist}: engines.notcho isn't checked against it`);
  });

  it.each([
    ["no engines", "{}"],
    ["not JSON", "{"],
    ["not a range", JSON.stringify({ engines: { notcho: "soon" } })],
    ["not a string", JSON.stringify({ engines: { notcho: 1 } })],
  ])("warns when the manifest has no engines.notcho range to check (%s)", async (_, manifest) => {
    const fake = doctor({ manifest });
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.out[6]).toBe("warn  notcho.json has no valid engines.notcho: run notcho validate");
  });
});
