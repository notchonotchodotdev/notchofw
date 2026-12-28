import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { EXIT } from "../src/cli.ts";
import { loginCommand, logoutCommand, MARKET_URL, marketUrl, opener, osName } from "../src/market.ts";
import type { HttpResponse } from "../src/ports.ts";
import { fakePorts, type HttpCall, type Run } from "./fakes.ts";

const cwd = join("/", "Users", "me", "my plugin");
const NATIVE = join("/", "nm", "cli-darwin-arm64");
const NOTCHO = join(NATIVE, "bin", "notcho");
const API = "https://market.example";
const UA = "notcho/1.2.3 (macos)";

const json = (status: number, body: unknown): HttpResponse => ({ status, body: JSON.stringify(body) });

const STARTED = {
  device_code: "dev-1",
  user_code: "BCDF-GHJK",
  verification_uri: `${API}/device`,
  verification_uri_complete: `${API}/device?code=BCDF-GHJK`,
  expires_in: 600,
  interval: 5,
};

function world({
  installed = true,
  answers = [] as (HttpResponse | undefined)[],
  run = ((_: Run) => ({})) as (call: Run) => { code?: number; stdout?: string; stderr?: string },
  exec = ((_: Run) => 0) as (call: Run) => number,
  env = { NOTCHO_MARKET_URL: `${API}/` } as Record<string, string>,
  platform = "darwin" as NodeJS.Platform,
} = {}) {
  const queue = [...answers];
  return fakePorts({
    cwd,
    env,
    platform,
    arch: platform === "darwin" ? "arm64" : "x64",
    packages: { "@notcho/cli-darwin-arm64": NATIVE },
    files: installed ? { [NOTCHO]: "" } : {},
    run,
    exec,
    request: () => queue.shift(),
  });
}

type World = ReturnType<typeof world>;

/** Runs `promise` to the end, firing each timer it waits on, the clock moving on by its wait; returns its result and the waits, in ms. */
async function settle(fake: World, promise: Promise<number>): Promise<{ code: number; waits: number[] }> {
  let code: number | undefined;
  void promise.then((value) => (code = value));
  const waits: number[] = [];
  while (code === undefined) {
    await new Promise((resolve) => setImmediate(resolve));
    for (const timer of fake.timers) {
      waits.push(timer.ms);
      fake.clock.now += timer.ms;
    }
    fake.tick();
  }
  return { code, waits };
}

const login = (fake: World) =>
  settle(fake, loginCommand(fake.ports).run({ project: cwd, projects: [cwd], flags: new Set(), operands: [] }));
const logout = (fake: World) => logoutCommand(fake.ports).run({ project: cwd, projects: [cwd], flags: new Set(), operands: [] });

const form = (call: HttpCall) => Object.fromEntries(new URLSearchParams(call.body as string));

describe("the marketplace's address", () => {
  it("is the public one unless NOTCHO_MARKET_URL names another", () => {
    expect(MARKET_URL).toBe("https://market.notchonotcho.dev");
    expect(marketUrl(fakePorts().ports)).toBe(MARKET_URL);
    expect(marketUrl(fakePorts({ env: { NOTCHO_MARKET_URL: "" } }).ports)).toBe(MARKET_URL);
    expect(marketUrl(fakePorts({ env: { NOTCHO_MARKET_URL: "http://localhost:8080//" } }).ports)).toBe("http://localhost:8080");
  });

  it.each([
    ["darwin", "open", ["u"]],
    ["win32", "rundll32", ["url.dll,FileProtocolHandler", "u"]],
    ["linux", "xdg-open", ["u"]],
  ] as const)("is opened on %s with %s", (platform, command, args) => {
    expect(opener(platform, "u")).toEqual([command, args]);
  });

  it.each([
    ["darwin", "macos"],
    ["win32", "windows"],
    ["linux", "linux"],
  ] as const)("names %s %s in the User-Agent, as the app's client does", (platform, name) => {
    expect(osName(platform)).toBe(name);
  });
});

