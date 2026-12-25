import { describe, expect, it, vi } from "vitest";
import { MOMENTS, Store } from "../src/store.ts";
import { envelope, render, state, text } from "./frames.ts";

describe("Store", () => {
  it("starts empty and connecting", () => {
    const store = new Store(() => 0);
    expect(store.state).toEqual({
      connection: "connecting",
      notches: {},
      plugins: {},
      clipboard: null,
      prompts: [],
      notices: [],
      opened: [],
      errors: {},
      network: [],
      arbitration: null,
    });
  });

  it("keeps what the host ports ask: the clipboard, prompts until dismissed, notices and opened URLs", () => {
    const store = new Store(() => 0);
    const prompt = (id: number) => ({
      id,
      plugin: "com.example.a",
      name: "A",
      version: "1.0.0",
      permissions: ["network"],
      preselected: [],
    });
    store.apply(envelope("clipboard.write", { text: "copied" }));
    store.apply(envelope("permission.prompt", prompt(1)));
    store.apply(envelope("permission.prompt", prompt(2)));
    store.apply(envelope("permission.prompt", prompt(1)));
    expect(store.state.prompts.map((p) => p.id)).toEqual([2, 1]);
    store.apply(envelope("permission.dismiss", { requestId: 1 }));
    store.apply(envelope("host.notice", { severity: "info", message: "installed" }));
    store.apply(envelope("url.open", { url: "https://example.com/" }));
    expect(store.state.clipboard).toBe("copied");
    expect(store.state.prompts).toEqual([prompt(2)]);
    expect(store.state.notices).toEqual([{ severity: "info", message: "installed" }]);
    expect(store.state.opened).toEqual(["https://example.com/"]);
    store.apply(envelope("permission.dismiss", { requestId: 9 }));
    expect(store.state.prompts).toEqual([prompt(2)]);
  });

  it("keeps the simulated clipboard across a re-sync, which the devserver re-sends prompts for", () => {
    const store = new Store(() => 0);
    store.apply(envelope("clipboard.write", { text: "copied" }));
    store.apply(envelope("permission.prompt", { id: 1 }));
    store.reset();
    expect(store.state.clipboard).toBe("copied");
    expect(store.state.prompts).toEqual([]);
  });

  it("keeps the latest state frame of each display", () => {
    const store = new Store(() => 0);
    store.apply(envelope("state.frame", state(1, "idle")));
    store.apply(envelope("state.frame", state(2, "peek")));
    store.apply(envelope("state.frame", state(3, "hidden", "external")));
    expect(store.state.notches["built-in"]?.state).toEqual({ type: "peek" });
    expect(store.state.notches.external?.seq).toBe(3);
  });

  it("drops a state frame that arrives after a newer one of its display", () => {
    const store = new Store(() => 0);
    store.apply(envelope("state.frame", state(5, "peek")));
    store.apply(envelope("state.frame", state(4, "idle")));
    store.apply(envelope("state.frame", state(5, "idle")));
    expect(store.state.notches["built-in"]?.state).toEqual({ type: "peek" });
    // Another display's stream is its own.
    store.apply(envelope("state.frame", state(1, "idle", "external")));
    expect(store.state.notches.external?.seq).toBe(1);
  });

  it("folds render frames: a slot left out is kept and null empties it", () => {
    const store = new Store(() => 0);
    store.apply(envelope("render.frame", render(1, { expanded: text("a"), compactLeading: text("b") })));
    store.apply(envelope("render.frame", render(2, { expanded: text("c"), compactLeading: null })));
    expect(store.state.plugins["dev.notcho.demo"]).toEqual({
      id: "dev.notcho.demo",
      revision: 2,
      trees: { expanded: text("c"), compactLeading: null },
    });
  });

  it("drops a render frame that arrives after a newer one of its plugin", () => {
    const store = new Store(() => 0);
    store.apply(envelope("render.frame", render(3, { expanded: text("new") })));
    store.apply(envelope("render.frame", render(2, { expanded: text("old") })));
    store.apply(envelope("render.frame", render(3, { expanded: text("same seq") })));
    expect(store.state.plugins["dev.notcho.demo"]?.trees.expanded).toEqual(text("new"));
    store.apply(envelope("render.frame", render(1, { expanded: text("other") }, "dev.notcho.other")));
    expect(store.state.plugins["dev.notcho.other"]?.trees.expanded).toEqual(text("other"));
  });

  it("tracks plugins loaded and unloaded", () => {
    const store = new Store(() => 0);
    store.apply(envelope("plugin.loaded", { plugin: "dev.notcho.demo", version: "1.2.0" }));
    expect(store.state.plugins["dev.notcho.demo"]).toEqual({ id: "dev.notcho.demo", version: "1.2.0", revision: 0, trees: {} });
    store.apply(envelope("render.frame", render(1, { expanded: text("a") })));
    expect(store.state.plugins["dev.notcho.demo"]?.version).toBe("1.2.0");
    store.apply(envelope("plugin.unloaded", { plugin: "dev.notcho.demo" }));
    expect(store.state.plugins).toEqual({});
  });

  it("keeps each plugin's ready images by source until it unloads", () => {
    const store = new Store(() => 0);
    const ready = (plugin: string, src: string, n: number) =>
      envelope("image.ready", { plugin, src, width: 1, height: 1, url: `/images/${n}.png` });
    store.apply(ready("dev.notcho.demo", "a.png", 1));
    store.apply(ready("dev.notcho.demo", "b.png", 2));
    store.apply(ready("dev.notcho.demo", "a.png", 3));
    store.apply(ready("dev.notcho.other", "a.png", 4));
    expect(store.state.plugins["dev.notcho.demo"]?.images).toEqual({ "a.png": "/images/3.png", "b.png": "/images/2.png" });
    expect(store.state.plugins["dev.notcho.demo"]?.trees).toEqual({});
    store.apply(envelope("render.frame", render(1, { expanded: text("a") })));
    expect(store.state.plugins["dev.notcho.demo"]?.images?.["a.png"]).toBe("/images/3.png");
    store.apply(envelope("plugin.unloaded", { plugin: "dev.notcho.demo" }));
    expect(store.state.plugins["dev.notcho.other"]?.images).toEqual({ "a.png": "/images/4.png" });
  });

  it("keeps each plugin's stored values and why an edit was refused until it unloads", () => {
    const store = new Store(() => 0);
    store.apply(envelope("plugin.storage", { plugin: "dev.notcho.demo", values: { count: 1 }, refused: "too big" }));
    store.apply(envelope("render.frame", render(1, { expanded: text("a") })));
    expect(store.state.plugins["dev.notcho.demo"]?.storage).toEqual({ values: { count: 1 }, refused: "too big" });
    expect(store.state.plugins["dev.notcho.demo"]?.trees.expanded).toEqual(text("a"));
    store.apply(envelope("plugin.storage", { plugin: "dev.notcho.demo", values: { count: 2 } }));
    expect(store.state.plugins["dev.notcho.demo"]?.storage).toEqual({ values: { count: 2 } });
    store.apply(envelope("plugin.unloaded", { plugin: "dev.notcho.demo" }));
    expect(store.state.plugins).toEqual({});
  });

  it("keeps each plugin's declared and granted permissions until it unloads", () => {
    const store = new Store(() => 0);
    const permissions = (granted: string[]) =>
      envelope("plugin.permissions", { plugin: "dev.notcho.demo", declared: ["network", "storage"], granted });
    store.apply(permissions(["network", "storage"]));
    store.apply(envelope("render.frame", render(1, { expanded: text("a") })));
    store.apply(permissions(["storage"]));
    expect(store.state.plugins["dev.notcho.demo"]?.permissions).toEqual({ declared: ["network", "storage"], granted: ["storage"] });
    expect(store.state.plugins["dev.notcho.demo"]?.trees.expanded).toEqual(text("a"));
    store.apply(envelope("plugin.unloaded", { plugin: "dev.notcho.demo" }));
    expect(store.state.plugins).toEqual({});
  });

  it("keeps the latest 200 fetches for the network log, and a re-sync empties it", () => {
    const store = new Store(() => 0);
    const exchange = (n: number) => ({ plugin: "dev.notcho.demo", method: "GET", url: `https://example.com/${n}`, status: 200, ms: n });
    for (let n = 0; n < 201; n++) store.apply(envelope("network.exchange", exchange(n)));
    expect(store.state.network).toHaveLength(200);
    expect(store.state.network[0]).toEqual(exchange(1));
    expect(store.state.network.at(-1)).toEqual(exchange(200));
    store.reset();
    expect(store.state.network).toEqual([]);
  });

  it("keeps the latest arbitration until a re-sync", () => {
    const store = new Store(() => 0);
    const arbitration = { plugins: [{ plugin: "dev.notcho.demo", compact: { type: "owner" } }] };
    store.apply(envelope("arbitration", arbitration));
    expect(store.state.arbitration).toEqual(arbitration);
    store.reset();
    expect(store.state.arbitration).toBeNull();
  });

  it("a plugin loaded again starts with no trees", () => {
    const store = new Store(() => 0);
    store.apply(envelope("render.frame", render(1, { expanded: text("a") })));
    store.apply(envelope("plugin.loaded", { plugin: "dev.notcho.demo", version: "2.0.0" }));
    expect(store.state.plugins["dev.notcho.demo"]?.trees).toEqual({});
    // Its new frames still count up from the core's one counter.
    store.apply(envelope("render.frame", render(2, { expanded: text("b") })));
    expect(store.state.plugins["dev.notcho.demo"]?.trees.expanded).toEqual(text("b"));
  });

  it("keeps the latest 200 notices and opened URLs", () => {
    const store = new Store(() => 0);
    for (let i = 0; i < 205; i++) {
      store.apply(envelope("host.notice", { severity: "info", message: `n${i}` }));
      store.apply(envelope("url.open", { url: `https://example.com/${i}` }));
    }
    expect(store.state.notices).toHaveLength(200);
    expect(store.state.notices[0]?.message).toBe("n5");
    expect(store.state.notices.at(-1)?.message).toBe("n204");
    expect(store.state.opened).toHaveLength(200);
    expect(store.state.opened[0]).toBe("https://example.com/5");
  });

  it("ignores message types it doesn't draw", () => {
    const store = new Store(() => 0);
    const before = store.state;
    store.apply(envelope("hello", { versions: [1] }));
    store.apply(envelope("party", null));
    expect(store.state).toBe(before);
  });

  it("resets to empty for a re-sync, keeping the connection status", () => {
    const store = new Store(() => 0);
    store.setConnection("open");
    store.apply(envelope("state.frame", state(9)));
    store.apply(envelope("render.frame", render(9, { expanded: text("a") })));
    store.apply(envelope("host.notice", { severity: "info", message: "installed" }));
    store.reset();
    expect(store.state).toMatchObject({ connection: "open", notches: {}, plugins: {}, prompts: [], notices: [] });
    // A restarted core numbers frames from 1 again.
    store.apply(envelope("state.frame", state(1)));
    expect(store.state.notches["built-in"]?.seq).toBe(1);
  });

  it("tells subscribers about each change until they unsubscribe", () => {
    const store = new Store(() => 0);
    const listener = vi.fn();
    const unsubscribe = store.subscribe(listener);
    store.apply(envelope("state.frame", state(1)));
    store.setConnection("open");
    store.setConnection("open");
    store.apply(envelope("party", null));
    expect(listener).toHaveBeenCalledTimes(2);
    expect(listener).toHaveBeenLastCalledWith(store.state);
    unsubscribe();
    store.reset();
    expect(listener).toHaveBeenCalledTimes(2);
  });

  it("each change is a new state object, so views can compare by identity", () => {
    const store = new Store(() => 0);
    const before = store.state;
    store.apply(envelope("state.frame", state(1)));
    expect(store.state).not.toBe(before);
    expect(before.notches).toEqual({});
  });
  it("logs each message that changed the picture, with when it came and the picture after it", () => {
    const clock = { now: 1000 };
    const store = new Store(() => clock.now);
    store.apply(envelope("plugin.loaded", { plugin: "com.example.a", version: "1.0.0" }));
    const loaded = store.state;
    clock.now = 1250;
    store.apply(envelope("state.frame", state(1, "peek", "display-1")));
    store.apply(envelope("state.frame", state(1, "idle", "display-1")));
    store.apply(envelope("clipboard.write", { text: "x" }));
    store.setConnection("open");
    expect(store.moments).toEqual([
      { at: 1000, type: "plugin.loaded", subject: "com.example.a", state: loaded },
      { at: 1250, type: "state.frame", subject: "display-1", state: expect.objectContaining({ connection: "connecting" }) },
      { at: 1250, type: "clipboard.write", subject: undefined, state: expect.objectContaining({ clipboard: "x" }) },
    ]);
  });

  it("keeps the log across a re-sync, and only its latest moments", () => {
    const store = new Store(() => 0);
    store.apply(envelope("url.open", { url: "https://example.com/0" }));
    store.reset();
    expect(store.moments).toHaveLength(1);
    for (let i = 1; i <= MOMENTS + 1; i++) store.apply(envelope("url.open", { url: `https://example.com/${i}` }));
    expect(store.moments).toHaveLength(MOMENTS);
    expect(store.moments[0]?.state.opened.at(-1)).toBe("https://example.com/2");
  });
  it("keeps each plugin's latest error, from error notices and plugin errors, until dismissed", () => {
    const store = new Store(() => 0);
    store.apply(envelope("host.notice", { severity: "error", plugin: "a", message: "a failed: Error: one\n    at f (a.ts:1:1)" }));
    store.apply(envelope("host.notice", { severity: "error", plugin: "a", message: "a failed: Error: two" }));
    store.apply(envelope("plugin.error", { plugin: "b", message: "b crashed" }));
    store.apply(envelope("host.notice", { severity: "warning", plugin: "c", message: "slow" }));
    store.apply(envelope("host.notice", { severity: "error", message: "bad package" }));
    expect(store.state.errors).toEqual({ a: "a failed: Error: two", b: "b crashed" });
    store.dismissErrors();
    expect(store.state.errors).toEqual({});
    store.apply(envelope("plugin.error", { plugin: "b", message: "b crashed again" }));
    expect(store.state.errors).toEqual({ b: "b crashed again" });
    store.reset();
    expect(store.state.errors).toEqual({});
  });
  it("a plugin loaded again clears its error card, and only its own", () => {
    const store = new Store(() => 0);
    store.apply(envelope("host.notice", { severity: "error", plugin: "a", message: "a didn't build" }));
    store.apply(envelope("plugin.error", { plugin: "b", message: "b crashed" }));
    store.apply(envelope("plugin.loaded", { plugin: "a", version: "1.0.1" }));
    expect(store.state.errors).toEqual({ b: "b crashed" });
    const errors = store.state.errors;
    store.apply(envelope("plugin.loaded", { plugin: "c", version: "1.0.0" }));
    expect(store.state.errors).toBe(errors);
  });
  it("lists plugin loads, logs and errors with the notices, as the latest 200 console lines", () => {
    const store = new Store(() => 0);
    store.apply(envelope("plugin.loaded", { plugin: "a", version: "1.2.0" }));
    for (const level of ["debug", "info", "warn", "error"]) {
      store.apply(envelope("plugin.log", { plugin: "a", level, message: level }));
    }
    store.apply(envelope("plugin.error", { plugin: "a", message: "boom" }));
    expect(store.state.notices).toEqual([
      { severity: "info", plugin: "a", message: "loaded 1.2.0" },
      { severity: "info", plugin: "a", message: "debug" },
      { severity: "info", plugin: "a", message: "info" },
      { severity: "warning", plugin: "a", message: "warn" },
      { severity: "error", plugin: "a", message: "error" },
      { severity: "error", plugin: "a", message: "boom" },
    ]);
    for (let i = 0; i < 300; i++) store.apply(envelope("plugin.log", { plugin: "a", level: "info", message: `${i}` }));
    expect(store.state.notices).toHaveLength(200);
    expect(store.state.notices[0]?.message).toBe("100");
  });
});
