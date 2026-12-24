import { describe, expect, it } from "vitest";
import corpus from "../../../crates/notcho-protocol/tests/fixtures/future-sdk.json" with { type: "json" };
import { Client } from "../src/client.ts";
import { Store } from "../src/store.ts";
import { FakeSockets, FakeTimers } from "./fakes.ts";

// The forward-compatibility corpus notcho-protocol also runs (crates/notcho-protocol/tests/future_sdk.rs); its
// `$comment` explains the case format.

function connected(versions: readonly number[]) {
  const sockets = new FakeSockets();
  const store = new Store(() => 0);
  new Client("ws://127.0.0.1:5173/ws", { sockets, timers: new FakeTimers() }, store).start();
  sockets.last.open();
  sockets.last.receive(JSON.stringify({ v: 1, type: "hello", payload: { versions } }));
  return { sockets, store };
}

describe("the simulator and a newer devserver (spec §14.2, §21)", () => {
  it.each(corpus.hello.map((c) => [c.name, c] as const))("hello: %s", (_, c) => {
    const { sockets, store } = connected(c.versions);
    expect(store.state.connection).toBe(c.agreed === undefined ? "incompatible" : "open");
    expect(sockets.last.closed).toBe(c.agreed === undefined);
  });

  it.each(corpus.toClient.map((c) => [c.name, c] as const))("%s", (_, c) => {
    const { sockets, store } = connected([1]);
    const before = store.state;
    sockets.last.receive(JSON.stringify(c.message));
    if (c.expect === "accepted") {
      expect(store.state.notices.at(-1)).toMatchObject({ plugin: "com.example.future", message: "hello from 1.4" });
    } else {
      expect(store.state).toBe(before);
    }
    expect(store.state.connection).toBe("open");
    expect(sockets.last.sent).toHaveLength(1); // the hello: nothing is answered
  });
});