describe("notcho login (RFC 8628)", () => {
  it("is described for --help and runs anywhere", () => {
    const command = loginCommand(world().ports);
    expect(command.name).toBe("login");
    expect(command.summary).toBe("sign in to the marketplace and keep a publish token in the OS keychain");
    expect(command.anywhere).toBe(true);
    expect(command.flags).toEqual({});
    expect(command.operands).toBeUndefined();
  });

  it("shows the code, opens the browser, polls until approved and keeps the token in the keychain", async () => {
    const fake = world({
      answers: [
        json(200, STARTED),
        json(400, { error: "authorization_pending" }),
        json(200, { access_token: "nmk_tok", token_type: "Bearer", scope: "publish:*" }),
      ],
    });
    const { code, waits } = await login(fake);
    expect(code).toBe(EXIT.ok);
    expect(fake.out).toEqual([
      `Open ${API}/device and enter the code BCDF-GHJK.`,
      "Waiting for you to approve it in the browser (Ctrl-C to stop)…",
    ]);
    expect(fake.runs).toEqual([{ command: "open", args: [`${API}/device?code=BCDF-GHJK`], cwd }]);
    expect(waits).toEqual([5000, 5000]);
    const [start, ...polls] = fake.requests;
    expect(start).toEqual({
      url: `${API}/v1/auth/device`,
      method: "POST",
      headers: { "user-agent": UA, accept: "application/json", "content-type": "application/x-www-form-urlencoded" },
      body: "client_id=notcho-cli&scope=publish%3A*",
    });
    for (const poll of polls) {
      expect(poll.url).toBe(`${API}/v1/auth/token`);
      expect(form(poll)).toEqual({
        grant_type: "urn:ietf:params:oauth:grant-type:device_code",
        device_code: "dev-1",
        client_id: "notcho-cli",
      });
    }
    expect(polls).toHaveLength(2);
    // The token goes to the native notcho in its environment, never as an argument.
    expect(fake.execs).toEqual([{ command: NOTCHO, args: ["market-token", "save"], cwd, env: { NOTCHO_MARKET_TOKEN: "nmk_tok" } }]);
  });

  it.each([
    ["missing", undefined],
    ["not a number", "soon"],
    ["0", 0],
    ["below a second", 0.5],
    ["negative", -3],
  ])("waits 5 seconds when the interval is %s", async (_, interval) => {
    const fake = world({ answers: [json(200, { ...STARTED, interval }), json(200, { access_token: "t" })] });
    expect((await login(fake)).waits).toEqual([5000]);
  });

  it("waits 5 seconds longer after each slow_down, and 5 when the interval is missing", async () => {
    const started = { ...STARTED, interval: undefined };
    const fake = world({
      answers: [
        json(200, started),
        json(400, { error: "slow_down" }),
        json(400, { error: "slow_down" }),
        json(200, { access_token: "nmk_tok" }),
      ],
    });
    expect((await login(fake)).waits).toEqual([5000, 10000, 15000]);
  });

  it("waits a 1-second interval as given", async () => {
    const fake = world({ answers: [json(200, { ...STARTED, interval: 1 }), json(200, { access_token: "t" })] });
    expect((await login(fake)).waits).toEqual([1000]);
  });

  it("gives up once the code has expired, without asking again", async () => {
    const pending = json(400, { error: "authorization_pending" });
    const fake = world({ answers: [json(200, { ...STARTED, expires_in: 12 }), pending, pending, pending] });
    const { code, waits } = await login(fake);
    expect(code).toBe(EXIT.failure);
    // Polls at 5 and 10 seconds; the wait to 15 passes the 12-second expiry.
    expect(waits).toEqual([5000, 5000, 5000]);
    expect(fake.requests).toHaveLength(3);
    expect(fake.err).toEqual(["notcho login: the code expired before it was approved: run notcho login again"]);
  });

  it("polls right up to the expiry", async () => {
    const pending = json(400, { error: "authorization_pending" });
    const fake = world({ answers: [json(200, { ...STARTED, expires_in: 10 }), pending, json(200, { access_token: "t" })] });
    expect(await login(fake)).toEqual({ code: EXIT.ok, waits: [5000, 5000] });
  });

  it.each([
    ["missing", undefined],
    ["not a number", "soon"],
    ["0", 0],
  ])("gives up after 10 minutes when expires_in is %s", async (_, expires) => {
    const pending = json(400, { error: "authorization_pending" });
    const fake = world({ answers: [json(200, { ...STARTED, expires_in: expires }), ...Array(200).fill(pending)] });
    const { code, waits } = await login(fake);
    expect(code).toBe(EXIT.failure);
    expect(fake.requests).toHaveLength(1 + 120);
    expect(waits).toHaveLength(121);
  });

  it.each([
    ["http://localhost:8080/device?code=X", true],
    ["file:///etc/passwd", false],
    ["javascript:open('https://x')", false],
  ])("opens only an http or https page: %s", async (page, opened) => {
    const fake = world({
      answers: [json(200, { ...STARTED, verification_uri_complete: page }), json(200, { access_token: "t" })],
    });
    expect((await login(fake)).code).toBe(EXIT.ok);
    expect(fake.runs).toEqual(opened ? [{ command: "open", args: [page], cwd }] : []);
  });

  it.each([
    [json(400, { error: "access_denied" }), "the code was denied in the browser"],
    [json(400, { error: "expired_token" }), "the code expired before it was approved: run notcho login again"],
    [json(400, { error: "invalid_grant" }), "the marketplace refused the sign-in: invalid_grant"],
    [json(500, {}), "the marketplace refused the sign-in: HTTP 500"],
    [{ status: 502, body: "<html>" }, "the marketplace refused the sign-in: HTTP 502"],
    [undefined, `couldn't reach ${API}`],
  ])("stops when a poll is answered %j", async (answer, reason) => {
    const fake = world({ answers: [json(200, STARTED), answer] });
    expect((await login(fake)).code).toBe(EXIT.failure);
    expect(fake.err).toEqual([`notcho login: ${reason}`]);
    expect(fake.execs).toEqual([]);
  });

  it.each([
    [undefined, `couldn't reach ${API}`],
    [json(401, { error: "invalid_client" }), "the marketplace didn't start signing in: invalid_client"],
    [json(200, { ...STARTED, device_code: 7 }), "the marketplace didn't start signing in: HTTP 200"],
    [json(400, { error: { code: "x", message: "nope" } }), "the marketplace didn't start signing in: nope"],
    [json(400, { error: { code: "x" } }), "the marketplace didn't start signing in: HTTP 400"],
    [json(400, null), "the marketplace didn't start signing in: HTTP 400"],
  ])("fails when starting is answered %j", async (answer, reason) => {
    const fake = world({ answers: [answer] });
    expect((await login(fake)).code).toBe(EXIT.failure);
    expect(fake.err).toEqual([`notcho login: ${reason}`]);
    expect(fake.requests).toHaveLength(1);
  });

  it("stops on Ctrl-C while waiting", async () => {
    const fake = world({ answers: [json(200, STARTED)] });
    const running = loginCommand(fake.ports).run({ project: cwd, projects: [cwd], flags: new Set(), operands: [] });
    await new Promise((resolve) => setImmediate(resolve));
    expect(fake.timers.size).toBe(1);
    fake.interrupt();
    expect(await running).toBe(EXIT.failure);
    expect(fake.err).toEqual(["notcho login: stopped before the code was approved"]);
    // The pending wait was cancelled and nothing more was asked.
    expect(fake.timers.size).toBe(0);
    expect(fake.requests).toHaveLength(1);
  });

  it("fails when the keychain won't keep the token", async () => {
    const fake = world({ answers: [json(200, STARTED), json(200, { access_token: "t" })], exec: () => 1 });
    expect((await login(fake)).code).toBe(EXIT.failure);
  });

  it("says why when there is no native notcho, asking the marketplace nothing", async () => {
    const fake = world({ installed: false });
    expect((await login(fake)).code).toBe(EXIT.failure);
    expect(fake.requests).toEqual([]);
    expect(fake.err).toEqual([
      `notcho login: ${NOTCHO} is missing: reinstall @notcho/cli with its optional dependencies (not --omit=optional or --no-optional)`,
    ]);
  });
});

