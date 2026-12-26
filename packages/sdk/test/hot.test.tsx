import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Stack, Text } from "../src/components.ts";
import type { Child } from "../src/element.ts";
import { jsx } from "../src/element.ts";
import { useEffect, useMemo, useReducer, useRef, useState } from "../src/hooks.ts";
import { HOT_BUILD, HOT_STATE, REFRESH_BANNER, SIGNATURE, signatureOf } from "../src/hot.ts";
import { createPlugin, type PluginDefinition } from "../src/plugin.ts";
import { memo } from "../src/reconciler.ts";
import { store, useStore as useStoreOf } from "../src/stores.ts";
import { fakeHost, fakeTimers } from "./fake-host.ts";

const flags = globalThis as Record<string, unknown>;
// The tests stand for a development build, which the banner marks hot, unless one says otherwise.
beforeEach(() => {
  flags[HOT_BUILD] = true;
});
afterEach(() => {
  delete flags[HOT_BUILD];
  vi.restoreAllMocks();
});

/** `fn` with the signature a development build gives it, as React Fast Refresh does (`$RefreshSig$`). */
function signed<T extends object>(fn: T, key: string, hooks?: () => unknown[], forceReset = false): T {
  return Object.assign(fn, { [SIGNATURE]: { key, forceReset, getCustomHooks: hooks } });
}

/** Loads `definition`, given the keyed stores a last copy kept, and returns what it rendered and how to unload it. */
async function load(definition: PluginDefinition, stores?: Record<string, unknown>) {
  const fake = fakeHost();
  const timers = fakeTimers();
  const plugin = createPlugin(definition, timers.timers);
  await plugin.onLoad(stores === undefined ? fake.host : { ...fake.host, stores });
  /** The expanded slot's texts in its latest frame. */
  const texts = () => {
    const found: string[] = [];
    const walk = (node: unknown) => {
      const { type, props, children } = node as { type: string; props: { value?: string }; children?: unknown[] };
      if (type === "Text") found.push(props.value as string);
      for (const child of children ?? []) walk(child);
    };
    const latest = fake.frames.findLast((frame) => frame.slots.expanded !== undefined);
    if (latest?.slots.expanded) walk(latest.slots.expanded);
    return found;
  };
  /** Runs the batched render a state change asked for. */
  const flush = () => {
    while (timers.tasks.length > 0) timers.nextTask();
  };
  return { plugin, texts, flush, unload: () => plugin.onUnload() };
}

/** A component's setters, captured while it renders, to change its state from a test. */
const setters = new Map<string, (value: unknown) => void>();

