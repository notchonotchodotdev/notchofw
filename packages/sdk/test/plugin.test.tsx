import { afterEach, describe, expect, it, vi } from "vitest";
import pkg from "../package.json" with { type: "json" };
import { Button, Text } from "../src/components.ts";
import { useEffect } from "../src/hooks.ts";
import { persistedStore } from "../src/persisted.ts";
import { createPlugin, type Host, type PluginDefinition, SDK_VERSION, type Timers } from "../src/plugin.ts";
import type { RenderFrame } from "../src/protocol.ts";
import { store, useStore } from "../src/stores.ts";

type Frame = Pick<RenderFrame, "revision" | "slots">;

function fakeHost(): Host & { frames: Frame[] } {
  const saved = new Map<string, unknown>([["visits", 4]]);
  const frames: Frame[] = [];
  return {
    plugin: { id: "dev.notcho.timer", version: "1.2.0" },
    hostVersion: "1.0.0",
    platform: "test",
    features: ["haptics"],
    generation: 3,
    storage: { get: (key) => saved.get(key), set: (key, value) => saved.set(key, value) },
    render: (frame) => frames.push(frame),
    call: () => Promise.resolve(null),
    frames,
  };
}

/** Timers that only fire when the test says so. */
function fakeTimers() {
  const tasks: (() => void)[] = [];
  const timeouts: { ms: number; run: () => void; cancelled: boolean }[] = [];
  const timers: Timers = {
    defer: (task) => tasks.push(task),
    after: (ms, run) => {
      const timeout = { ms, run, cancelled: false };
      timeouts.push(timeout);
      return () => {
        timeout.cancelled = true;
      };
    },
  };
  return { timers, tasks, timeouts, nextTask: () => (tasks.shift() as () => void)() };
}

const never = () => new Promise<void>(() => {});
const quiet = () => vi.spyOn(console, "warn").mockImplementation(() => {});
afterEach(() => vi.restoreAllMocks());

describe("onLoad", () => {
  it("gets the plugin context, with feature detection", async () => {
    const onLoad = vi.fn();
    await createPlugin({ expanded: () => null, onLoad }, fakeTimers().timers).onLoad(fakeHost());
    const [ctx] = onLoad.mock.calls[0] as [Parameters<NonNullable<PluginDefinition["onLoad"]>>[0]];
    expect(ctx).toMatchObject({
      plugin: { id: "dev.notcho.timer", version: "1.2.0" },
      sdkVersion: SDK_VERSION,
      hostVersion: "1.0.0",
      platform: "test",
    });
    expect(ctx.supports("haptics")).toBe(true);
    expect(ctx.supports("hologram")).toBe(false);
  });

  it("then sends one frame with every slot the definition has, after onLoad's state", async () => {
    const label = store("idle");
    const host = fakeHost();
    const plugin = createPlugin(
      {
        compact: { leading: () => <Text value={useStore(label)} /> },
        expanded: () => <Button label="Go" onPress={() => {}} />,
        onLoad: () => label.set("ready"),
      },
      fakeTimers().timers,
    );
    await plugin.onLoad(host);
    expect(host.frames).toEqual([
      {
        revision: 1,
        slots: {
          compactLeading: { type: "Text", props: { value: "ready" } },
          expanded: { type: "Button", props: { label: "Go" }, handlers: { onPress: "3.1" } },
        },
      },
    ]);
  });

  it("can read persisted stores, since the host's storage is bound first", async () => {
    const visits = persistedStore("visits", 0);
    let seen = 0;
    await createPlugin(
      {
        expanded: () => null,
        onLoad: () => {
          seen = visits.get();
        },
      },
      fakeTimers().timers,
    ).onLoad(fakeHost());
    expect(seen).toBe(4);
  });

  it("rejects with the error onLoad throws or rejects with, and sends nothing", async () => {
    const host = fakeHost();
    const thrown = createPlugin(
      {
        expanded: () => null,
        onLoad: () => {
          throw new Error("no config");
        },
      },
      fakeTimers().timers,
    );
    await expect(thrown.onLoad(host)).rejects.toThrow("no config");
    const rejected = createPlugin({ expanded: () => null, onLoad: () => Promise.reject(new Error("offline")) }, fakeTimers().timers);
    await expect(rejected.onLoad(host)).rejects.toThrow("offline");
    expect(host.frames).toEqual([]);
  });

  it("times out at 5 s", async () => {
    const host = fakeHost();
    const fake = fakeTimers();
    const loading = createPlugin({ expanded: () => null, onLoad: never }, fake.timers).onLoad(host);
    expect(fake.timeouts.map(({ ms }) => ms)).toEqual([5000]);
    fake.timeouts[0]?.run();
    await expect(loading).rejects.toThrow("onLoad didn't finish within 5 s.");
    expect(host.frames).toEqual([]);
  });

  it("cancels the timeout when onLoad finishes, and works without an onLoad", async () => {
    const fake = fakeTimers();
    await createPlugin({ expanded: () => null }, fake.timers).onLoad(fakeHost());
    expect(fake.timeouts[0]?.cancelled).toBe(true);
  });
});

