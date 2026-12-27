import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { ANSWER_MS, connectApp, MAX_MESSAGE_BYTES } from "../src/app.ts";
import { type FakeSocket, fakePorts } from "./fakes.ts";

const home = join("/", "Users", "me with space");
const support = ["Library", "Application Support", "dev.notchonotcho.notcho", "developer.json"];
const containerFile = join(home, "Library", "Containers", "dev.notchonotcho.notcho", "Data", ...support);
const plainFile = join(home, ...support);
const TOKEN = "00112233445566778899aabbccddeeff";
const connection = (port: unknown, token: unknown = TOKEN) => JSON.stringify({ port, token });
const NOT_RUNNING = "notcho dev: notcho.app isn't running, or its developer connection is off (Settings → Developer)";

function app(
  init: {
    files?: Record<string, string>;
    /** The status the app answers an upgrade with when it turns the socket away. */
    status?: number;
    platform?: NodeJS.Platform;
    opens?: boolean;
    home?: string | undefined;
    env?: Record<string, string | undefined>;
  } = {},
) {
  return fakePorts({
    env: { HOME: "home" in init ? init.home : home, ...init.env },
    platform: init.platform ?? "darwin",
    files: init.files ?? { [containerFile]: connection(4321) },
    connect: () => init.opens ?? true,
    ...("status" in init && { upgradeStatus: () => init.status }),
  });
}

/** A link to the fake app, opened. */
async function linked(fake = app()) {
  const link = await connectApp(fake.ports);
  if (link === undefined) throw new Error(`no link: ${fake.err.join("\n")}`);
  return { link, socket: fake.sockets[0] as FakeSocket, fake };
}

const payload = (id: string) => ({ manifest: { id }, bundle: "export default {};", assets: {} });
const answer = (socket: FakeSocket, id: string) => socket.write(JSON.stringify({ v: 1, id, type: "dev.load", payload: null }));

