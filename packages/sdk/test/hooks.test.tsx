import { describe, expect, it, vi } from "vitest";
import { Button, Stack, Text } from "../src/components.ts";
import type { Child } from "../src/element.ts";
import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "../src/hooks.ts";
import type { Node } from "../src/protocol.ts";
import { Root } from "../src/reconciler.ts";

const handlers = new Map<string, unknown>();
const ids = (fn: unknown) => {
  const id = `h${handlers.size + 1}`;
  handlers.set(id, fn);
  return id;
};
const press = (node: Node | null) => (handlers.get(node?.handlers?.onPress ?? "") as () => void)();
const text = (node: Node | null) => (node?.type === "Text" ? node.props.value : undefined);

describe("useState", () => {
  it("keeps state, updates it with a value or a function, and asks for a render", () => {
    let set: (v: number | ((n: number) => number)) => void = () => {};
    function Count() {
      const [n, setN] = useState(() => 1);
      set = setN;
      return <Text value={String(n)} />;
    }
    const onUpdate = vi.fn();
    const root = new Root(Count, ids, onUpdate);
    expect(text(root.render())).toBe("1");
    set(5);
    expect(onUpdate).toHaveBeenCalledTimes(1);
    expect(text(root.render())).toBe("5");
    set((n) => n + 1);
    expect(text(root.render())).toBe("6");
  });

  it("ignores a set to the same value", () => {
    let set: (v: string) => void = () => {};
    function Same() {
      const [v, setV] = useState("a");
      set = setV;
      return <Text value={v} />;
    }
    const onUpdate = vi.fn();
    new Root(Same, ids, onUpdate).render();
    set("a");
    expect(onUpdate).not.toHaveBeenCalled();
  });

  it("gives a stable setter", () => {
    const setters: unknown[] = [];
    function Stable() {
      setters.push(useState(0)[1]);
      return null;
    }
    const root = new Root(Stable, ids);
    root.render();
    root.render();
    expect(setters[0]).toBe(setters[1]);
  });

  it("runs handlers that set state", () => {
    function Toggle() {
      const [on, setOn] = useState(false);
      return <Button label={on ? "on" : "off"} onPress={() => setOn(!on)} />;
    }
    const root = new Root(Toggle, ids);
    press(root.render());
    expect(root.render()?.props).toEqual({ label: "on" });
  });

  it("makes a set after unmount a silent no-op", () => {
    let set: (v: number) => void = () => {};
    function Gone() {
      set = useState(0)[1];
      return null;
    }
    const onUpdate = vi.fn();
    const root = new Root(Gone, ids, onUpdate);
    root.render();
    root.unmount();
    expect(() => set(1)).not.toThrow();
    expect(onUpdate).not.toHaveBeenCalled();
  });
});

