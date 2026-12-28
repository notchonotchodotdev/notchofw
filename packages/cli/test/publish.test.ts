import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { EXIT } from "../src/cli.ts";
import type { HttpResponse } from "../src/ports.ts";
import { publishCommand } from "../src/publish.ts";
import { fakePorts, type HttpCall, type Run } from "./fakes.ts";

const cwd = join("/", "Users", "me", "my plugin");
const NATIVE = join("/", "nm", "cli-darwin-arm64");
const NOTCHO = join(NATIVE, "bin", "notcho");
const API = "https://market.example";
const UA = "notcho/1.2.3 (darwin)";
const ID = "com.example.focus";
const PACKAGE = join(cwd, `${ID}-1.0.0.notchoplugin`);
const BYTES = new Uint8Array([0x50, 0x4b, 3, 4]);
const DMG = join(cwd, "dist", "Focus.dmg");

const json = (status: number, body: unknown): HttpResponse => ({ status, body: JSON.stringify(body) });
const MANIFEST = { schemaVersion: 1, id: ID, name: "Focus", description: "Stay on task.", version: "1.0.0" };
const PENDING = json(201, { version: "1.0.0", state: "pending" });
const signedIn = (call: Run) => (call.args[1] === "show" ? { stdout: "nmk_tok\n" } : {});

function world({
  installed = true,
  manifest = JSON.stringify(MANIFEST) as string | undefined,
  pkg = undefined as string | undefined,
  packed = true,
  files = {} as Record<string, string | Uint8Array>,
  answers = [] as (HttpResponse | undefined)[],
  run = signedIn as (call: Run) => { code?: number; stdout?: string; stderr?: string },
} = {}) {
  const queue = [...answers];
  return fakePorts({
    cwd,
    env: { NOTCHO_MARKET_URL: API },
    packages: { "@notcho/cli-darwin-arm64": NATIVE },
    files: {
      ...(installed && { [NOTCHO]: "" }),
      ...(manifest !== undefined && { [join(cwd, "notcho.json")]: manifest }),
      ...(pkg !== undefined && { [join(cwd, "package.json")]: pkg }),
      ...(packed && { [PACKAGE]: BYTES }),
      ...files,
    },
    run,
    request: () => queue.shift(),
  });
}

type World = ReturnType<typeof world>;

/** Runs `notcho publish`, firing each timer it waits on; returns its exit code and the waits, in ms. */
async function publish(fake: World, flags: string[] = [], operands: string[] = []) {
  const promise = publishCommand(fake.ports).run({ project: cwd, projects: [cwd], flags: new Set(flags), operands });
  let code: number | undefined;
  void promise.then((value) => (code = value));
  const waits: number[] = [];
  while (code === undefined) {
    await new Promise((resolve) => setImmediate(resolve));
    for (const timer of fake.timers) waits.push(timer.ms);
    fake.tick();
  }
  return { code, waits };
}

const auth = { "user-agent": UA, accept: "application/json", authorization: "Bearer nmk_tok" };
const upload = (call: HttpCall | undefined) => ({ url: call?.url, method: call?.method, type: call?.headers["content-type"] });

