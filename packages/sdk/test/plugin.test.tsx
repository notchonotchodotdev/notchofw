import { afterEach, describe, expect, it, vi } from "vitest";
import pkg from "../package.json" with { type: "json" };
import { Button, Pressable, Text } from "../src/components.ts";
import { useEffect } from "../src/hooks.ts";
import { persistedStore } from "../src/persisted.ts";
import { createPlugin, type PluginDefinition, SDK_VERSION } from "../src/plugin.ts";
import { store, useStore } from "../src/stores.ts";
import { english, fakeHost as fake, fakeTimers } from "./fake-host.ts";

const fakeHost = () => {
  const { host, frames } = fake();
  return Object.assign(host, { frames });
};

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
      platform: "macos",
      environment: "test",
      isMacOS: true,
      isWindows: false,
      isLinux: false,
      isSimulator: false,
      isTest: true,
    });
    expect(ctx.supports("haptics")).toBe(true);
    expect(ctx.supports("hologram")).toBe(false);
  });

  it("gives the context the user's preferences as they are now, read-only", async () => {
    let ctx: Parameters<NonNullable<PluginDefinition["onLoad"]>>[0] | undefined;
    const onLoad = (c: NonNullable<typeof ctx>) => {
      ctx = c;
    };
    const plugin = createPlugin({ expanded: () => null, onLoad }, fakeTimers().timers);
    await plugin.onLoad(fakeHost());
    expect(ctx?.preferences).toEqual(english);
    plugin.onPreferencesChange({ ...english, colorScheme: "dark" });
    expect(ctx?.preferences.colorScheme).toBe("dark");
    expect(() => Object.assign(ctx as object, { preferences: english })).toThrow(TypeError);
  });

  it("lets a plugin fall back to a Button where the core doesn't support Pressable (§21)", async () => {
    const draws = async (features: string[]) => {
      let pressable = false;
      const host = Object.assign(fakeHost(), { features });
      const expanded = () =>
        pressable ? (
          <Pressable accessibilityLabel="Go" onPress={() => {}}>
            <Text value="Go" />
          </Pressable>
        ) : (
          <Button label="Go" onPress={() => {}} />
        );
      const onLoad = (ctx: { supports(feature: string): boolean }) => {
        pressable = ctx.supports("component.Pressable");
      };
      await createPlugin({ expanded, onLoad }, fakeTimers().timers).onLoad(host);
      return (host.frames[0]?.slots.expanded as { type: string } | undefined)?.type;
    };
    expect(await draws(["component.Pressable"])).toBe("Pressable");
    expect(await draws([])).toBe("Button");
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

  it("names the slot and the component path in an error its render throws (§16)", async () => {
    function Page(): null {
      throw new Error("bad");
    }
    const plugin = createPlugin({ expanded: Page }, fakeTimers().timers);
    await expect(plugin.onLoad(fakeHost())).rejects.toThrow(new Error("bad (in <Page>, expanded)"));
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

describe("hot reload keeps keyed stores (§16)", () => {
  it("answers onUnload with each keyed store's value, read before onUnload runs, and none of the unkeyed ones", async () => {
    const count = store(1, { key: "reload.count" });
    const unkeyed = store("left");
    const plugin = createPlugin({ expanded: () => null, onUnload: () => count.set(99) }, fakeTimers().timers);
    await plugin.onLoad(fakeHost());
    count.set(7);
    unkeyed.set("changed");
    const kept = await plugin.onUnload();
    expect(kept).toMatchObject({ "reload.count": 7 });
    expect(Object.values(kept)).not.toContain("changed");
  });

  it("leaves out a value JSON can't hold, so the next copy starts that store from its initial value", async () => {
    store(10n, { key: "reload.bigint" });
    store(undefined, { key: "reload.undefined" });
    store({ when: "now" }, { key: "reload.object" });
    const kept = await createPlugin({ expanded: () => null }, fakeTimers().timers).onUnload();
    expect(kept).not.toHaveProperty("reload.bigint");
    expect(kept).not.toHaveProperty("reload.undefined");
    expect(kept["reload.object"]).toEqual({ when: "now" });
  });

  it("gives each keyed store the value the last copy had before onLoad and the first frame, ignoring unknown keys", async () => {
    const level = store(1, { key: "reload.level" });
    const name = store("initial", { key: "reload.name" });
    const seen: number[] = [];
    const host = Object.assign(fakeHost(), { stores: { "reload.level": 5, "reload.gone": true } });
    const plugin = createPlugin(
      { expanded: () => <Text value={String(useStore(level))} />, onLoad: () => void seen.push(level.get()) },
      fakeTimers().timers,
    );
    await plugin.onLoad(host);
    expect(seen).toEqual([5]);
    expect(host.frames[0]?.slots.expanded).toMatchObject({ props: { value: "5" } });
    expect(name.get()).toBe("initial");
  });
});

describe("mount and unmount", () => {
  const counted = (calls: string[]) => () => {
    useEffect(() => {
      calls.push("start");
      return () => calls.push("cleanup");
    }, []);
    return <Text value={String(useStore(shown))} />;
  };
  const shown = store(0);

  it("unmount runs the slot's cleanups; mount renders it afresh in a frame of its own", async () => {
    const calls: string[] = [];
    const host = fakeHost();
    const fake = fakeTimers();
    const plugin = createPlugin({ expanded: counted(calls), compact: { leading: () => <Text value="c" /> } }, fake.timers);
    await plugin.onLoad(host);
    plugin.unmount("expanded");
    expect(calls).toEqual(["start", "cleanup"]);
    plugin.mount("expanded");
    fake.nextTask();
    expect(calls).toEqual(["start", "cleanup", "start"]);
    expect(host.frames[1]).toEqual({ revision: 2, slots: { expanded: { type: "Text", props: { value: "0" } } } });
  });

  it("mount of a slot still mounted sends its tree again, for a core that dropped it while hidden", async () => {
    const calls: string[] = [];
    const host = fakeHost();
    const fake = fakeTimers();
    const plugin = createPlugin({ expanded: counted(calls) }, fake.timers);
    await plugin.onLoad(host);
    plugin.mount("expanded");
    fake.nextTask();
    expect(calls).toEqual(["start"]);
    expect(host.frames.map((f) => f.slots)).toEqual([
      { expanded: { type: "Text", props: { value: "0" } } },
      { expanded: { type: "Text", props: { value: "0" } } },
    ]);
  });

  it("sends nothing for an unmounted slot, even a render it asked for before", async () => {
    const host = fakeHost();
    const fake = fakeTimers();
    const plugin = createPlugin({ expanded: counted([]) }, fake.timers);
    await plugin.onLoad(host);
    shown.set((n) => n + 1);
    plugin.unmount("expanded");
    fake.nextTask();
    shown.set((n) => n + 1);
    expect(fake.tasks).toHaveLength(0);
    expect(host.frames).toHaveLength(1);
  });

  it("ignores a slot the definition lacks, a second unmount, and a mount before onLoad finished", async () => {
    const host = fakeHost();
    const fake = fakeTimers();
    const plugin = createPlugin({ expanded: counted([]) }, fake.timers);
    plugin.mount("expanded");
    expect(fake.tasks).toHaveLength(0);
    await plugin.onLoad(host);
    plugin.mount("compactLeading");
    plugin.unmount("compactTrailing");
    plugin.unmount("expanded");
    plugin.unmount("expanded");
    expect(fake.tasks).toHaveLength(0);
    expect(host.frames).toHaveLength(1);
  });

  it("lets an unmounted slot's handlers expire like any the tree stopped holding", async () => {
    const fake = fakeTimers();
    const plugin = createPlugin(
      { expanded: () => <Button label="Go" onPress={() => {}} />, compact: { leading: counted([]) } },
      fake.timers,
    );
    await plugin.onLoad(fakeHost());
    plugin.unmount("expanded");
    for (let i = 0; i < 2; i++) {
      shown.set((n) => n + 1);
      fake.nextTask();
    }
    expect(plugin.dispatch({ revision: 3, handler: "3.1", value: null })).toBe(true);
    shown.set((n) => n + 1);
    fake.nextTask();
    expect(plugin.dispatch({ revision: 4, handler: "3.1", value: null })).toBe(false);
  });

  it("onUnload unmounts only the slots still mounted", async () => {
    const calls: string[] = [];
    const plugin = createPlugin({ expanded: counted(calls), onUnload: () => void calls.push("onUnload") }, fakeTimers().timers);
    await plugin.onLoad(fakeHost());
    plugin.unmount("expanded");
    await plugin.onUnload();
    expect(calls).toEqual(["start", "cleanup", "onUnload"]);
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

  it("reaches the core at load, through notch.set*, before onLoad, so the plugin's own set* calls merge over it", async () => {
    const warn = quiet();
    const { host, calls } = fake();
    const appearance = { cornerRadius: { compact: { bottom: 10 } }, background: "#101010" };
    const plugin = createPlugin(
      {
        expanded: () => null,
        compactSize: "small",
        expandedSize: { width: 360, height: 96 },
        appearance,
        onLoad: () => void host.call("notch.setAppearance", { background: "#202020" }),
      },
      fakeTimers().timers,
    );
    await plugin.onLoad(host);
    expect(calls).toEqual([
      ["notch.setCompactSize", "small"],
      ["notch.setExpandedSize", { width: 360, height: 96 }],
      ["notch.setAppearance", appearance],
      ["notch.setAppearance", { background: "#202020" }],
    ]);
    expect(warn).not.toHaveBeenCalled();
  });

  it("sends none of them that it leaves out", async () => {
    const { host, calls } = fake();
    await createPlugin({ expanded: () => null, expandedSize: "large" }, fakeTimers().timers).onLoad(host);
    expect(calls).toEqual([["notch.setExpandedSize", "large"]]);
  });

  it("ignores a host that refuses them, as the test host does, and fails the load for an invalid size", async () => {
    const refusing = fake();
    refusing.reject("notch.setCompactSize", "TypeError");
    const host = fakeHost();
    await createPlugin({ expanded: () => null, compactSize: "small" }, fakeTimers().timers).onLoad(refusing.host);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const invalid = createPlugin({ expanded: () => null, compactSize: "huge" as "small" }, fakeTimers().timers);
    await expect(invalid.onLoad(host)).rejects.toThrow(
      'notch.setCompactSize takes "small", "medium", "large" or { width } in points; got "huge".',
    );
    expect(host.frames).toEqual([]);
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