describe("useEffect", () => {
  it("still runs an effect whose render was thrown away by a sibling", () => {
    const ran: number[] = [];
    const state = { dep: 1, boom: false };
    function Effect() {
      useEffect(() => {
        ran.push(state.dep);
      }, [state.dep]);
      return null;
    }
    function Bad() {
      if (state.boom) throw new Error("bad");
      return null;
    }
    const root = new Root(
      () => (
        <Stack>
          <Effect />
          <Bad />
        </Stack>
      ),
      ids,
    );
    root.render();
    Object.assign(state, { dep: 2, boom: true });
    expect(() => root.render()).toThrow("bad");
    state.boom = false;
    root.render();
    root.render();
    expect(ran).toEqual([1, 2]);
  });

  it("runs once, not once per try, when its own child threw first", () => {
    const ran: number[] = [];
    const state = { boom: true };
    function Bad() {
      if (state.boom) throw new Error("bad");
      return null;
    }
    function Effect() {
      useEffect(() => {
        ran.push(1);
      }, []);
      return (
        <Stack>
          <Bad />
        </Stack>
      );
    }
    const root = new Root(Effect, ids);
    expect(() => root.render()).toThrow("bad");
    state.boom = false;
    root.render();
    expect(ran).toEqual([1]);
  });

  it("runs after the render, children first, and again only when deps change", () => {
    const log: string[] = [];
    function Child({ dep }: { dep: number }) {
      useEffect(() => {
        log.push(`child ${dep}`);
      }, [dep]);
      return null;
    }
    function Parent({ dep }: { dep: number }) {
      useEffect(() => {
        log.push(`parent ${dep}`);
      });
      return (
        <Stack>
          <Child dep={dep} />
        </Stack>
      );
    }
    const state = { dep: 1 };
    const root = new Root(() => <Parent dep={state.dep} />, ids);
    root.render();
    root.render();
    state.dep = 2;
    root.render();
    expect(log).toEqual(["child 1", "parent 1", "parent 1", "child 2", "parent 2"]);
  });

  it("runs once with empty deps, and cleans up on deps change and on unmount", () => {
    const log: string[] = [];
    const state = { dep: "a" };
    function Fx() {
      useEffect(() => {
        log.push("once");
      }, []);
      useEffect(() => {
        const dep = state.dep;
        log.push(`on ${dep}`);
        return () => log.push(`off ${dep}`);
      }, [state.dep]);
      return null;
    }
    const root = new Root(Fx, ids);
    root.render();
    root.render();
    state.dep = "b";
    root.render();
    root.unmount();
    expect(log).toEqual(["once", "on a", "off a", "on b", "off b"]);
  });

  it("ignores an effect's return value that is not a function", () => {
    const state = { n: 0 };
    function Odd() {
      useEffect(() => 5 as unknown, [state.n]);
      return null;
    }
    const root = new Root(Odd, ids);
    root.render();
    state.n = 1;
    expect(() => root.render()).not.toThrow();
    expect(() => root.unmount()).not.toThrow();
  });

  it("cleans up a removed child's effects", () => {
    const log: string[] = [];
    function Leaf() {
      useEffect(() => () => log.push("off"), []);
      return null;
    }
    const state = { show: true };
    const root = new Root(() => <Stack>{state.show && <Leaf />}</Stack>, ids);
    root.render();
    state.show = false;
    root.render();
    expect(log).toEqual(["off"]);
  });

  it("treats deps that change length as changed", () => {
    const runs = vi.fn();
    const state = { deps: [1] as unknown[] };
    function Fx() {
      useEffect(runs, state.deps);
      return null;
    }
    const root = new Root(Fx, ids);
    root.render();
    state.deps = [1, 2];
    root.render();
    state.deps = [1, 2];
    root.render();
    expect(runs).toHaveBeenCalledTimes(2);
    state.deps = undefined as unknown as unknown[];
    root.render();
    expect(runs).toHaveBeenCalledTimes(3);
  });

  it("re-renders when an effect sets state, without asking for another render", () => {
    function Load() {
      const [v, setV] = useState("loading");
      useEffect(() => setV("ready"), []);
      return <Text value={v} />;
    }
    const onUpdate = vi.fn();
    expect(text(new Root(Load, ids, onUpdate).render())).toBe("ready");
    expect(onUpdate).not.toHaveBeenCalled();
  });

  it("stops an effect that keeps setting state after 50 nested updates", () => {
    let renders = 0;
    function Loop() {
      const [n, setN] = useState(0);
      renders++;
      useEffect(() => setN(n + 1));
      return null;
    }
    expect(() => new Root(Loop, ids).render()).toThrow(
      "Loop updated its state more than 50 times in a row. An effect that sets state needs deps that stop changing.",
    );
    expect(renders).toBe(51);
  });
});

describe("useRef, useMemo and useCallback", () => {
  it("keep their value between renders until deps change", () => {
    const seen: unknown[][] = [];
    const state = { dep: 1 };
    function Memo() {
      const ref = useRef(0);
      ref.current++;
      const doubled = useMemo(() => ({ v: state.dep * 2 }), [state.dep]);
      const cb = useCallback(() => state.dep, [state.dep]);
      seen.push([ref, ref.current, doubled, cb]);
      return null;
    }
    const root = new Root(Memo, ids);
    root.render();
    root.render();
    state.dep = 2;
    root.render();
    const [first, second, third] = seen as [unknown[], unknown[], unknown[]];
    expect(second[0]).toBe(first[0]);
    expect(third[1]).toBe(3);
    expect(second[2]).toBe(first[2]);
    expect(second[3]).toBe(first[3]);
    expect(third[2]).toEqual({ v: 4 });
    expect(third[3]).not.toBe(first[3]);
  });
});

describe("rules of hooks", () => {
  it("rejects a hook outside a component", () => {
    expect(() => useState(0)).toThrow("useState can only be called inside a component while it renders.");
  });

  it("rejects a hook outside a component after a render threw", () => {
    function Throws(): Child {
      useRef(0);
      throw new Error("boom");
    }
    expect(() => new Root(Throws, ids).render()).toThrow("boom");
    expect(() => useRef(0)).toThrow("useRef can only be called inside a component");
  });

  it("names the component that calls hooks conditionally", () => {
    const state = { extra: false, swap: false };
    function Wobbly() {
      // biome-ignore lint/correctness/useHookAtTopLevel: breaks the rule on purpose to test the runtime check
      if (state.swap) useRef(0);
      // biome-ignore lint/correctness/useHookAtTopLevel: breaks the rule on purpose to test the runtime check
      else useState(0);
      // biome-ignore lint/correctness/useHookAtTopLevel: breaks the rule on purpose to test the runtime check
      if (state.extra) useState(1);
      return null;
    }
    const root = () => new Root(Wobbly, ids);
    const r1 = root();
    r1.render();
    state.extra = true;
    expect(() => r1.render()).toThrow(
      "Wobbly called more hooks than in its last render. Call hooks in the same order every render, never inside a condition or loop.",
    );
    const r2 = root();
    r2.render();
    state.extra = false;
    expect(() => r2.render()).toThrow("Wobbly called fewer hooks than in its last render.");
    const r3 = root();
    r3.render();
    state.swap = true;
    expect(() => r3.render()).toThrow("Wobbly called useRef where it called useState in its last render.");
  });

  it("names the hooks that swapped places", () => {
    const state = { swap: false };
    function Swaps() {
      // biome-ignore lint/correctness/useHookAtTopLevel: breaks the rule on purpose to test the runtime check
      if (state.swap) useMemo(() => 0, []);
      // biome-ignore lint/correctness/useHookAtTopLevel: breaks the rule on purpose to test the runtime check
      else useEffect(() => {});
      return null;
    }
    const root = new Root(Swaps, ids);
    root.render();
    state.swap = true;
    expect(() => root.render()).toThrow("Swaps called useMemo where it called useEffect in its last render.");
  });

  it("names an anonymous component", () => {
    const state = { extra: false };
    const root = new Root(() => {
      // biome-ignore lint/correctness/useHookAtTopLevel: breaks the rule on purpose to test the runtime check
      if (state.extra) useRef(0);
      return null;
    }, ids);
    root.render();
    state.extra = true;
    expect(() => root.render()).toThrow("A component called more hooks");
  });
});

