import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { DEVELOPER_FILES } from "../src/app.ts";
import { EXIT } from "../src/cli.ts";
import { doctorCommand } from "../src/doctor.ts";
import { fakePorts } from "./fakes.ts";

const home = join("/", "Users", "me with space");
const root = join(home, "my plugin");
const sdkJson = join(root, "node_modules", "@notcho", "sdk", "package.json");
const [containerFile, plainFile] = DEVELOPER_FILES.map((parts) => join(home, ...parts)) as [string, string];

function doctor(
  init: {
    bun?: { code?: number; stdout?: string; stderr?: string };
    sdk?: string | undefined;
    files?: Record<string, string>;
    listening?: number[];
    platform?: NodeJS.Platform;
    env?: Record<string, string | undefined>;
  } = {},
) {
  const sdk = "sdk" in init ? init.sdk : "1.2.3";
  return fakePorts({
    cwd: root,
    version: "1.2.3",
    env: init.env ?? { HOME: home },
    platform: init.platform ?? "darwin",
    listening: init.listening ?? [],
    files: {
      [join(root, "notcho.json")]: "{}",
      ...(sdk === undefined ? {} : { [sdkJson]: JSON.stringify({ version: sdk }) }),
      ...init.files,
    },
    run: () => init.bun ?? { code: 0, stdout: "1.2.20\n" },
  });
}

const run = (fake: ReturnType<typeof doctor>) =>
  doctorCommand(fake.ports).run({ project: root, projects: [root], flags: new Set(), operands: [] });

const connection = (port: unknown, token: unknown = "secret") => JSON.stringify({ port, token });

describe("notcho doctor (spec §13.4, §18)", () => {
  it("is described for --help", () => {
    const command = doctorCommand(doctor().ports);
    expect(command.name).toBe("doctor");
    expect(command.summary).toBe("check Bun, the CLI and SDK versions, and Notcho.app's developer connection");
    expect(command.flags).toEqual({});
    expect(command.operands).toBeUndefined();
  });

  it("passes every check when all is well, finding the sandboxed app's connection file", async () => {
    const fake = doctor({ files: { [containerFile]: connection(4321) }, listening: [4321] });
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.runs).toEqual([{ command: "bun", args: ["--version"], cwd: root }]);
    expect(fake.out).toEqual([
      "ok    Bun 1.2.20",
      "ok    @notcho/cli and @notcho/sdk 1.2.3",
      "ok    Notcho.app's developer connection is on (127.0.0.1:4321)",
    ]);
    expect(fake.err).toEqual([]);
  });

  it("looks where the app writes it, sandboxed then not (§13.4)", () => {
    const support = ["Library", "Application Support", "dev.notchonotcho.notcho", "developer.json"];
    expect(DEVELOPER_FILES).toEqual([["Library", "Containers", "dev.notchonotcho.notcho", "Data", ...support], support]);
  });

  it.each([1, 65535])("finds the connection file of an app outside the App Sandbox (port %i)", async (port) => {
    const fake = doctor({ files: { [plainFile]: connection(port) }, listening: [port] });
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.out[2]).toBe(`ok    Notcho.app's developer connection is on (127.0.0.1:${port})`);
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
    const fake = doctor({ sdk: "1.4.0", files: { [containerFile]: connection(1) }, listening: [1] });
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
    expect(fake.out[2]).toBe("warn  Notcho.app isn't running, or its developer connection is off (Settings → Developer)");
  });

  it("warns as if it weren't running when HOME isn't set", async () => {
    const fake = doctor({ env: {}, files: { [containerFile]: connection(4321) }, listening: [4321] });
    await run(fake);
    expect(fake.out[2]).toBe("warn  Notcho.app isn't running, or its developer connection is off (Settings → Developer)");
  });

  it("warns about a stale connection file when nothing listens on its port (offline is fine: only loopback is tried)", async () => {
    const fake = doctor({ files: { [containerFile]: connection(4321) }, listening: [4322] });
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.out[2]).toBe(
      `warn  ${containerFile} is stale: nothing listens on 127.0.0.1:4321; turn the developer connection off and on in Notcho.app`,
    );
  });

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
    const fake = doctor({ files: { [containerFile]: text }, listening: [4321] });
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.out[2]).toBe(
      `warn  ${containerFile} isn't a developer connection file: turn the developer connection off and on in Notcho.app`,
    );
  });

  it("skips the app check off macOS", async () => {
    const fake = doctor({ platform: "win32", files: { [containerFile]: connection(4321) }, listening: [4321] });
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.out[2]).toBe("warn  Notcho.app runs on macOS only: its developer connection isn't checked");
  });

  it("runs every check even when an earlier one fails", async () => {
    const fake = doctor({ bun: { code: 127 }, sdk: undefined });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.out).toHaveLength(3);
  });
});