describe("notcho publish", () => {
  it("is described for --help", () => {
    const command = publishCommand(world().ports);
    expect(command.name).toBe("publish");
    expect(command.summary).toBe("upload <id>-<version>.notchoplugin, and app builds, to the marketplace for review");
    expect(command.anywhere).toBeUndefined();
    expect(command.flags).toEqual({
      "--listing": "first create the listing, or replace its metadata, from notcho.json and package.json's marketplace section",
      "--wait": "wait until review is over and show the version's final state",
    });
    expect(command.operands).toEqual({
      usage: "[<os>=<file>...]",
      summary: "app builds of this version to upload too, os being macos, windows or linux",
    });
  });

  it("uploads the packed package with the stored token and shows its state", async () => {
    const fake = world({ answers: [PENDING] });
    expect((await publish(fake)).code).toBe(EXIT.ok);
    expect(fake.runs).toEqual([{ command: NOTCHO, args: ["market-token", "show"], cwd }]);
    expect(fake.requests).toEqual([
      {
        url: `${API}/v1/listings/${ID}/versions`,
        method: "POST",
        headers: { ...auth, "content-type": "application/zip" },
        body: BYTES,
      },
    ]);
    expect(fake.out).toEqual([`uploaded ${ID} 1.0.0: pending`]);
    expect(fake.err).toEqual([]);
  });

  it("creates or updates the listing first with --listing, from notcho.json", async () => {
    const fake = world({ answers: [json(200, { id: ID }), PENDING] });
    expect((await publish(fake, ["--listing"])).code).toBe(EXIT.ok);
    const [listing, version] = fake.requests;
    expect(listing).toEqual({
      url: `${API}/v1/listings/${ID}`,
      method: "PUT",
      headers: { ...auth, "content-type": "application/json" },
      body: JSON.stringify({ kind: "plugin", name: "Focus", summary: "Stay on task." }),
    });
    expect(upload(version)).toEqual({ url: `${API}/v1/listings/${ID}/versions`, method: "POST", type: "application/zip" });
    expect(fake.out).toEqual([`saved the listing ${ID}`, `uploaded ${ID} 1.0.0: pending`]);
  });

  it("takes the listing's other fields, and overrides, from package.json's marketplace section", async () => {
    const marketplace = { kind: "both", summary: "Focus timer.", categories: ["productivity"], homepage: "https://example.com" };
    const fake = world({ pkg: JSON.stringify({ name: "focus", marketplace }), answers: [json(200, {}), PENDING] });
    expect((await publish(fake, ["--listing"])).code).toBe(EXIT.ok);
    expect(JSON.parse(fake.requests[0]?.body as string)).toEqual({ ...marketplace, name: "Focus" });
  });

  it.each([
    [
      "no description and no marketplace.summary",
      { ...MANIFEST, description: undefined },
      undefined,
      "the listing needs a summary: a description in notcho.json, or marketplace.summary in package.json",
    ],
    ["a marketplace list", MANIFEST, JSON.stringify({ marketplace: ["x"] }), "package.json's marketplace must be an object"],
    ["a marketplace string", MANIFEST, JSON.stringify({ marketplace: "x" }), "package.json's marketplace must be an object"],
  ])("fails with --listing and %s, asking nothing", async (_, manifest, pkg, reason) => {
    const fake = world({ manifest: JSON.stringify(manifest), pkg });
    expect((await publish(fake, ["--listing"])).code).toBe(EXIT.failure);
    expect(fake.requests).toEqual([]);
    expect(fake.err).toEqual([`notcho publish: ${reason}`]);
  });

  it.each([
    [
      json(409, { error: { code: "id_taken", message: "another account's listing has that plugin id" } }),
      "another account's listing has that plugin id (id_taken)",
    ],
    [undefined, `couldn't reach ${API}`],
  ])("stops before uploading when the listing is answered %j", async (answer, reason) => {
    const fake = world({ answers: [answer] });
    expect((await publish(fake, ["--listing"])).code).toBe(EXIT.failure);
    expect(fake.requests).toHaveLength(1);
    expect(fake.err).toEqual([`notcho publish: ${reason}`]);
  });

  it.each([
    ["id_reserved", 403, "ids under example.com belong to the account that verified it", ""],
    ["invalid_package", 400, "the package was refused: no manifest", ""],
    ["unsigned", 400, "sign the package first (notcho keys, then notcho pack)", ""],
    ["key_not_linked", 403, "the package's signing key isn't linked to this account (notcho keys link)", ""],
    ["version_not_newer", 409, "the listing has this version or a later one; raise the version", ""],
    ["too_large", 413, "the upload is over 20971520 bytes", ""],
    ["rate_limited", 429, "too many requests; wait and try again", ""],
    ["unauthorized", 401, "sign in first", ": run notcho login"],
    ["not_found", 404, "not found", `: create the listing with notcho publish --listing`],
  ])("shows the marketplace's %s refusal", async (code, status, message, hint) => {
    const fake = world({ answers: [json(status, { error: { code, message } })] });
    expect((await publish(fake)).code).toBe(EXIT.failure);
    expect(fake.err).toEqual([`notcho publish: ${message} (${code})${hint}`]);
  });

  it.each([
    [undefined, `couldn't reach ${API}`],
    [{ status: 502, body: "<html>" }, "HTTP 502"],
    [json(201, { version: "1.0.0" }), "HTTP 201"],
    [json(300, { state: "pending" }), "HTTP 300"],
    [json(400, { state: "pending", error: { code: "x" } }), "HTTP 400"],
    [json(400, { error: { message: "no code" } }), "no code"],
    [json(200, ["pending"]), "HTTP 200"],
  ])("fails when the upload is answered %j", async (answer, reason) => {
    const fake = world({ answers: [answer] });
    expect((await publish(fake)).code).toBe(EXIT.failure);
    expect(fake.err).toEqual([`notcho publish: ${reason}`]);
  });

  it("uploads each app build after the package, named by its file", async () => {
    const exe = join(cwd, "dist", "Focus-windows.zip");
    const fake = world({
      files: { [DMG]: new Uint8Array([1]), [exe]: new Uint8Array([2]) },
      answers: [PENDING, json(201, { os: "macos", file: "Focus.dmg", state: "pending" }), json(201, { os: "windows", state: "pending" })],
    });
    const { code } = await publish(fake, [], ["macos=dist/Focus.dmg", `windows=${exe}`]);
    expect(code).toBe(EXIT.ok);
    const [, mac, windows] = fake.requests;
    expect(mac).toEqual({
      url: `${API}/v1/listings/${ID}/versions/1.0.0/builds/macos?file=Focus.dmg`,
      method: "PUT",
      headers: { ...auth, "content-type": "application/octet-stream" },
      body: new Uint8Array([1]),
    });
    expect(upload(windows)).toEqual({
      url: `${API}/v1/listings/${ID}/versions/1.0.0/builds/windows?file=Focus-windows.zip`,
      method: "PUT",
      type: "application/octet-stream",
    });
    expect(fake.out).toEqual([
      `uploaded ${ID} 1.0.0: pending`,
      "uploading the macos build Focus.dmg (0.0 MB)…",
      "uploaded the macos build Focus.dmg: pending",
      "uploading the windows build Focus-windows.zip (0.0 MB)…",
      "uploaded the windows build Focus-windows.zip: pending",
    ]);
  });

  it("says how big a build is before it uploads it", async () => {
    const fake = world({
      files: { [DMG]: new Uint8Array(1.5 * 1024 * 1024) },
      answers: [PENDING, json(201, { state: "pending" })],
    });
    expect((await publish(fake, [], ["macos=dist/Focus.dmg"])).code).toBe(EXIT.ok);
    expect(fake.out[1]).toBe("uploading the macos build Focus.dmg (1.5 MB)…");
  });

  it("names a build file safely in the query", async () => {
    const odd = join(cwd, "a&b c.zip");
    const fake = world({
      files: { [odd]: new Uint8Array([1]) },
      answers: [PENDING, json(400, { error: { code: "invalid_input", message: "file: bad" } })],
    });
    expect((await publish(fake, [], [`linux=${odd}`])).code).toBe(EXIT.failure);
    expect(fake.requests[1]?.url).toBe(`${API}/v1/listings/${ID}/versions/1.0.0/builds/linux?file=a%26b%20c.zip`);
    expect(fake.err).toEqual(["notcho publish: file: bad (invalid_input)"]);
  });

  it.each([
    ["macos", 'expected <os>=<file> with os macos, windows or linux, not "macos"'],
    ["ios=a.ipa", 'expected <os>=<file> with os macos, windows or linux, not "ios=a.ipa"'],
    ["macos=", 'expected <os>=<file> with os macos, windows or linux, not "macos="'],
  ])("refuses the build %s as a usage error", async (operand, message) => {
    const fake = world();
    expect((await publish(fake, [], [operand])).code).toBe(EXIT.usage);
    expect(fake.err).toEqual([`notcho publish: ${message}`, "Run notcho publish --help for its usage."]);
    expect(fake.runs).toEqual([]);
  });

  it("fails on a missing build file before asking anything", async () => {
    const fake = world();
    expect((await publish(fake, [], ["macos=dist/Focus.dmg"])).code).toBe(EXIT.failure);
    expect(fake.err).toEqual([`notcho publish: ${DMG} doesn't exist`]);
    expect(fake.requests).toEqual([]);
  });

  it("fails when the package isn't packed yet", async () => {
    const fake = world({ packed: false });
    expect((await publish(fake)).code).toBe(EXIT.failure);
    expect(fake.err).toEqual([`notcho publish: ${PACKAGE} doesn't exist: run notcho pack --sign first`]);
    expect(fake.requests).toEqual([]);
  });

  it.each([
    ["isn't JSON", "{"],
    ["has no id", JSON.stringify({ ...MANIFEST, id: 1 })],
    ["has no version", JSON.stringify({ ...MANIFEST, version: undefined })],
  ])("fails when notcho.json %s", async (_, manifest) => {
    const fake = world({ manifest });
    expect((await publish(fake)).code).toBe(EXIT.failure);
    expect(fake.err).toEqual(["notcho publish: notcho.json needs an id and a version: run notcho validate"]);
  });

  it.each([
    [{ code: 3 }, "not signed in to the marketplace: run notcho login first"],
    [{ code: 1, stderr: "notcho: locked\n" }, "locked"],
  ])("fails without a token (%j)", async (shown, reason) => {
    const fake = world({ run: () => shown });
    expect((await publish(fake)).code).toBe(EXIT.failure);
    expect(fake.err).toEqual([`notcho publish: ${reason}`]);
    expect(fake.requests).toEqual([]);
  });

  it("says why when there is no native notcho", async () => {
    const fake = world({ installed: false });
    expect((await publish(fake)).code).toBe(EXIT.failure);
    expect(fake.err).toHaveLength(1);
    expect(fake.requests).toEqual([]);
  });

  describe("--wait", () => {
    const version = `${API}/v1/listings/${ID}/versions/1.0.0`;

    it("polls the version every 30 seconds until it leaves review", async () => {
      const fake = world({
        answers: [PENDING, json(200, { state: "pending" }), json(200, { state: "published" })],
      });
      const { code, waits } = await publish(fake, ["--wait"]);
      expect(code).toBe(EXIT.ok);
      expect(waits).toEqual([30_000, 30_000]);
      expect(fake.requests.slice(1)).toEqual([
        { url: version, method: "GET", headers: auth },
        { url: version, method: "GET", headers: auth },
      ]);
      expect(fake.out).toEqual([`uploaded ${ID} 1.0.0: pending`, "Waiting for review (Ctrl-C to stop)…", `${ID} 1.0.0: published`]);
    });

    it("fails when review ends in another state", async () => {
      const fake = world({ answers: [PENDING, json(200, { state: "rejected" })] });
      expect((await publish(fake, ["--wait"])).code).toBe(EXIT.failure);
      expect(fake.out.at(-1)).toBe(`${ID} 1.0.0: rejected`);
    });

    it("doesn't wait for a version already out of review", async () => {
      const fake = world({ answers: [json(201, { state: "published" })] });
      const { code, waits } = await publish(fake, ["--wait"]);
      expect(code).toBe(EXIT.ok);
      expect(waits).toEqual([]);
      expect(fake.requests).toHaveLength(1);
      expect(fake.out).toEqual([`uploaded ${ID} 1.0.0: published`]);
    });

    it("waits after the builds are uploaded", async () => {
      const fake = world({
        files: { [DMG]: new Uint8Array([1]) },
        answers: [PENDING, json(201, { state: "pending" }), json(200, { state: "published" })],
      });
      expect((await publish(fake, ["--wait"], ["macos=dist/Focus.dmg"])).code).toBe(EXIT.ok);
      expect(fake.requests.map((call) => call.method)).toEqual(["POST", "PUT", "GET"]);
    });

    it("stops when a poll fails", async () => {
      const fake = world({
        answers: [PENDING, json(429, { error: { code: "rate_limited", message: "too many requests; wait and try again" } })],
      });
      expect((await publish(fake, ["--wait"])).code).toBe(EXIT.failure);
      expect(fake.err).toEqual(["notcho publish: too many requests; wait and try again (rate_limited)"]);
    });

    it("stops on Ctrl-C, leaving the upload in review", async () => {
      const fake = world({ answers: [PENDING] });
      const running = publishCommand(fake.ports).run({ project: cwd, projects: [cwd], flags: new Set(["--wait"]), operands: [] });
      while (fake.timers.size === 0) await new Promise((resolve) => setImmediate(resolve));
      fake.interrupt();
      expect(await running).toBe(EXIT.failure);
      expect(fake.timers.size).toBe(0);
      expect(fake.requests).toHaveLength(1);
      expect(fake.err).toEqual([`notcho publish: stopped waiting; ${ID} 1.0.0 is still in review`]);
    });
  });
});