describe("useReducer", () => {
  type Action = { type: "add"; by: number } | { type: "same" };
  const counter = (n: number, action: Action) => (action.type === "add" ? n + action.by : n);

  it("starts from the initial state, reduces actions, and asks for a render", () => {
    let send: (a: Action) => void = () => {};
    function Count() {
      const [n, dispatch] = useReducer(counter, 1);
      send = dispatch;
      return <Text value={String(n)} />;
    }
    const onUpdate = vi.fn();
    const root = new Root(Count, ids, onUpdate);
    expect(text(root.render())).toBe("1");
    send({ type: "add", by: 2 });
    expect(onUpdate).toHaveBeenCalledTimes(1);
    expect(text(root.render())).toBe("3");
  });

  it("starts from init(initialArg) when given init, calling it once", () => {
    const init = vi.fn((s: string) => s.length);
    let send: (a: Action) => void = () => {};
    function Count() {
      const [n, dispatch] = useReducer(counter, "abc", init);
      send = dispatch;
      return <Text value={String(n)} />;
    }
    const root = new Root(Count, ids, vi.fn());
    expect(text(root.render())).toBe("3");
    send({ type: "add", by: 1 });
    expect(text(root.render())).toBe("4");
    expect(init).toHaveBeenCalledTimes(1);
    expect(init).toHaveBeenCalledWith("abc");
  });

  it("keeps dispatch the same function, and reduces with the latest render's reducer", () => {
    const seen: unknown[] = [];
    let by = 1;
    function Count() {
      const [n, dispatch] = useReducer((s: number, _: null) => s + by, 0);
      seen.push(dispatch);
      return <Button label={String(n)} onPress={() => dispatch(null)} />;
    }
    const root = new Root(Count, ids, vi.fn());
    press(root.render());
    by = 10;
    press(root.render());
    expect(root.render()?.props).toEqual({ label: "11" });
    expect(new Set(seen).size).toBe(1);
  });

  it("does nothing when the reducer returns the same state", () => {
    let send: (a: Action) => void = () => {};
    function Count() {
      const [n, dispatch] = useReducer(counter, 1);
      send = dispatch;
      return <Text value={String(n)} />;
    }
    const onUpdate = vi.fn();
    new Root(Count, ids, onUpdate).render();
    send({ type: "same" });
    expect(onUpdate).not.toHaveBeenCalled();
  });

  it("ignores dispatch after unmount without calling the reducer", () => {
    const reducer = vi.fn(counter);
    let send: (a: Action) => void = () => {};
    function Count() {
      const [n, dispatch] = useReducer(reducer, 1);
      send = dispatch;
      return <Text value={String(n)} />;
    }
    const onUpdate = vi.fn();
    const root = new Root(Count, ids, onUpdate);
    root.render();
    root.unmount();
    send({ type: "add", by: 1 });
    expect(reducer).not.toHaveBeenCalled();
    expect(onUpdate).not.toHaveBeenCalled();
  });

  it("is an error to dispatch while rendering", () => {
    function Bad() {
      const [n, dispatch] = useReducer(counter, 1);
      dispatch({ type: "add", by: 1 });
      return <Text value={String(n)} />;
    }
    expect(() => new Root(Bad, ids).render()).toThrow("Bad set state while it rendered.");
  });

  it("is told apart from useState in hook-order errors", () => {
    let reduce = true;
    function Flip() {
      if (reduce) {
        // biome-ignore lint/correctness/useHookAtTopLevel: breaks the rule on purpose to test the runtime check
        useReducer(counter, 1);
      } else {
        // biome-ignore lint/correctness/useHookAtTopLevel: breaks the rule on purpose to test the runtime check
        useState(1);
      }
      return null;
    }
    const root = new Root(Flip, ids);
    root.render();
    reduce = false;
    expect(() => root.render()).toThrow("Flip called useState where it called useReducer in its last render.");
  });
});