describe("notcho logout", () => {
  const signedIn = (call: Run) => (call.args[1] === "show" ? { stdout: "nmk_tok\n" } : {});

  it("is described for --help and runs anywhere", () => {
    const command = logoutCommand(world().ports);
    expect(command.name).toBe("logout");
    expect(command.summary).toBe("sign out of the marketplace and remove the token from the OS keychain");
    expect(command.anywhere).toBe(true);
  });

  it.each([204, 401])("ends the token at the marketplace (%i) and removes it from the keychain", async (status) => {
    const fake = world({ answers: [{ status, body: "" }], run: signedIn });
    expect(await logout(fake)).toBe(EXIT.ok);
    expect(fake.runs).toEqual([{ command: NOTCHO, args: ["market-token", "show"], cwd }]);
    expect(fake.requests).toEqual([
      {
        url: `${API}/v1/auth/signout`,
        method: "POST",
        headers: { "user-agent": UA, accept: "application/json", authorization: "Bearer nmk_tok" },
      },
    ]);
    expect(fake.execs).toEqual([{ command: NOTCHO, args: ["market-token", "delete"], cwd }]);
    expect(fake.err).toEqual([]);
  });

  it.each([
    [undefined, `couldn't reach ${API}`],
    [json(500, { error: { code: "internal", message: "the marketplace failed; try again" } }), "the marketplace failed; try again"],
  ])("still removes the token when the marketplace can't end it (%j), saying so", async (answer, why) => {
    const fake = world({ answers: [answer], run: signedIn });
    expect(await logout(fake)).toBe(EXIT.ok);
    expect(fake.err).toEqual([`notcho logout: the marketplace didn't end the token (${why}): revoke it on the website`]);
    expect(fake.execs).toHaveLength(1);
  });

  it("does nothing when not signed in", async () => {
    const fake = world({ run: () => ({ code: 3 }) });
    expect(await logout(fake)).toBe(EXIT.ok);
    expect(fake.out).toEqual(["not signed in"]);
    expect(fake.requests).toEqual([]);
    expect(fake.execs).toEqual([]);
  });

  it.each([
    [{ code: 1, stderr: "notcho: the marketplace token couldn't be read: locked\n" }, "the marketplace token couldn't be read: locked"],
    [{ code: 1 }, "the marketplace token couldn't be read"],
  ])("fails when the keychain can't be read", async (shown, reason) => {
    const fake = world({ run: () => shown });
    expect(await logout(fake)).toBe(EXIT.failure);
    expect(fake.err).toEqual([`notcho logout: ${reason}`]);
    expect(fake.requests).toEqual([]);
  });

  it("fails when the token can't be removed", async () => {
    const fake = world({ answers: [{ status: 204, body: "" }], run: signedIn, exec: () => 1 });
    expect(await logout(fake)).toBe(EXIT.failure);
  });

  it("says why when there is no native notcho", async () => {
    const fake = world({ installed: false });
    expect(await logout(fake)).toBe(EXIT.failure);
    expect(fake.err).toHaveLength(1);
  });
});
