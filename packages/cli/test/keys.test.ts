import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { EXIT } from "../src/cli.ts";
import { keysCommand } from "../src/keys.ts";
import { fakePorts } from "./fakes.ts";

const cwd = join("/", "Users", "me", "my keys");
const NATIVE = join("/", "nm", "cli-darwin-arm64");
const NOTCHO = join(NATIVE, "bin", "notcho");

function world({ installed = true, exit = 0 } = {}) {
  return fakePorts({
    cwd,
    platform: "darwin",
    arch: "arm64",
    packages: { "@notcho/cli-darwin-arm64": NATIVE },
    files: installed ? { [NOTCHO]: "" } : {},
    exec: () => exit,
  });
}

const run = (fake: ReturnType<typeof world>, operands: string[]) =>
  keysCommand(fake.ports).run({ project: cwd, projects: [cwd], flags: new Set(), operands });

describe("notcho keys (ADR 0031)", () => {
  it("is described for --help and runs outside a plugin project", () => {
    const command = keysCommand(world().ports);
    expect(command.name).toBe("keys");
    expect(command.summary).toBe("make, show, rotate, revoke, export or import the key notcho pack signs packages with");
    expect(command.anywhere).toBe(true);
    expect(command.flags).toEqual({});
    expect(command.operands).toEqual({
      usage: "new | show | rotate | revoke <feed>... | export <file> | import <file>",
      summary:
        "new makes a key in the OS keychain; show prints its public key and fingerprint; rotate replaces it with a new key it signs over to, which every later package and feed carries; revoke adds its revocation to each update feed <feed>, to upload again; export writes it to <file>, encrypted with the passphrase in NOTCHO_SIGNING_PASSPHRASE, for a backup or for CI (NOTCHO_SIGNING_KEY); import stores such a backup in the OS keychain",
    });
  });

  it("has the native notcho make or show the key in the OS keychain", async () => {
    for (const action of ["new", "show", "rotate"]) {
      const fake = world();
      expect(await run(fake, [action])).toBe(EXIT.ok);
      expect(fake.execs).toEqual([{ command: NOTCHO, args: ["keys", action], cwd }]);
    }
  });

  it.each(["export", "import"])("%ss a file named relative to the working directory, a path with spaces", async (action) => {
    const fake = world();
    expect(await run(fake, [action, "backup key.json"])).toBe(EXIT.ok);
    expect(fake.execs).toEqual([{ command: NOTCHO, args: ["keys", action, resolve(cwd, "backup key.json")], cwd }]);
  });

  it("revokes the key in each feed named relative to the working directory, paths with spaces", async () => {
    const fake = world();
    expect(await run(fake, ["revoke", "my feed.json", "b.json"])).toBe(EXIT.ok);
    expect(fake.execs).toEqual([{ command: NOTCHO, args: ["keys", "revoke", resolve(cwd, "my feed.json"), resolve(cwd, "b.json")], cwd }]);
  });

  it("fails when the native notcho does", async () => {
    expect(await run(world({ exit: 1 }), ["show"])).toBe(EXIT.failure);
  });

  it("says why when there is no native notcho, running nothing", async () => {
    const fake = world({ installed: false });
    expect(await run(fake, ["new"])).toBe(EXIT.failure);
    expect(fake.execs).toEqual([]);
    expect(fake.err).toEqual([
      `notcho keys: ${NOTCHO} is missing: reinstall @notcho/cli with its optional dependencies (not --omit=optional or --no-optional)`,
    ]);
  });

  it.each([
    [[]],
    [["spin"]],
    [["new", "x"]],
    [["show", "x"]],
    [["rotate", "x"]],
    [["export"]],
    [["export", "a", "b"]],
    [["import"]],
    [["revoke"]],
  ])("refuses %j as a usage error", async (operands) => {
    const fake = world();
    expect(await run(fake, operands)).toBe(EXIT.usage);
    expect(fake.err).toEqual([
      `notcho keys: expected new, show, rotate, revoke <feed>..., export <file> or import <file>, not "${operands.join(" ")}".`,
      "Run notcho keys --help for its usage.",
    ]);
    expect(fake.execs).toEqual([]);
  });
});
