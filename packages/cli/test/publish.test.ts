import { createHash } from "node:crypto";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { EXIT } from "../src/cli.ts";
import type { HttpResponse } from "../src/ports.ts";
import { publishCommand } from "../src/publish.ts";
import { fakePorts, type HttpCall, type Run, TEMP } from "./fakes.ts";

const cwd = join("/", "Users", "me", "my plugin");
const NATIVE = join("/", "nm", "cli-darwin-arm64");
const NOTCHO = join(NATIVE, "bin", "notcho");
const API = "https://market.example";
const UA = "notcho/1.2.3 (macos)";
const ID = "com.example.focus";
const PACKAGE = join(cwd, `${ID}-1.0.0.notchoplugin`);
const BYTES = new Uint8Array([0x50, 0x4b, 3, 4]);
const DMG = join(cwd, "dist", "Focus.dmg");

const json = (status: number, body: unknown): HttpResponse => ({ status, body: JSON.stringify(body) });
const MANIFEST = { schemaVersion: 1, id: ID, name: "Focus", description: "Stay on task.", version: "1.0.0" };
const PENDING = json(201, { version: "1.0.0", state: "pending" });
/** The marketplace has no such version yet. */
const NOT_FOUND = json(404, { error: { code: "not_found", message: "not found" } });
const signedIn = (call: Run) => (call.args[1] === "show" ? { stdout: "nmk_tok\n" } : {});