describe("rendering after load", () => {
  it("dispatches UI events, and batches the renders they cause into one frame per task", async () => {
    const count = store(0);
    const shown = () => <Text value={String(useStore(count))} />;
    const host = fakeHost();
    const fake = fakeTimers();
    const plugin = createPlugin(
      {
        compact: { leading: shown, trailing: shown },
        expanded: () => <Button label="Add" onPress={() => count.set((n) => n + 1)} />,
      },
      fake.timers,
    );
    await plugin.onLoad(host);
    expect(plugin.dispatch({ revision: 1, handler: "3.1", value: null })).toBe(true);
    expect(plugin.dispatch({ revision: 1, handler: "3.1", value: null })).toBe(true);
    expect(plugin.dispatch({ revision: 1, handler: "9.9", value: null })).toBe(false);
    expect(fake.tasks).toHaveLength(1);
    fake.nextTask();
    expect(host.frames[1]).toEqual({
      revision: 2,
      slots: {
        compactLeading: { type: "Text", props: { value: "2" } },
        compactTrailing: { type: "Text", props: { value: "2" } },
      },
    });
  });

  it("drops a handler two revisions after its slot's tree stopped holding it", async () => {
    const count = store(0);
    const fake = fakeTimers();
    const plugin = createPlugin(
      { expanded: () => <Button label={String(useStore(count))} onPress={() => count.set((n) => n + 1)} /> },
      fake.timers,
    );
    await plugin.onLoad(fakeHost());
    for (const handler of ["3.1", "3.2", "3.3"]) {
      plugin.dispatch({ revision: 1, handler, value: null });
      fake.nextTask();
    }
    expect(plugin.dispatch({ revision: 1, handler: "3.1", value: null })).toBe(false);
    expect(plugin.dispatch({ revision: 1, handler: "3.4", value: null })).toBe(true);
  });
});

describe("onUnload", () => {
  it("unmounts every slot, then runs onUnload", async () => {
    const calls: string[] = [];
    const plugin = createPlugin(
      {
        expanded: () => {
          useEffect(() => () => calls.push("cleanup"), []);
          return null;
        },
        onUnload: () => {
          calls.push("onUnload");
        },
      },
      fakeTimers().timers,
    );
    await plugin.onLoad(fakeHost());
    await plugin.onUnload();
    expect(calls).toEqual(["cleanup", "onUnload"]);
  });

  it("sends no frame for a render asked for before the unload", async () => {
    const count = store(0);
    const host = fakeHost();
    const fake = fakeTimers();
    const plugin = createPlugin({ expanded: () => <Text value={String(useStore(count))} /> }, fake.timers);
    await plugin.onLoad(host);
    count.set(1);
    await plugin.onUnload();
    fake.nextTask();
    expect(host.frames).toHaveLength(1);
  });

  it("times out at 1 s", async () => {
    const fake = fakeTimers();
    const plugin = createPlugin({ expanded: () => null, onUnload: never }, fake.timers);
    await plugin.onLoad(fakeHost());
    const unloading = plugin.onUnload();
    expect(fake.timeouts.map(({ ms }) => ms)).toEqual([5000, 1000]);
    fake.timeouts[1]?.run();
    await expect(unloading).rejects.toThrow("onUnload didn't finish within 1 s.");
  });
});

describe("the definition", () => {
  it("forwards onExpand and onCollapse, which are optional", async () => {
    const onExpand = vi.fn();
    const onCollapse = vi.fn();
    const plugin = createPlugin({ expanded: () => null, onExpand, onCollapse }, fakeTimers().timers);
    plugin.onExpand();
    plugin.onCollapse();
    expect([onExpand.mock.calls.length, onCollapse.mock.calls.length]).toEqual([1, 1]);
    const bare = createPlugin({ expanded: () => null }, fakeTimers().timers);
    expect(() => [bare.onExpand(), bare.onCollapse()]).not.toThrow();
  });

  it("passes its sizes and appearance through for the host, and isn't warned about when it has a slot", () => {
    const warn = quiet();
    const appearance = { cornerRadius: { compact: { bottom: 10 } }, background: "#101010" };
    const plugin = createPlugin(
      { expanded: () => null, compactSize: "small", expandedSize: { width: 360, height: 96 }, appearance },
      fakeTimers().timers,
    );
    expect([plugin.compactSize, plugin.expandedSize, plugin.appearance]).toEqual(["small", { width: 360, height: 96 }, appearance]);
    expect(warn).not.toHaveBeenCalled();
  });

  it("is valid with no slots at all, but warned about", async () => {
    const warn = quiet();
    const host = fakeHost();
    await createPlugin({}, fakeTimers().timers).onLoad(host);
    expect(warn).toHaveBeenCalledWith("This plugin defines no slots (compact.leading, compact.trailing or expanded), so it shows nothing.");
    expect(host.frames).toEqual([{ revision: 1, slots: {} }]);
  });
});

describe("definePlugin", () => {
  it("is the SDK's version from its package", () => {
    expect(SDK_VERSION).toBe(pkg.version);
  });

  it("runs on the sandbox's timers", async () => {
    vi.useFakeTimers();
    try {
      const { definePlugin } = await import("../src/plugin.ts");
      const count = store(0);
      const host = fakeHost();
      const plugin = definePlugin({
        expanded: () => <Button label={String(useStore(count))} onPress={() => count.set(1)} />,
        onUnload: never,
      });
      await plugin.onLoad(host);
      expect(vi.getTimerCount()).toBe(0);
      plugin.dispatch({ revision: 1, handler: "3.1", value: null });
      vi.advanceTimersByTime(0);
      expect(host.frames).toHaveLength(2);
      const unloading = plugin.onUnload();
      vi.advanceTimersByTime(1000);
      await expect(unloading).rejects.toThrow("onUnload didn't finish within 1 s.");
    } finally {
      vi.useRealTimers();
    }
  });

  it("can only be called once per bundle", async () => {
    vi.resetModules();
    const { definePlugin } = await import("../src/plugin.ts");
    definePlugin({ expanded: () => null });
    expect(() => definePlugin({ expanded: () => null })).toThrow(
      "definePlugin was called twice. A plugin bundle defines one plugin, as its default export.",
    );
  });
});
