import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { EXIT } from "../src/cli.ts";
import { testHostCommand } from "../src/test-host.ts";
import { fakePorts } from "./fakes.ts";

const root = join("C:\\", "Users", "me", "my plugin");
const folder = join("C:\\", "Program Files", "nodejs", "node_modules", "@notcho", "cli-win32-x64");
const binary = join(folder, "bin", "notcho.exe");

function host(init: { installed?: boolean; exit?: number } = {}) {
  return fakePorts({
    cwd: root,
    platform: "win32",
    arch: "x64",
    packages: { "@notcho/cli-win32-x64": folder },
    files: init.installed === false ? {} : { [binary]: "" },
    exec: () => init.exit ?? 0,
  });
}

const run = (fake: ReturnType<typeof host>) =>
  testHostCommand(fake.ports).run({ project: root, projects: [root], flags: new Set(), operands: [] });

describe("notcho test-host (spec §17, §18)", () => {
  it("is described for --help", () => {
    const command = testHostCommand(host().ports);
    expect(command.name).toBe("test-host");
    expect(command.summary).toBe("serve the test host on stdio, as @notcho/test runs it");
    expect(command.flags).toEqual({});
    expect(command.operands).toBeUndefined();
  });

  it("runs the native notcho's test-host on the CLI's stdio, from a path with spaces (.exe on Windows)", async () => {
    const fake = host();
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.execs).toEqual([{ command: binary, args: ["test-host"], cwd: root }]);
  });

  it("exits with the host's failure", async () => {
    expect(await run(host({ exit: 1 }))).toBe(EXIT.failure);
  });

  it("says why when the native notcho can't be found, without running anything", async () => {
    const fake = host({ installed: false });
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.execs).toEqual([]);
    expect(fake.err).toEqual([
      `notcho test-host: ${binary} is missing: reinstall @notcho/cli with its optional dependencies (not --omit=optional or --no-optional)`,
      "Or set NOTCHO_TEST_HOST to a test host (in a checkout of the notcho repository, build it with cargo build --release -p notcho-test-host; it lands in target/release/).",
    ]);
  });
});