function world({
  installed = true,
  manifest = JSON.stringify(MANIFEST) as string | undefined,
  pkg = undefined as string | undefined,
  packed = true,
  files = {} as Record<string, string | Uint8Array>,
  answers = [] as (HttpResponse | undefined)[],
  run = signedIn as (call: Run) => { code?: number; stdout?: string; stderr?: string },
  download = undefined as ((url: string) => { status: number; bytes: Uint8Array } | undefined) | undefined,
} = {}) {
  const queue = [...answers];
  return fakePorts({
    ...(download && { download }),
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

const HEX = "ab".repeat(32);
const URL = `https://cdn.example/p/${ID}/1.0.0/${HEX}.notchoplugin`;
const SIGNED = new Uint8Array([0x50, 0x4b, 3, 4, 9]);
const SHA = `sha256:${createHash("sha256").update(SIGNED).digest("hex")}`;
const PUBLISHED = json(200, { state: "published", url: URL, sha256: SHA, size: SIGNED.length });
const DIR = join(TEMP, "notcho-publish-1");
const FEED = join(DIR, "feed.json");
const FEED_BYTES = new TextEncoder().encode('{"v":1}');
const NO_CONTENT: HttpResponse = { status: 204, body: "" };
const feedPath = `${API}/v1/listings/${ID}/feed`;

/** A world whose review publishes the version, and whose native `feed` writes the feed unless `refuse` says why not. */
function published({
  answers = [PENDING, PUBLISHED, NO_CONTENT],
  bytes = SIGNED,
  refuse = undefined as string | undefined,
  status = 200,
} = {}) {
  const fake: World = world({
    answers,
    download: () => ({ status, bytes }),
    run: (call) => {
      if (call.args[0] !== "feed") return signedIn(call);
      if (refuse !== undefined) return { code: 1, stderr: refuse };
      // As the native notcho, which reads the package it signs a feed for.
      if (fake.files.get(call.args[3] as string) !== bytes) return { code: 1, stderr: "notcho: no package to sign\n" };
      fake.files.set(FEED, FEED_BYTES);
      return { stdout: "wrote it\n" };
    },
  });
  return fake;
}

describe("notcho publish", () => {
  it("is described for --help", () => {
    const command = publishCommand(world().ports);
    expect(command.name).toBe("publish");
    expect(command.summary).toBe("upload <id>-<version>.notchoplugin, and app builds, to the marketplace for review");
    expect(command.anywhere).toBeUndefined();
    expect(command.flags).toEqual({
      "--listing": "first create the listing, or replace its metadata, from notcho.json and package.json's marketplace section",
      "--wait":
        "wait until review of the version and its builds is over and show their final states; once the version is published, re-sign your update feed for the countersigned package and upload it",
      "--feed":
        "upload nothing: re-sign the update feed for this version's countersigned package, or for the published version given after it (e.g. --feed 1.2.0, to drop a pulled version), and upload it (a feed expires after 30 days)",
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
    expect(fake.downloads).toEqual([]);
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
      answers: [
        NOT_FOUND,
        PENDING,
        json(201, { os: "macos", file: "Focus.dmg", state: "pending" }),
        json(201, { os: "windows", state: "pending" }),
      ],
    });
    const { code } = await publish(fake, [], ["macos=dist/Focus.dmg", `windows=${exe}`]);
    expect(code).toBe(EXIT.ok);
    const [asked, , mac, windows] = fake.requests;
    // First whether the version is uploaded already: it isn't, so the package goes up first.
    expect(asked).toEqual({ url: `${API}/v1/listings/${ID}/versions/1.0.0`, method: "GET", headers: auth });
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

  it("uploads only the builds of a version already on the marketplace, e.g. once it is published", async () => {
    const fake = world({
      files: { [DMG]: new Uint8Array([1]) },
      answers: [json(200, { state: "published" }), json(201, { state: "pending" })],
    });
    expect((await publish(fake, [], ["macos=dist/Focus.dmg"])).code).toBe(EXIT.ok);
    expect(fake.requests.map((call) => [call.method, call.url])).toEqual([
      ["GET", `${API}/v1/listings/${ID}/versions/1.0.0`],
      ["PUT", `${API}/v1/listings/${ID}/versions/1.0.0/builds/macos?file=Focus.dmg`],
    ]);
    expect(fake.out).toEqual([
      `${ID} 1.0.0 is uploaded already (published): uploading its builds only`,
      "uploading the macos build Focus.dmg (0.0 MB)…",
      "uploaded the macos build Focus.dmg: pending",
    ]);
  });

  it("fails when it can't ask whether the version is uploaded", async () => {
    for (const [answer, reason] of [
      [json(500, { error: { code: "internal", message: "something went wrong" } }), "something went wrong (internal)"],
      [undefined, `couldn't reach ${API}`],
    ] as const) {
      const fake = world({ files: { [DMG]: new Uint8Array([1]) }, answers: [answer] });
      expect((await publish(fake, [], ["macos=dist/Focus.dmg"])).code).toBe(EXIT.failure);
      expect(fake.err).toEqual([`notcho publish: ${reason}`]);
      expect(fake.requests).toHaveLength(1);
    }
  });

  it("says how big a build is before it uploads it", async () => {
    const fake = world({
      files: { [DMG]: new Uint8Array(1.5 * 1024 * 1024) },
      answers: [NOT_FOUND, PENDING, json(201, { state: "pending" })],
    });
    expect((await publish(fake, [], ["macos=dist/Focus.dmg"])).code).toBe(EXIT.ok);
    expect(fake.out[1]).toBe("uploading the macos build Focus.dmg (1.5 MB)…");
  });

  it("names a build file safely in the query", async () => {
    const odd = join(cwd, "a&b c.zip");
    const fake = world({
      files: { [odd]: new Uint8Array([1]) },
      answers: [NOT_FOUND, PENDING, json(400, { error: { code: "invalid_input", message: "file: bad" } })],
    });
    expect((await publish(fake, [], [`linux=${odd}`])).code).toBe(EXIT.failure);
    expect(fake.requests[2]?.url).toBe(`${API}/v1/listings/${ID}/versions/1.0.0/builds/linux?file=a%26b%20c.zip`);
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
      const fake = published({ answers: [PENDING, json(200, { state: "pending" }), PUBLISHED, NO_CONTENT] });
      const { code, waits } = await publish(fake, ["--wait"]);
      expect(code).toBe(EXIT.ok);
      expect(waits).toEqual([30_000, 30_000]);
      expect(fake.requests.slice(1, 3)).toEqual([
        { url: version, method: "GET", headers: auth },
        { url: version, method: "GET", headers: auth },
      ]);
      expect(fake.out.slice(0, 3)).toEqual([
        `uploaded ${ID} 1.0.0: pending`,
        "Waiting for review (Ctrl-C to stop)…",
        `${ID} 1.0.0: published`,
      ]);
    });

    it("keeps waiting through human review, printing each state it reaches", async () => {
      const answers = [PENDING, json(200, { state: "in_review" }), json(200, { state: "in_review" }), json(200, { state: "approved" })];
      const fake = published({ answers: [...answers, PUBLISHED, NO_CONTENT] });
      const { code, waits } = await publish(fake, ["--wait"]);
      expect(code).toBe(EXIT.ok);
      expect(waits).toEqual([30_000, 30_000, 30_000, 30_000]);
      expect(fake.out.slice(0, 5)).toEqual([
        `uploaded ${ID} 1.0.0: pending`,
        "Waiting for review (Ctrl-C to stop)…",
        `${ID} 1.0.0: in_review`,
        `${ID} 1.0.0: approved`,
        `${ID} 1.0.0: published`,
      ]);
    });

    it("waits for a version the upload left in review", async () => {
      const fake = published({ answers: [json(201, { state: "in_review" }), PUBLISHED, NO_CONTENT] });
      const { code, waits } = await publish(fake, ["--wait"]);
      expect(code).toBe(EXIT.ok);
      expect(waits).toEqual([30_000]);
      expect(fake.out[1]).toBe("Waiting for review (Ctrl-C to stop)…");
    });

    it("fails when review ends in another state", async () => {
      const fake = world({ answers: [PENDING, json(200, { state: "rejected" })] });
      expect((await publish(fake, ["--wait"])).code).toBe(EXIT.failure);
      expect(fake.out.at(-1)).toBe(`${ID} 1.0.0: rejected`);
    });

    it("doesn't wait for a version already out of review", async () => {
      const fake = published({ answers: [json(201, { state: "published", url: URL, sha256: SHA }), NO_CONTENT] });
      const { code, waits } = await publish(fake, ["--wait"]);
      expect(code).toBe(EXIT.ok);
      expect(waits).toEqual([]);
      expect(fake.requests.map((call) => call.method)).toEqual(["POST", "PUT"]);
      expect(fake.out[0]).toBe(`uploaded ${ID} 1.0.0: published`);
      expect(fake.out).not.toContain("Waiting for review (Ctrl-C to stop)…");
    });

    it("waits after the builds are uploaded", async () => {
      const built = json(200, { state: "published", url: URL, sha256: SHA, builds: [{ os: "macos", state: "published" }] });
      const fake = published({ answers: [NOT_FOUND, PENDING, json(201, { state: "pending" }), built, NO_CONTENT] });
      fake.files.set(DMG, new Uint8Array([1]));
      expect((await publish(fake, ["--wait"], ["macos=dist/Focus.dmg"])).code).toBe(EXIT.ok);
      expect(fake.requests.map((call) => call.method)).toEqual(["GET", "POST", "PUT", "GET", "PUT"]);
    });

    describe("with builds", () => {
      const withBuilds = (state: string, builds: unknown[]) => json(200, { state, url: URL, sha256: SHA, builds });
      /** Builds uploaded for a version published already, then `polls`. */
      function uploadedBuilds(polls: HttpResponse[], built = "pending") {
        const fake = published({ answers: [PUBLISHED, json(201, { state: built }), ...polls, NO_CONTENT] });
        fake.files.set(DMG, new Uint8Array([1]));
        return fake;
      }

      it("waits until each build uploaded leaves review, printing each state it reaches", async () => {
        const fake = uploadedBuilds([
          withBuilds("published", [{ os: "macos", state: "in_review" }]),
          // Another system's build, and a version view without builds, change nothing.
          withBuilds("published", [
            { os: "windows", state: "rejected" },
            { os: "macos", state: "approved" },
          ]),
          json(200, { state: "published", url: URL, sha256: SHA }),
          // A state it reached already isn't printed again.
          withBuilds("published", [{ os: "macos", state: "approved" }]),
          withBuilds("published", [{ os: "macos", state: "published" }]),
        ]);
        const { code, waits } = await publish(fake, ["--wait"], ["macos=dist/Focus.dmg"]);
        expect(code).toBe(EXIT.ok);
        expect(waits).toEqual([30_000, 30_000, 30_000, 30_000, 30_000]);
        expect(fake.out.slice(3, 7)).toEqual([
          "Waiting for review (Ctrl-C to stop)…",
          "the macos build Focus.dmg: in_review",
          "the macos build Focus.dmg: approved",
          "the macos build Focus.dmg: published",
        ]);
        // The version was published already: its feed is re-signed as before.
        expect(fake.requests.at(-1)?.url).toBe(feedPath);
        expect(fake.err).toEqual([]);
      });

      it("fails when review rejects a build, once the version's feed is uploaded", async () => {
        const fake = uploadedBuilds([withBuilds("published", [{ os: "macos", state: "rejected" }])]);
        expect((await publish(fake, ["--wait"], ["macos=dist/Focus.dmg"])).code).toBe(EXIT.failure);
        expect(fake.out.at(-1)).toBe(`uploaded the update feed of ${ID} 1.0.0, re-signed for the countersigned package`);
        expect(fake.err).toEqual(["notcho publish: the macos build Focus.dmg is rejected"]);
      });

      it("says why the feed failed before a rejected build", async () => {
        const fake = published({
          answers: [PUBLISHED, json(201, { state: "pending" }), withBuilds("published", [{ os: "macos", state: "rejected" }])],
          refuse: "notcho: no signing key\n",
        });
        fake.files.set(DMG, new Uint8Array([1]));
        expect((await publish(fake, ["--wait"], ["macos=dist/Focus.dmg"])).code).toBe(EXIT.failure);
        expect(fake.err).toEqual(["notcho publish: no signing key"]);
      });

      it("doesn't wait for a build already out of review", async () => {
        const fake = uploadedBuilds([], "rejected");
        const { code, waits } = await publish(fake, ["--wait"], ["macos=dist/Focus.dmg"]);
        expect(code).toBe(EXIT.failure);
        expect(waits).toEqual([]);
        expect(fake.err).toEqual(["notcho publish: the macos build Focus.dmg is rejected"]);
      });

      it("fails without the feed when the version isn't published", async () => {
        const fake = world({
          files: { [DMG]: new Uint8Array([1]) },
          answers: [NOT_FOUND, PENDING, json(201, { state: "pending" }), withBuilds("rejected", [{ os: "macos", state: "pending" }])],
        });
        expect((await publish(fake, ["--wait"], ["macos=dist/Focus.dmg"])).code).toBe(EXIT.failure);
        expect(fake.downloads).toEqual([]);
      });

      it("stops on Ctrl-C while a build is in review", async () => {
        const fake = uploadedBuilds([]);
        const running = publishCommand(fake.ports).run({
          project: cwd,
          projects: [cwd],
          flags: new Set(["--wait"]),
          operands: ["macos=dist/Focus.dmg"],
        });
        while (fake.timers.size === 0) await new Promise((resolve) => setImmediate(resolve));
        fake.interrupt();
        expect(await running).toBe(3);
        expect(fake.err).toEqual([`notcho publish: stopped waiting; ${ID} 1.0.0 or its builds are still in review`]);
      });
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
      expect(await running).toBe(3);
      expect(fake.timers.size).toBe(0);
      expect(fake.requests).toHaveLength(1);
      expect(fake.err).toEqual([`notcho publish: stopped waiting; ${ID} 1.0.0 or its builds are still in review`]);
    });
  });

  describe("--feed", () => {
    const version = `${API}/v1/listings/${ID}/versions/1.0.0`;

    it("re-signs and uploads the feed of the published version, uploading nothing else", async () => {
      const fake = published({ answers: [PUBLISHED, NO_CONTENT] });
      fake.files.delete(PACKAGE);
      expect((await publish(fake, ["--feed"])).code).toBe(EXIT.ok);
      expect(fake.requests.map((call) => [call.method, call.url])).toEqual([
        ["GET", version],
        ["PUT", feedPath],
      ]);
      expect(fake.requests[0]?.headers).toEqual(auth);
      expect(fake.downloads).toEqual([URL]);
      expect(fake.out).toEqual([
        `saved the countersigned package as ${ID}-1.0.0.notchoplugin: build your app with it`,
        `uploaded the update feed of ${ID} 1.0.0, re-signed for the countersigned package`,
      ]);
      expect(fake.err).toEqual([]);
    });

    it("fails when the version isn't published, or the marketplace refuses", async () => {
      const waiting = published({ answers: [json(200, { state: "in_review" })] });
      expect((await publish(waiting, ["--feed"])).code).toBe(EXIT.failure);
      expect(waiting.err).toEqual([`notcho publish: ${ID} 1.0.0 is in_review, not published: there is no countersigned package to list`]);
      const unknown = published({ answers: [json(404, { error: { code: "not_found", message: "no such listing" } })] });
      expect((await publish(unknown, ["--feed"])).code).toBe(EXIT.failure);
      expect(unknown.err).toEqual(["notcho publish: no such listing (not_found): create the listing with notcho publish --listing"]);
      const offline = published({ answers: [] });
      expect((await publish(offline, ["--feed"])).code).toBe(EXIT.failure);
      expect(offline.err).toEqual([`notcho publish: couldn't reach ${API}`]);
      for (const fake of [waiting, unknown, offline]) expect(fake.downloads).toEqual([]);
    });

    it("re-signs the feed for the published version given after it, e.g. to drop a pulled one", async () => {
      const older = `https://cdn.example/p/${ID}/0.9.0/${HEX}.notchoplugin`;
      const fake = published({ answers: [json(200, { state: "published", url: older, sha256: SHA }), NO_CONTENT] });
      expect((await publish(fake, ["--feed"], ["0.9.0"])).code).toBe(EXIT.ok);
      expect(fake.requests.map((call) => [call.method, call.url])).toEqual([
        ["GET", `${API}/v1/listings/${ID}/versions/0.9.0`],
        ["PUT", feedPath],
      ]);
      expect(fake.runs.at(-1)?.args).toEqual(["feed", FEED, `https://cdn.example/p/${ID}/0.9.0/`, join(DIR, `${HEX}.notchoplugin`)]);
      expect(fake.out).toEqual([
        `saved the countersigned package as ${ID}-0.9.0.notchoplugin: build your app with it`,
        `uploaded the update feed of ${ID} 0.9.0, re-signed for the countersigned package`,
      ]);
      expect(fake.files.get(join(cwd, `${ID}-0.9.0.notchoplugin`))).toEqual(SIGNED);
    });

    it("says how to drop a pulled version from the feed", async () => {
      const fake = published({ answers: [json(200, { state: "pulled" })] });
      expect((await publish(fake, ["--feed"])).code).toBe(EXIT.failure);
      expect(fake.err).toEqual([
        `notcho publish: ${ID} 1.0.0 was pulled: hosts get no update feed while yours lists it; sign one for a published version with notcho publish --feed <version>`,
      ]);
      expect(fake.downloads).toEqual([]);
    });

    it("fails like --wait's feed when re-signing fails", async () => {
      const fake = published({ answers: [PUBLISHED], status: 404 });
      expect((await publish(fake, ["--feed"])).code).toBe(EXIT.failure);
      expect(fake.err).toEqual([`notcho publish: ${URL} answered HTTP 404`]);
    });

    it("needs a stored token", async () => {
      const fake = world({ run: () => ({ code: 3 }) });
      expect((await publish(fake, ["--feed"])).code).toBe(EXIT.failure);
      expect(fake.err).toEqual(["notcho publish: not signed in to the marketplace: run notcho login first"]);
      expect(fake.requests).toEqual([]);
    });

    it("takes no builds, --listing or --wait", async () => {
      for (const [flags, operands] of [
        [["--feed"], ["macos=dist/Focus.dmg"]],
        [["--feed"], ["1.0.0", "0.9.0"]],
        [["--feed"], [".."]],
        [["--feed"], ["v1.0.0"]],
        [["--feed", "--listing"], []],
        [["--feed", "--wait"], []],
      ] as [string[], string[]][]) {
        const fake = world();
        expect((await publish(fake, flags, operands)).code).toBe(EXIT.usage);
        expect(fake.err).toEqual([
          "notcho publish: --feed only re-signs the feed, of this version or the one given after it (e.g. 1.2.0): it takes no builds, --listing or --wait",
          "Run notcho publish --help for its usage.",
        ]);
        expect(fake.requests).toEqual([]);
      }
    });
  });

  describe("--wait's update feed (ADR 0032 §4 step 5)", () => {
    it("downloads the countersigned package, re-signs the feed for it and uploads it", async () => {
      const fake = published();
      expect((await publish(fake, ["--wait"])).code).toBe(EXIT.ok);
      expect(fake.downloads).toEqual([URL]);
      expect(fake.runs.at(-1)).toEqual({
        command: NOTCHO,
        args: ["feed", FEED, `https://cdn.example/p/${ID}/1.0.0/`, join(DIR, `${HEX}.notchoplugin`)],
        cwd,
      });
      expect(fake.requests.at(-1)).toEqual({
        url: feedPath,
        method: "PUT",
        headers: { ...auth, "content-type": "application/json" },
        body: FEED_BYTES,
      });
      expect(fake.out.slice(-2)).toEqual([
        `saved the countersigned package as ${ID}-1.0.0.notchoplugin: build your app with it`,
        `uploaded the update feed of ${ID} 1.0.0, re-signed for the countersigned package`,
      ]);
      // In place of the package as uploaded, so notcho build --app bundles the countersigned one.
      expect(fake.files.get(PACKAGE)).toEqual(SIGNED);
      expect(fake.err).toEqual([]);
      expect(fake.removed).toEqual([DIR]);
    });

    it("leaves the feed alone without --wait, or when review didn't publish the version", async () => {
      const unwaited = published({ answers: [json(201, { state: "published", url: URL, sha256: SHA })] });
      expect((await publish(unwaited)).code).toBe(EXIT.ok);
      const rejected = published({ answers: [PENDING, json(200, { state: "rejected" })] });
      expect((await publish(rejected, ["--wait"])).code).toBe(EXIT.failure);
      for (const fake of [unwaited, rejected]) {
        expect(fake.downloads).toEqual([]);
        expect(fake.runs).toHaveLength(1);
        expect(fake.temps).toEqual([]);
      }
      expect(rejected.err).toEqual([]);
    });

    it("fails when the published version has no download URL, or one with no file name", async () => {
      for (const url of [undefined, 7, "https://cdn.example/p/", "https://cdn.example/p/..", "https://cdn.example/p/a\\..\\b", [URL]]) {
        const fake = published({ answers: [PENDING, json(200, { state: "published", url, sha256: SHA })] });
        expect((await publish(fake, ["--wait"])).code).toBe(EXIT.failure);
        expect(fake.err).toEqual([`notcho publish: the marketplace gave no package URL for ${ID} 1.0.0`]);
        expect(fake.downloads).toEqual([]);
      }
    });

    it("fails when the download fails", async () => {
      const offline = world({ answers: [PENDING, PUBLISHED] });
      expect((await publish(offline, ["--wait"])).code).toBe(EXIT.failure);
      expect(offline.err).toEqual([`notcho publish: couldn't download ${URL}`]);
      const missing = published({ status: 404 });
      expect((await publish(missing, ["--wait"])).code).toBe(EXIT.failure);
      expect(missing.err).toEqual([`notcho publish: ${URL} answered HTTP 404`]);
      for (const fake of [offline, missing]) {
        expect(fake.runs).toHaveLength(1);
        expect(fake.requests).toHaveLength(2);
      }
    });

    it("refuses a download that isn't the package the marketplace published", async () => {
      const tampered = SIGNED.map((byte, at) => (at === 4 ? byte ^ 1 : byte));
      for (const answer of [PUBLISHED, json(200, { state: "published", url: URL })]) {
        const fake = published({ answers: [PENDING, answer], bytes: tampered });
        expect((await publish(fake, ["--wait"])).code).toBe(EXIT.failure);
        expect(fake.err).toEqual([`notcho publish: ${URL} isn't the package the marketplace published: its SHA-256 differs`]);
        expect(fake.runs).toHaveLength(1);
        expect(fake.temps).toEqual([]);
      }
    });

    it("fails, uploading nothing, when the native notcho won't sign a feed for the package", async () => {
      const fake = published({ refuse: "notcho: the package isn't signed by your key (ab:cd): pack it with the key first\n" });
      expect((await publish(fake, ["--wait"])).code).toBe(EXIT.failure);
      expect(fake.err).toEqual(["notcho publish: the package isn't signed by your key (ab:cd): pack it with the key first"]);
      expect(fake.requests).toHaveLength(2);
      expect(fake.removed).toEqual([DIR]);
      expect(fake.files.get(PACKAGE)).toEqual(BYTES);
      const silent = published({ refuse: "" });
      expect((await publish(silent, ["--wait"])).code).toBe(EXIT.failure);
      expect(silent.err).toEqual([`notcho publish: the update feed of ${ID} 1.0.0 couldn't be signed`]);
    });

    it("fails when the marketplace refuses the feed, or can't be reached", async () => {
      const refused = published({
        answers: [PENDING, PUBLISHED, json(422, { error: { code: "invalid_feed", message: "the feed isn't signed by a linked key" } })],
      });
      expect((await publish(refused, ["--wait"])).code).toBe(EXIT.failure);
      expect(refused.err).toEqual(["notcho publish: the feed isn't signed by a linked key (invalid_feed)"]);
      expect(refused.removed).toEqual([DIR]);
      const offline = published({ answers: [PENDING, PUBLISHED] });
      expect((await publish(offline, ["--wait"])).code).toBe(EXIT.failure);
      expect(offline.err).toEqual([`notcho publish: couldn't reach ${API}`]);
    });
  });
});
