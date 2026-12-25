import { describe, expect, it } from "vitest";
import { Client, GIVE_UP_AFTER, RECONNECT_MS } from "../src/client.ts";
import { Store } from "../src/store.ts";
import { FakeSockets, FakeTimers } from "./fakes.ts";
import { envelope, render, state, text } from "./frames.ts";

const URL = "ws://127.0.0.1:5173/ws?token=t";

function setup() {
  const sockets = new FakeSockets();
  const timers = new FakeTimers();
  const store = new Store(() => 0);
  const client = new Client(URL, { sockets, timers }, store);
  return { sockets, timers, store, client };
}

/** Starts the client and completes the handshake. */
function connected() {
  const ctx = setup();
  ctx.client.start();
  ctx.sockets.last.open();
  ctx.sockets.last.receive(envelope("hello", { versions: [1] }));
  return ctx;
}

describe("Client", () => {
  it("connects and says hello", () => {
    const { sockets, store, client } = setup();
    client.start();
    expect(sockets.last.url).toBe(URL);
    expect(store.state.connection).toBe("connecting");
    sockets.last.open();
    expect(sockets.last.sent).toEqual([{ v: 1, type: "hello", payload: { versions: [1] } }]);
    expect(store.state.connection).toBe("connecting");
  });

  it("is open once the server says hello with a version we speak", () => {
    const { store } = connected();
    expect(store.state.connection).toBe("open");
  });

  it("puts what the server sends in the store", () => {
    const { sockets, store } = connected();
    sockets.last.receive(envelope("state.frame", state(1)));
    sockets.last.receive(envelope("render.frame", render(2, { expanded: text("a") })));
    expect(store.state.notches["built-in"]?.seq).toBe(1);
    expect(store.state.plugins["dev.notcho.demo"]?.trees.expanded).toEqual(text("a"));
  });

  it("answers a clipboard read with the simulated clipboard", () => {
    const { sockets } = connected();
    sockets.last.receive(envelope("clipboard.read", { requestId: 4 }));
    sockets.last.receive(envelope("clipboard.write", { text: "copied" }));
    sockets.last.receive(envelope("clipboard.read", { requestId: 5 }));
    const answers = sockets.last.sent.slice(1);
    expect(answers).toEqual([
      { v: 1, type: "host.event", payload: { type: "clipboardText", value: { requestId: 4, text: null } } },
      { v: 1, type: "host.event", payload: { type: "clipboardText", value: { requestId: 5, text: "copied" } } },
    ]);
  });

  it("ignores text that isn't an envelope", () => {
    const { sockets, store } = connected();
    const before = store.state;
    sockets.last.receive("nope");
    sockets.last.receive("42");
    sockets.last.receive("null");
    sockets.last.receive('{"type":5}');
    expect(store.state).toBe(before);
  });

  it("a server that also speaks newer versions is fine", () => {
    const { sockets, store, client } = setup();
    client.start();
    sockets.last.open();
    sockets.last.receive(envelope("hello", { versions: [1, 2] }));
    expect(store.state.connection).toBe("open");
  });

  it("a version mismatch stops it for good", () => {
    const { sockets, timers, store, client } = setup();
    client.start();
    sockets.last.open();
    sockets.last.receive(envelope("hello", { versions: [2] }));
    expect(store.state.connection).toBe("incompatible");
    expect(sockets.last.closed).toBe(true);
    sockets.last.drop();
    expect(timers.fire()).toEqual([]);
    expect(store.state.connection).toBe("incompatible");
  });

  it("the server refusing our versions stops it for good", () => {
    const { sockets, timers, store, client } = setup();
    client.start();
    sockets.last.open();
    sockets.last.receive(envelope("error", { code: "no-common-version", message: "no" }));
    expect(store.state.connection).toBe("incompatible");
    sockets.last.drop();
    expect(timers.fire()).toEqual([]);
  });

  it("other errors leave the connection as it is", () => {
    const { sockets, store } = connected();
    sockets.last.receive(envelope("error", { code: "invalid-payload", message: "bad event" }));
    sockets.last.receive(envelope("error", null));
    expect(store.state.connection).toBe("open");
  });

  it("a hello without versions is a mismatch", () => {
    const { sockets, store, client } = setup();
    client.start();
    sockets.last.open();
    sockets.last.receive(envelope("hello", null));
    expect(store.state.connection).toBe("incompatible");
  });

  it("reconnects when the server restarts, backing off, and re-syncs", () => {
    const { sockets, timers, store } = connected();
    sockets.last.receive(envelope("state.frame", state(40)));
    sockets.last.receive(envelope("render.frame", render(41, { expanded: text("old") })));
    sockets.last.drop();
    expect(store.state.connection).toBe("connecting");
    // The last picture stays up while it is away.
    expect(store.state.plugins["dev.notcho.demo"]?.trees.expanded).toEqual(text("old"));
    expect(timers.fire()).toEqual([RECONNECT_MS[0]]);
    expect(sockets.connections).toHaveLength(2);
    sockets.last.drop(); // still down
    expect(timers.fire()).toEqual([RECONNECT_MS[1]]);
    sockets.last.open();
    // The restarted core starts from scratch, numbering frames from 1 again.
    expect(store.state.plugins).toEqual({});
    expect(store.state.notches).toEqual({});
    sockets.last.receive(envelope("hello", { versions: [1] }));
    sockets.last.receive(envelope("state.frame", state(1, "peek")));
    expect(store.state.notches["built-in"]?.state).toEqual({ type: "peek" });
    expect(store.state.connection).toBe("open");
    // A successful hello starts the back-off over.
    sockets.last.drop();
    expect(timers.fire()).toEqual([RECONNECT_MS[0]]);
  });

  it("the back-off stops growing at its longest wait", () => {
    const { sockets, timers, client } = setup();
    client.start();
    const waits: number[] = [];
    for (let i = 0; i < RECONNECT_MS.length + 2; i++) {
      sockets.last.drop();
      waits.push(...timers.fire());
    }
    expect(waits.slice(-3)).toEqual([RECONNECT_MS.at(-1), RECONNECT_MS.at(-1), RECONNECT_MS.at(-1)]);
  });

  it("gives up when the devserver stays unreachable, as with a wrong token or a restarted devserver", () => {
    const { sockets, timers, store, client } = setup();
    client.start();
    for (let i = 1; i < GIVE_UP_AFTER; i++) {
      sockets.last.drop();
      expect(timers.fire()).toHaveLength(1);
    }
    expect(store.state.connection).toBe("connecting");
    sockets.last.drop();
    expect(store.state.connection).toBe("unreachable");
    expect(timers.fire()).toEqual([]);
    expect(sockets.connections).toHaveLength(GIVE_UP_AFTER);
  });

  it("a successful hello resets the attempts before giving up", () => {
    const { sockets, timers, store } = connected();
    for (let i = 1; i < GIVE_UP_AFTER; i++) {
      sockets.last.drop();
      timers.fire();
    }
    sockets.last.open();
    sockets.last.receive(envelope("hello", { versions: [1] }));
    sockets.last.drop();
    expect(timers.fire()).toEqual([RECONNECT_MS[0]]);
    expect(store.state.connection).toBe("connecting");
  });

  it("sends host events once open, and drops them before", () => {
    const { sockets, store, client } = setup();
    client.start();
    expect(client.send({ type: "focus", value: true })).toBe(false);
    sockets.last.open();
    sockets.last.receive(envelope("hello", { versions: [1] }));
    expect(store.state.connection).toBe("open");
    expect(client.send({ type: "focus", value: true })).toBe(true);
    expect(sockets.last.sent.at(-1)).toEqual({ v: 1, type: "host.event", payload: { type: "focus", value: true } });
    sockets.last.drop();
    expect(client.send({ type: "focus", value: false })).toBe(false);
  });

  it("sends a setting once open, as settings.set, and drops it before", () => {
    const { sockets, client } = setup();
    client.start();
    client.setting("display", "all");
    sockets.last.open();
    expect(sockets.last.sent.map((m) => (m as { type: string }).type)).toEqual(["hello"]);
    sockets.last.receive(envelope("hello", { versions: [1] }));
    client.setting("display", { id: "display-2" });
    expect(sockets.last.sent.at(-1)).toEqual({ v: 1, type: "settings.set", payload: { key: "display", value: { id: "display-2" } } });
  });

  it("sends a permission toggle once open, as permission.set", () => {
    const { sockets, client } = setup();
    client.start();
    client.grant("com.example.a", ["network"]);
    sockets.last.open();
    sockets.last.receive(envelope("hello", { versions: [1] }));
    client.grant("com.example.a", []);
    expect(sockets.last.sent.slice(1)).toEqual([{ v: 1, type: "permission.set", payload: { plugin: "com.example.a", granted: [] } }]);
  });

  it("sends a storage edit once open, as storage.set, without a value to delete", () => {
    const { sockets, client } = setup();
    client.start();
    client.edit("com.example.a", "count", "1");
    sockets.last.open();
    sockets.last.receive(envelope("hello", { versions: [1] }));
    client.edit("com.example.a", "count", "2");
    client.edit("com.example.a", "count");
    expect(sockets.last.sent.slice(1)).toEqual([
      { v: 1, type: "storage.set", payload: { plugin: "com.example.a", key: "count", value: "2" } },
      { v: 1, type: "storage.set", payload: { plugin: "com.example.a", key: "count" } },
    ]);
  });

  it("sends the emulated OS once open, as platform.set, and drops it before", () => {
    const { sockets, client } = setup();
    client.start();
    client.platform("windows");
    sockets.last.open();
    sockets.last.receive(envelope("hello", { versions: [1] }));
    client.platform("linux");
    expect(sockets.last.sent.slice(1)).toEqual([{ v: 1, type: "platform.set", payload: { platform: "linux" } }]);
  });

  it("sends hot reload and hot restart once open, as dev.reload, and drops them before", () => {
    const { sockets, client } = setup();
    client.start();
    client.reload(true);
    sockets.last.open();
    sockets.last.receive(envelope("hello", { versions: [1] }));
    client.reload(false);
    client.reload(true);
    expect(sockets.last.sent.slice(1)).toEqual([
      { v: 1, type: "dev.reload", payload: { restart: false } },
      { v: 1, type: "dev.reload", payload: { restart: true } },
    ]);
  });

  it("stopping closes the socket and cancels a pending reconnect", () => {
    const first = connected();
    first.client.stop();
    expect(first.sockets.last.closed).toBe(true);
    expect(first.store.state.connection).toBe("closed");
    first.sockets.last.drop();
    expect(first.timers.fire()).toEqual([]);

    const second = connected();
    second.sockets.last.drop();
    second.client.stop();
    expect(second.timers.fire()).toEqual([]);
    expect(second.sockets.connections).toHaveLength(1);
    expect(second.store.state.connection).toBe("closed");
  });

  it("stopping before it started does nothing more", () => {
    const { sockets, store, client } = setup();
    client.stop();
    expect(sockets.connections).toHaveLength(0);
    expect(store.state.connection).toBe("closed");
  });

  it("messages from a connection it has replaced are ignored", () => {
    const { sockets, timers, store } = connected();
    const old = sockets.last;
    old.drop();
    timers.fire();
    sockets.last.open();
    old.receive(envelope("state.frame", state(99)));
    old.drop();
    expect(store.state.notches).toEqual({});
    expect(timers.fire()).toEqual([]);
  });
});