describe("hot reload keeps hook state (spec §16, ADR 0029)", () => {
  it("keeps useState, useReducer and useRef by component path and signature, and runs effects again", async () => {
    const effects: string[] = [];
    const counter = (version: string) =>
      signed(function Counter(): Child {
        const [count, setCount] = useState(0);
        const [total, add] = useReducer((sum: number, by: number) => sum + by, 100);
        const ref = useRef("first");
        const doubled = useMemo(() => count * 2, [count]);
        useEffect(() => {
          effects.push(`effect ${version}`);
        }, []);
        setters.set("count", setCount as (value: unknown) => void);
        setters.set("add", add as (value: unknown) => void);
        setters.set("ref", (value) => {
          ref.current = value as string;
        });
        return <Text value={`${version} ${count} ${total} ${ref.current} ${doubled}`} />;
      }, "hooks-v1");
    const first = await load({ expanded: counter("v1") });
    setters.get("count")?.(3);
    setters.get("add")?.(5);
    setters.get("ref")?.("second");
    first.flush();
    expect(first.texts()).toEqual(["v1 3 105 second 6"]);
    const kept = await first.unload();

    const second = await load({ expanded: counter("v2") }, kept);
    expect(second.texts()).toEqual(["v2 3 105 second 6"]);
    expect(effects).toEqual(["effect v1", "effect v2"]);
  });

  it("puts the state under its own key beside the keyed stores, and starts afresh without it", async () => {
    const level = store(1, { key: "hot.level" });
    const Counter = signed(function Counter(): Child {
      const [count, setCount] = useState(0);
      useEffect(() => {}, []);
      setters.set("count", setCount as (value: unknown) => void);
      return <Text value={String(count)} />;
    }, "plain");
    const App = () => (
      <Stack>
        <Text value="count" />
        {jsx(Counter, {})}
      </Stack>
    );
    const first = await load({ expanded: App });
    setters.get("count")?.(2);
    level.set(4);
    first.flush();
    const kept = await first.unload();
    // The path: the slot and root, then each child's name and place among its siblings (ADR 0029).
    const saved = { signature: "plain", hooks: [{ kind: "useState", value: 2 }, { kind: "useEffect" }] };
    expect(kept).toEqual({ "hot.level": 4, [HOT_STATE]: { v: 1, components: { "expanded/App/Stack#/Counter#1.": saved } } });
    // A hot restart hands the next copy nothing.
    expect((await load({ expanded: App })).texts()).toEqual(["count", "0"]);
  });

  it("resets a component whose signature changed, and its children, but not its siblings", async () => {
    const Leaf = signed(function Leaf({ name }: { name: string }): Child {
      const [n, set] = useState(0);
      setters.set(name, set as (value: unknown) => void);
      return <Text value={`${name} ${n}`} />;
    }, "leaf");
    const parent = (signature: string) =>
      signed(function Parent(): Child {
        const [p, set] = useState(0);
        setters.set("parent", set as (value: unknown) => void);
        return (
          <Stack>
            <Text value={`parent ${p}`} />
            <Leaf name="child" />
          </Stack>
        );
      }, signature);
    const app = (signature: string) => {
      const Parent = parent(signature);
      return () => (
        <Stack>
          {jsx(Parent, {})}
          <Leaf name="sibling" />
        </Stack>
      );
    };
    const first = await load({ expanded: app("parent-v1") });
    for (const name of ["parent", "child", "sibling"]) setters.get(name)?.(1);
    first.flush();
    expect(first.texts()).toEqual(["parent 1", "child 1", "sibling 1"]);
    const kept = await first.unload();

    expect((await load({ expanded: app("parent-v2") }, kept)).texts()).toEqual(["parent 0", "child 0", "sibling 1"]);
    expect((await load({ expanded: app("parent-v1") }, kept)).texts()).toEqual(["parent 1", "child 1", "sibling 1"]);
  });

  it("follows keyed children by key, so reordered ones keep their own state", async () => {
    const Item = signed(function Item({ id }: { id: string }): Child {
      const [n, set] = useState(0);
      setters.set(id, set as (value: unknown) => void);
      return <Text value={`${id} ${n}`} />;
    }, "item");
    const list = (ids: string[]) => () => <Stack>{ids.map((id) => jsx(Item, { id }, id))}</Stack>;
    const first = await load({ expanded: list(["a", "b"]) });
    setters.get("a")?.(1);
    setters.get("b")?.(2);
    first.flush();
    const kept = await first.unload();
    expect((await load({ expanded: list(["b", "a", "c"]) }, kept)).texts()).toEqual(["b 2", "a 1", "c 0"]);
  });

  it("forgets a removed component, and one that comes back after the first render starts afresh", async () => {
    const visible = store(true);
    const Panel = signed(function Panel(): Child {
      const [n, set] = useState(0);
      setters.set("panel", set as (value: unknown) => void);
      return <Text value={`panel ${n}`} />;
    }, "panel");
    const App = () => <Stack>{useStoreOf(visible) ? jsx(Panel, {}) : <Text value="none" />}</Stack>;
    const first = await load({ expanded: App });
    setters.get("panel")?.(5);
    first.flush();
    const kept = await first.unload();

    visible.set(false);
    const removed = await load({ expanded: App }, kept);
    expect(removed.texts()).toEqual(["none"]);
    expect((await removed.unload())[HOT_STATE]).toBeUndefined();

    const back = await load({ expanded: App }, kept);
    expect(back.texts()).toEqual(["none"]);
    visible.set(true);
    back.flush();
    expect(back.texts()).toEqual(["panel 0"]);
    expect((await load({ expanded: App }, kept)).texts()).toEqual(["panel 5"]);
  });

  it("restores a hook only where the same kind is at its position, without build signatures", async () => {
    const before = function Same() {
      const [a, setA] = useState("kept");
      const [b, setB] = useState("changed");
      setters.set("a", setA as (value: unknown) => void);
      setters.set("b", setB as (value: unknown) => void);
      return <Text value={`${a} ${b}`} />;
    };
    const first = await load({ expanded: before });
    setters.get("a")?.("A");
    setters.get("b")?.("B");
    first.flush();
    const kept = await first.unload();
    const after = function Same() {
      const [a] = useState("kept");
      const ref = useRef("fresh");
      return <Text value={`${a} ${ref.current}`} />;
    };
    expect((await load({ expanded: after }, kept)).texts()).toEqual(["A fresh"]);
  });

  it("keeps undefined and plain data, and resets what JSON can't hold, with a notice", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    class Point {
      x = 1;
    }
    const shared = { same: true };
    const cycle: Record<string, unknown> = {};
    cycle.self = cycle;
    const values: [string, unknown][] = [
      ["undefined", undefined],
      ["plain", { list: [1, "two", null, true], nested: { deep: [] }, bare: Object.create(null), twice: [shared, shared] }],
      ["function", () => 1],
      ["class", new Point()],
      ["date", new Date(0)],
      ["map", new Map()],
      ["bigint", 1n],
      ["nan", Number.NaN],
      ["symbol", Symbol("s")],
      ["cycle", cycle],
      ["hole", new Array(2)],
      ["inner undefined", { a: undefined }],
      ["mixed", { ok: 1, bad: new Map() }],
    ];
    const Holder = signed(function Holder(): Child {
      const states = values.map(([name, value]) => {
        const [state, set] = useState<unknown>("initial");
        setters.set(name, set as (value: unknown) => void);
        return state === value || (typeof value === "object" && state !== "initial") ? name : "initial";
      });
      return <Text value={states.join(",")} />;
    }, "holder");
    const first = await load({ expanded: Holder });
    for (const [name, value] of values) setters.get(name)?.(() => value);
    first.flush();
    const kept = await first.unload();
    const restored = await load({ expanded: Holder }, JSON.parse(JSON.stringify(kept)));
    const names = (restored.texts()[0] as string).split(",");
    expect(names.slice(0, 2)).toEqual(["undefined", "plain"]);
    expect(names.slice(2)).toEqual(Array(11).fill("initial"));
    expect(warn).toHaveBeenCalledTimes(11);
    // A value left out keeps its hook's place and kind.
    const holder = (kept[HOT_STATE] as { components: Record<string, { hooks: unknown[] }> }).components["expanded/Holder"];
    expect(holder?.hooks[2]).toEqual({ kind: "useState" });
    expect(warn).toHaveBeenCalledWith(
      "Hot reload: <Holder>'s useState (hook 3) holds a value JSON can't (a function, a class instance, a Map, a BigInt, a cycle…), so it starts from its initial value.",
    );
  });

  it("names an anonymous component in the notice", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const [Anonymous] = [
      () => {
        useState(() => new Map());
        return null;
      },
    ];
    await (await load({ expanded: Anonymous as () => Child })).unload();
    expect(warn).toHaveBeenCalledWith(expect.stringMatching(/^Hot reload: <Anonymous>'s useState \(hook 1\)/));
  });

  it("starts afresh, with a notice, when restoring the state makes a render throw", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const Strict = signed(function Strict(): Child {
      const [items, set] = useState<string[]>([]);
      setters.set("items", set as (value: unknown) => void);
      if (items.length > 0 && typeof items[0] !== "string") throw new Error("not a string");
      return <Text value={`items ${items.length}`} />;
    }, "strict");
    const restored = await load(
      { expanded: Strict },
      { [HOT_STATE]: { v: 1, components: { "expanded/Strict": { signature: "strict", hooks: [{ kind: "useState", value: [1] }] } } } },
    );
    expect(restored.texts()).toEqual(["items 0"]);
    expect(warn).toHaveBeenCalledWith(
      "Hot reload couldn't restore the components' state (not a string (in <Strict>, expanded)), so they start afresh, as after a hot restart.",
    );
  });

  it("still fails a load whose render throws without restored state", async () => {
    const Broken = () => {
      throw new Error("broken");
    };
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    await expect(load({ expanded: Broken })).rejects.toThrow("broken");
    expect(warn).not.toHaveBeenCalled();
    await expect(load({ expanded: Broken }, { [HOT_STATE]: { v: 1, components: {} } })).rejects.toThrow("broken");
  });

  it("ignores saved state of another format", async () => {
    const Counter = signed(function Counter(): Child {
      const [n] = useState(0);
      return <Text value={String(n)} />;
    }, "c");
    const saved = { "expanded/Counter": { signature: "c", hooks: [{ kind: "useState", value: 4 }] } };
    for (const state of [null, 7, { v: 2, components: saved }, { v: 1 }, { v: 1, components: [] }, { v: 1, components: null }]) {
      expect((await load({ expanded: Counter }, { [HOT_STATE]: state })).texts()).toEqual(["0"]);
    }
    expect((await load({ expanded: Counter }, { [HOT_STATE]: { v: 1, components: saved } })).texts()).toEqual(["4"]);
  });

  it("never restores a component whose signature can't be compared, then or now", async () => {
    const Forced = signed(
      function Forced(): Child {
        const [n] = useState(0);
        return <Text value={String(n)} />;
      },
      "f",
      undefined,
      true,
    );
    const saved = {
      [HOT_STATE]: { v: 1, components: { "expanded/Forced": { signature: null, hooks: [{ kind: "useState", value: 4 }] } } },
    };
    expect((await load({ expanded: Forced }, saved)).texts()).toEqual(["0"]);
  });

  it("keeps a memo component's state, compared by the signature of the component it wraps", async () => {
    const inner = (signature: string) =>
      signed(function Shown({ label }: { label: string }): Child {
        const [n, set] = useState(0);
        setters.set("memo", set as (value: unknown) => void);
        return <Text value={`${label} ${n}`} />;
      }, signature);
    const app = (signature: string) => {
      const Shown = memo(inner(signature));
      return () => <Stack>{jsx(Shown, { label: "memo" })}</Stack>;
    };
    const first = await load({ expanded: app("v1") });
    setters.get("memo")?.(3);
    first.flush();
    expect(first.texts()).toEqual(["memo 3"]);
    const kept = await first.unload();
    expect((await load({ expanded: app("v1") }, kept)).texts()).toEqual(["memo 3"]);
    expect((await load({ expanded: app("v2") }, kept)).texts()).toEqual(["memo 0"]);
    // A build that signs the memo itself wins over the component it wraps.
    const own = memo(inner("v1"));
    (own as unknown as Record<string, unknown>)[SIGNATURE] = { key: "own", forceReset: false };
    expect(signatureOf(own)).toBe("own");
  });

  it("saves nothing for components without hooks", async () => {
    const kept = await (
      await load({
        expanded: () => (
          <Stack>
            {jsx(
              () => (
                <Text value="x" />
              ),
              {},
            )}
          </Stack>
        ),
      })
    ).unload();
    expect(kept).not.toHaveProperty(HOT_STATE);
  });

  it("saves no component state, and warns of none, in a build that isn't hot (an installed plugin)", async () => {
    delete flags[HOT_BUILD];
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const Holder = signed(function Holder(): Child {
      useState(() => () => {});
      useState(1);
      return <Text value="x" />;
    }, "holder");
    const kept = await (await load({ expanded: Holder })).unload();
    expect(kept).not.toHaveProperty(HOT_STATE);
    expect(warn).not.toHaveBeenCalled();
  });

  it("refuses a store key hot reload keeps for itself", () => {
    expect(() => store(1, { key: HOT_STATE })).toThrow(`The store key "${HOT_STATE}" is notcho's: start keys with anything but $notcho.`);
  });
});

