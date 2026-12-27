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
    expect(command.summary).toBe("make, show, rotate, revoke, export, import or link the key notcho pack signs packages with");
    expect(command.anywhere).toBe(true);
    expect(command.flags).toEqual({});
    expect(command.operands).toEqual({
      usage: "new | show | rotate | revoke <feed>... | export <file> | import <file> | link <code>",
      summary:
        "new makes a key in the OS keychain; show prints its public key and fingerprint; rotate replaces it with a new key it signs over to, which every later package and feed carries; revoke adds its revocation to each update feed <feed>, to upload again; export writes it to <file>, encrypted with the passphrase in NOTCHO_SIGNING_PASSPHRASE, for a backup or for CI (NOTCHO_SIGNING_KEY); import stores such a backup in the OS keychain; link links it to the marketplace account notcho login signed in to, with <code> from your authenticator app",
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
    [["link"]],
    [["link", "1", "2"]],
  ])("refuses %j as a usage error", async (operands) => {
    const fake = world();
    expect(await run(fake, operands)).toBe(EXIT.usage);
    expect(fake.err).toEqual([
      `notcho keys: expected new, show, rotate, revoke <feed>..., export <file>, import <file> or link <code>, not "${operands.join(" ")}".`,
      "Run notcho keys --help for its usage.",
    ]);
    expect(fake.execs).toEqual([]);
  });
});

describe("notcho keys link (ADR 0032 §2)", () => {
  const API = "https://market.example";
  const UA = "notcho/1.2.3 (darwin)";
  const answer = (status: number, body?: unknown) => ({ status, body: body === undefined ? "" : JSON.stringify(body) });
  const SIGNED = { key: "ed25519:abc", signature: "sig" };

  function linking({
    answers = [answer(200, { account: "acc1", nonce: "n1" }), answer(204)] as ({ status: number; body: string } | undefined)[],
    token = { stdout: "nmk_tok\n" } as Partial<{ code: number; stdout: string; stderr: string }>,
    sign = { stdout: `${JSON.stringify(SIGNED)}\n` } as Partial<{ code: number; stdout: string; stderr: string }>,
  } = {}) {
    const queue = [...answers];
    return fakePorts({
      cwd,
      env: { NOTCHO_MARKET_URL: API },
      platform: "darwin",
      arch: "arm64",
      packages: { "@notcho/cli-darwin-arm64": NATIVE },
      files: { [NOTCHO]: "" },
      run: (call) => (call.args[0] === "market-token" ? token : sign),
      request: () => queue.shift(),
    });
  }

  it("signs the marketplace's challenge with the key and links it with the one-time code", async () => {
    const fake = linking();
    expect(await run(fake, ["link", "123456"])).toBe(EXIT.ok);
    expect(fake.runs).toEqual([
      { command: NOTCHO, args: ["market-token", "show"], cwd },
      { command: NOTCHO, args: ["keys", "sign-link", "acc1", "n1"], cwd },
    ]);
    const bearer = { "user-agent": UA, accept: "application/json", authorization: "Bearer nmk_tok" };
    expect(fake.requests).toEqual([
      { url: `${API}/v1/keys/challenge`, method: "POST", headers: bearer },
      {
        url: `${API}/v1/keys/link`,
        method: "POST",
        headers: { ...bearer, "content-type": "application/json" },
        body: JSON.stringify({ nonce: "n1", key: "ed25519:abc", signature: "sig", code: "123456" }),
      },
    ]);
    expect(fake.out).toEqual(["linked ed25519:abc to your marketplace account"]);
    expect(fake.execs).toEqual([]);
  });

  it.each([
    [{ token: { code: 3 } }, "not signed in to the marketplace: run notcho login first"],
    [
      { token: { code: 1, stderr: "notcho: the marketplace token couldn't be read: locked\n" } },
      "the marketplace token couldn't be read: locked",
    ],
    [{ answers: [undefined] }, `couldn't reach ${API}`],
    [{ answers: [answer(401, { error: { code: "unauthorized", message: "sign in first" } })] }, "sign in first"],
    [{ answers: [answer(200, { account: "acc1" })] }, "HTTP 200"],
    [
      { sign: { code: 3, stderr: "notcho: no signing key: create one with notcho keys new, or set NOTCHO_SIGNING_KEY\n" } },
      "no signing key: create one with notcho keys new, or set NOTCHO_SIGNING_KEY",
    ],
    [{ answers: [answer(200, { account: "acc1", nonce: "n1" }), undefined] }, `couldn't reach ${API}`],
    [
      {
        answers: [
          answer(200, { account: "acc1", nonce: "n1" }),
          answer(409, { error: { code: "key_taken", message: "that key is linked to another account" } }),
        ],
      },
      "that key is linked to another account",
    ],
  ])("says why it couldn't link: %j", async (setup, reason) => {
    const fake = linking(setup);
    expect(await run(fake, ["link", "123456"])).toBe(EXIT.failure);
    expect(fake.err).toEqual([`notcho keys link: ${reason}`]);
    expect(fake.out).toEqual([]);
  });
});