describe("notcho dev --app's link to notcho.app (spec §13.4)", () => {
  it("reads the sandboxed app's connection file and connects to its loopback port with the token, without an Origin", async () => {
    const { socket, fake } = await linked(app({ files: { [containerFile]: connection(4321, "a+b"), [plainFile]: connection(1) } }));
    expect(socket.url).toBe("ws://127.0.0.1:4321/developer?token=a%2Bb");
    expect(socket.messages()).toEqual([{ v: 1, type: "hello", payload: { versions: [1] } }]);
    expect(fake.err).toEqual([]);
  });

  it.each([1, 65535])("finds the connection file of an app outside the App Sandbox (port %i)", async (port) => {
    const { socket } = await linked(app({ files: { [plainFile]: connection(port) } }));
    expect(socket.url).toBe(`ws://127.0.0.1:${port}/developer?token=${TOKEN}`);
  });

  it.each([
    ["linux", { XDG_DATA_HOME: join("/", "data home") }, join("/", "data home", "notcho", "developer.json")],
    ["linux", { XDG_DATA_HOME: "relative" }, join(home, ".local", "share", "notcho", "developer.json")],
    ["linux", {}, join(home, ".local", "share", "notcho", "developer.json")],
    ["freebsd", {}, join(home, ".local", "share", "notcho", "developer.json")],
    [
      "win32",
      { LOCALAPPDATA: join("C:", "Users", "me with space", "AppData", "Local") },
      join("C:", "Users", "me with space", "AppData", "Local", "notcho", "developer.json"),
    ],
  ] as const)("finds notcho's connection file on %s in its data folder (%j)", async (platform, env, file) => {
    const { socket, fake } = await linked(app({ platform, env, files: { [file]: connection(4321) } }));
    expect(socket.url).toBe(`ws://127.0.0.1:4321/developer?token=${TOKEN}`);
    expect(fake.out).toEqual([]);
    socket.write(JSON.stringify({ v: 1, type: "plugin.unloaded", payload: { plugin: "com.example.focus" } }));
    expect(fake.out).toEqual(["notcho dev: com.example.focus stopped in notcho"]);
  });

  it("says notcho isn't running off macOS when its data folder has no connection file, or there is no folder", async () => {
    const elsewhere = "notcho dev: notcho isn't running, or its developer connection is off (Settings → Developer)";
    for (const fake of [
      app({ platform: "linux", files: { [containerFile]: connection(4321) } }),
      app({ platform: "linux", home: undefined, env: { XDG_DATA_HOME: "relative" } }),
      app({ platform: "win32", files: {} }),
      app({ platform: "win32", env: { LOCALAPPDATA: "" } }),
    ]) {
      expect(await connectApp(fake.ports)).toBeUndefined();
      expect(fake.err).toEqual([elsewhere]);
      expect(fake.sockets).toEqual([]);
    }
  });

  it("names notcho, not notcho.app, in what it says off macOS", async () => {
    const file = join(home, ".local", "share", "notcho", "developer.json");
    const stale = app({ platform: "linux", files: { [file]: connection(4321) }, opens: false, status: 401 });
    expect(await connectApp(stale.ports)).toBeUndefined();
    expect(stale.err).toEqual([
      `notcho dev: notcho refused the token in ${file}: it's stale; turn the developer connection off and on in notcho`,
    ]);
  });

  it("says the app isn't running or its connection is off when there is no connection file", async () => {
    for (const fake of [app({ files: {} }), app({ home: undefined })]) {
      expect(await connectApp(fake.ports)).toBeUndefined();
      expect(fake.err).toEqual([NOT_RUNNING]);
    }
  });

  it.each([
    ["not JSON", "{"],
    ["not an object", "null"],
    ["no port", JSON.stringify({ token: TOKEN })],
    ["port 0", connection(0)],
    ["port 65536", connection(65536)],
    ["a fractional port", connection(1.5)],
    ["no token", JSON.stringify({ port: 4321 })],
    ["an empty token", connection(4321, "")],
    ["a numeric token", connection(4321, 7)],
  ])("refuses a connection file with %s", async (_, text) => {
    const fake = app({ files: { [containerFile]: text } });
    expect(await connectApp(fake.ports)).toBeUndefined();
    expect(fake.err).toEqual([
      `notcho dev: ${containerFile} isn't a developer connection file: turn the developer connection off and on in notcho.app`,
    ]);
    expect(fake.sockets).toEqual([]);
  });

  it("calls a token the app rejects stale, a full app busy, and a port nothing listens on the app not running", async () => {
    for (const status of [401, 404]) {
      const stale = app({ opens: false, status });
      expect(await connectApp(stale.ports)).toBeUndefined();
      expect(stale.err).toEqual([
        `notcho dev: notcho.app refused the token in ${containerFile}: it's stale; turn the developer connection off and on in notcho.app`,
      ]);
    }

    const busy = app({ opens: false, status: 503 });
    expect(await connectApp(busy.ports)).toBeUndefined();
    expect(busy.err).toEqual([
      "notcho dev: notcho.app has too many developer sessions open (8 at most): quit another notcho dev --app, or disconnect one in Settings → Developer",
    ]);

    const gone = app({ opens: false });
    expect(await connectApp(gone.ports)).toBeUndefined();
    expect(gone.err).toEqual([NOT_RUNNING]);
  });

  it("streams each load, asks for approval once per plugin, and reports what the app answers", async () => {
    const { link, socket, fake } = await linked();
    link.load("/p/focus", payload("com.example.focus"));
    link.load("/p/timer", payload("com.example.timer"));
    expect(fake.out).toEqual([
      "notcho dev: allow com.example.focus in notcho.app (Settings → Developer) to load it there",
      "notcho dev: allow com.example.timer in notcho.app (Settings → Developer) to load it there",
    ]);
    expect(socket.messages().slice(1)).toEqual([
      { v: 1, id: "1", type: "dev.load", payload: payload("com.example.focus") },
      { v: 1, id: "2", type: "dev.load", payload: payload("com.example.timer") },
    ]);
    expect([...fake.timers].map((timer) => timer.ms)).toEqual([ANSWER_MS, ANSWER_MS]);
    expect(ANSWER_MS).toBe(5 * 60_000);

    answer(socket, "1");
    socket.write(JSON.stringify({ v: 1, type: "error", payload: { code: "load-refused", message: "bad engines", requestId: "2" } }));
    expect(fake.out).toContain("notcho dev: loaded com.example.focus into notcho.app from /p/focus");
    expect(fake.out).toHaveLength(3);
    expect(fake.err).toEqual(["notcho dev: /p/timer didn't load in notcho.app: bad engines"]);
    expect(fake.timers.size).toBe(0);

    // Answered once: a repeat, an unknown id, other messages and broken JSON change nothing.
    answer(socket, "1");
    answer(socket, "9");
    socket.write(JSON.stringify({ v: 1, type: "hello", payload: { versions: [1] } }));
    socket.write(JSON.stringify({ v: 1, type: "error", payload: { code: "x", message: "late", requestId: "2" } }));
    socket.write("{");
    expect(fake.out).toHaveLength(3);
    expect(fake.err).toEqual([
      "notcho dev: /p/timer didn't load in notcho.app: bad engines",
      "notcho dev: notcho.app refused a message: late",
    ]);

    // Saving again reloads on the same session without asking again.
    link.load("/p/focus", payload("com.example.focus"));
    expect(socket.messages().at(-1)).toMatchObject({ id: "3", type: "dev.load" });
    expect(fake.out).toHaveLength(3);
  });

  it("doesn't send a load over the app's message limit, and says how big it is", async () => {
    const { link, socket, fake } = await linked();
    expect(MAX_MESSAGE_BYTES).toBe(72 * 1024 * 1024);
    const envelope = (bundle: string) =>
      JSON.stringify({ v: 1, id: "1", type: "dev.load", payload: { manifest: { id: "com.example.big" }, bundle } });
    // Exactly at the limit is sent; one byte more (a two-byte character for a one-byte one) isn't.
    const fits = "x".repeat(MAX_MESSAGE_BYTES - envelope("").length);
    const big = (bundle: string) => ({ manifest: { id: "com.example.big" }, bundle });
    link.load("/p/big", big(fits));
    expect(socket.sent).toHaveLength(2);
    link.load("/p/big", big(`é${fits.slice(1)}`));
    expect(socket.sent).toHaveLength(2);
    expect(fake.err).toEqual([
      `notcho dev: /p/big is too big to load into notcho.app: ${MAX_MESSAGE_BYTES + 1} bytes, over the ${MAX_MESSAGE_BYTES} a message may be`,
    ]);
    expect(fake.timers.size).toBe(1);
  });

  it("reports what the app says about the plugins the session loaded: starts, stops, logs and errors, a startup crash included", async () => {
    const { socket, fake } = await linked();
    const say = (type: string, payload: unknown) => socket.write(JSON.stringify({ v: 1, type, payload }));
    say("plugin.loaded", { plugin: "com.example.focus", version: "1.2.0" });
    say("plugin.log", { plugin: "com.example.focus", level: "debug", message: "tick" });
    say("plugin.log", { plugin: "com.example.focus", level: "info", message: "ready" });
    say("plugin.log", { plugin: "com.example.focus", level: "warn", message: "slow" });
    say("plugin.log", { plugin: "com.example.focus", level: "error", message: "lost" });
    say("plugin.error", { plugin: "com.example.focus", message: "com.example.focus crashed: boom\n  at onLoad (src/index.tsx:3:9)" });
    say("plugin.unloaded", { plugin: "com.example.focus" });
    expect(fake.out).toEqual([
      "notcho dev: com.example.focus 1.2.0 started in notcho.app",
      "notcho dev: [notcho.app] com.example.focus debug: tick",
      "notcho dev: [notcho.app] com.example.focus info: ready",
      "notcho dev: com.example.focus stopped in notcho.app",
    ]);
    expect(fake.err).toEqual([
      "notcho dev: [notcho.app] com.example.focus warn: slow",
      "notcho dev: [notcho.app] com.example.focus error: lost",
      "notcho dev: com.example.focus failed in notcho.app: com.example.focus crashed: boom\n  at onLoad (src/index.tsx:3:9)",
    ]);
  });

  it("reports an error that answers no load", async () => {
    const { socket, fake } = await linked();
    socket.write(JSON.stringify({ v: 1, type: "error", payload: { code: "no-common-version", message: "no common version" } }));
    expect(fake.err).toEqual(["notcho dev: notcho.app refused a message: no common version"]);
  });

  it.each([
    ["denied", "notcho.app closed the connection (denied)"],
    ["disconnected", "notcho.app closed the connection (disconnected)"],
    ["the developer connection turned off", "notcho.app closed the connection (the developer connection turned off)"],
    ["", "notcho.app closed the connection (it quit, or the connection dropped)"],
  ])("says why the app closed the session (%j) and stops sending to it", async (reason, message) => {
    const { link, socket, fake } = await linked();
    link.load("/p/focus", payload("com.example.focus"));
    socket.end(reason);
    expect(fake.err).toEqual([`notcho dev: ${message}; the simulator keeps running`]);
    expect(fake.timers.size).toBe(0);
    link.load("/p/focus", payload("com.example.focus"));
    expect(socket.sent).toHaveLength(2);
    link.close();
    expect(socket.closed).toBe(false);
  });

  it("gives up on an app that doesn't answer in time, closing the session", async () => {
    const { link, socket, fake } = await linked();
    link.load("/p/focus", payload("com.example.focus"));
    link.load("/p/timer", payload("com.example.timer"));
    fake.tick();
    expect(fake.err).toEqual(["notcho dev: notcho.app didn't answer in 5 minutes; the simulator keeps running"]);
    expect(socket.closed).toBe(true);
    expect(fake.timers.size).toBe(0);
    socket.end();
    link.load("/p/focus", payload("com.example.focus"));
    expect(socket.sent).toHaveLength(3);
    expect(fake.err).toHaveLength(1);
  });

  it("closes the session quietly when the CLI ends it", async () => {
    const { link, socket, fake } = await linked();
    link.load("/p/focus", payload("com.example.focus"));
    link.close();
    expect(socket.closed).toBe(true);
    expect(fake.timers.size).toBe(0);
    socket.end();
    expect(fake.err).toEqual([]);
  });
});