describe("REFRESH_BANNER", () => {
  it("defines the Fast Refresh functions a development bundle calls, which sign each component as signatureOf reads it", () => {
    delete flags[HOT_BUILD];
    const [sig, reg] = new Function(`${REFRESH_BANNER}\nreturn [$RefreshSig$, $RefreshReg$];`)() as [
      () => (type?: unknown, key?: string, force?: boolean, hooks?: () => unknown[]) => unknown,
      (type: unknown, id: string) => void,
    ];
    const useCustom = () => {};
    const Counter = () => null;
    const sign = sig();
    expect(sign()).toBeUndefined(); // called with nothing while the component renders
    sign(useCustom, "custom");
    expect(sign(Counter, "abc", false, () => [useCustom])).toBe(Counter);
    expect(reg(Counter, "src/index.tsx:Counter")).toBeUndefined();
    expect(signatureOf(Counter)).toBe("abc|custom");
    sig()(Counter, "abc", true);
    expect(signatureOf(Counter)).toBeNull();
    expect(() => sig()("not a function", "x")).not.toThrow();
    expect(flags[HOT_BUILD]).toBe(true);
  });
});

describe("signatureOf", () => {
  it("is the build's key and its custom hooks' keys, empty without one", () => {
    const useCustom = signed(() => {}, "custom");
    expect(
      signatureOf(
        signed(
          () => {},
          "a",
          () => [useCustom, () => {}],
        ),
      ),
    ).toBe("a|custom|");
    expect(signatureOf(() => {})).toBe("");
    expect(signatureOf("Stack")).toBe("");
  });

  it("reads a custom hook that isn't defined yet as one without a signature", () => {
    expect(
      signatureOf(
        signed(
          () => {},
          "a",
          () => [undefined],
        ),
      ),
    ).toBe("a|");
  });

  it("never matches when the build forces a reset or a custom hook can't be read", () => {
    expect(signatureOf(signed(() => {}, "a", undefined, true))).toBeNull();
    const failing = () => {
      throw new Error("not yet defined");
    };
    expect(signatureOf(signed(() => {}, "a", failing))).toBeNull();
    expect(
      signatureOf(
        signed(
          () => {},
          "a",
          () => [signed(() => {}, "b", undefined, true)],
        ),
      ),
    ).toBeNull();
  });

  it("stops at custom hooks nested deeper than any real one", () => {
    let hook = signed(() => {}, "bottom");
    for (let i = 0; i < 40; i++) {
      const inner = hook;
      hook = signed(
        () => {},
        `level ${i}`,
        () => [inner],
      );
    }
    expect(signatureOf(hook)).toBeNull();
  });
});
