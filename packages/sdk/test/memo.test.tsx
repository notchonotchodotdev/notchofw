import { describe, expect, it } from "vitest";
import { Button, Stack, Text } from "../src/components.ts";
import { createContext, useContext } from "../src/context.ts";
import type { Child } from "../src/element.ts";
import { useEffect, useState } from "../src/hooks.ts";
import { memo, Root } from "../src/reconciler.ts";
import { store, useStore } from "../src/stores.ts";

// memo (T-1110p): a component whose props are unchanged keeps its nodes instead of rendering again (§11.8).

/** A root over `ui`, its handlers by id, and a way to press one by its button's label. */
function slot(ui: () => Child) {
  const handlers = new Map<string, () => void>();
  const ids = (handler: unknown) => {
    const id = [...handlers].find(([, h]) => h === handler)?.[0] ?? `h${handlers.size}`;
    handlers.set(id, handler as () => void);
    return id;
  };
  let updates = 0;
  const root = new Root(ui as never, ids, () => updates++);
  return {
    root,
    handlers,
    get updates() {
      return updates;
    },
    render: () => root.render(),
  };
}

/** Each render of a counted component, by its label. */
const renders: string[] = [];
const count = (label: string) => renders.filter((r) => r === label).length;

function Row({ label }: { label: string }) {
  renders.push(label);
  return <Text value={label} />;
}

describe("memo", () => {
  it("keeps the nodes of a child whose props are unchanged when its parent renders again", () => {
    renders.length = 0;
    const MemoRow = memo(Row);
    let setTick: (n: number) => void = () => {};
    function List() {
      const [tick, set] = useState(0);
      setTick = set;
      return (
        <Stack>
          <Text value={`tick ${tick}`} />
          <MemoRow label="a" />
          <Row label="b" />
        </Stack>
      );
    }
    const s = slot(() => <List />);
    const first = s.render();
    setTick(1);
    const second = s.render();
    expect(count("a")).toBe(1);
    expect(count("b")).toBe(2);
    expect(second?.children?.[1]).toBe(first?.children?.[1]);
    expect(second?.children?.[0]?.props).toEqual({ value: "tick 1" });
  });

  it("renders again when a prop changes (Object.is), and when a prop is added or removed", () => {
    renders.length = 0;
    const MemoRow = memo(({ label, extra }: { label: string; extra?: number }) => {
      renders.push(label);
      return <Text value={`${label}${extra ?? ""}`} />;
    });
    const view: { props: { label: string; extra?: number } } = { props: { label: "a" } };
    const s = slot(() => <MemoRow {...view.props} />);
    s.render();
    view.props = { label: "a" };
    s.render();
    expect(count("a")).toBe(1);
    view.props = { label: "b" };
    expect(s.render()?.props).toEqual({ value: "b" });
    view.props = { label: "b", extra: 1 };
    expect(s.render()?.props).toEqual({ value: "b1" });
    view.props = { label: "b" };
    expect(s.render()?.props).toEqual({ value: "b" });
    expect(count("b")).toBe(3);
    // NaN is the same as NaN, as Object.is says.
    view.props = { label: "c", extra: Number.NaN };
    s.render();
    s.render();
    expect(count("c")).toBe(1);
  });

  it("renders again on its own state change, keeping its hook state", () => {
    renders.length = 0;
    const Counter = memo(() => {
      const [n, setN] = useState(0);
      renders.push("counter");
      return <Button label={`n ${n}`} onPress={() => setN(n + 1)} />;
    });
    function Parent() {
      return (
        <Stack>
          <Counter />
        </Stack>
      );
    }
    const s = slot(() => <Parent />);
    s.render();
    s.handlers.get("h0")?.();
    expect(s.updates).toBe(1);
    expect(s.render()?.children?.[0]?.props).toEqual({ label: "n 1" });
    expect(count("counter")).toBe(2);
  });

  it("renders a dirty descendant of a memo component that kept its props, and not its clean siblings", () => {
    renders.length = 0;
    let bump: () => void = () => {};
    function Inner() {
      const [n, setN] = useState(0);
      bump = () => setN((x) => x + 1);
      renders.push("inner");
      return <Text value={`inner ${n}`} />;
    }
    const Outer = memo(() => {
      renders.push("outer");
      return (
        <Stack>
          <Inner />
          <Row label="sibling" />
        </Stack>
      );
    });
    let setTop: (n: number) => void = () => {};
    function Top() {
      const [top, set] = useState(0);
      setTop = set;
      return (
        <Stack>
          <Text value={`top ${top}`} />
          <Outer />
        </Stack>
      );
    }
    const s = slot(() => <Top />);
    s.render();
    bump();
    const tree = s.render();
    expect(tree?.children?.[1]?.children?.[0]?.props).toEqual({ value: "inner 1" });
    expect([count("outer"), count("inner"), count("sibling")]).toEqual([1, 2, 1]);
    // The handlers a kept subtree holds stay in the slot's tree.
    setTop(1);
    s.render();
    expect([count("outer"), count("inner"), count("sibling")]).toEqual([1, 2, 1]);
  });

  it("renders again when a context value it is under changes (Object.is), and not when it stays", () => {
    renders.length = 0;
    const Theme = createContext("dark");
    const Reader = memo(() => {
      renders.push("reader");
      return <Text value={useContext(Theme)} />;
    });
    const view = { theme: "light", other: 0 };
    const s = slot(() => (
      <Stack>
        <Text value={String(view.other)} />
        <Theme.Provider value={view.theme}>
          <Reader />
        </Theme.Provider>
      </Stack>
    ));
    s.render();
    view.other = 1;
    s.render();
    expect(count("reader")).toBe(1);
    view.theme = "dim";
    expect(s.render()?.children?.[1]?.props).toEqual({ value: "dim" });
    expect(count("reader")).toBe(2);
  });

  it("renders again under a changed context value however deep, through components that aren't memo", () => {
    const Theme = createContext("dark");
    const Reader = memo(() => <Text value={useContext(Theme)} />);
    function Between() {
      return (
        <Stack>
          <Reader />
        </Stack>
      );
    }
    const view = { theme: "light" };
    const s = slot(() => (
      <Theme.Provider value={view.theme}>
        <Between />
      </Theme.Provider>
    ));
    s.render();
    view.theme = "dim";
    expect(s.render()?.children?.[0]?.props).toEqual({ value: "dim" });
  });

  it("uses a custom areEqual: true keeps the nodes, false renders", () => {
    renders.length = 0;
    const ByLength = memo(Row, (before, after) => before.label.length === after.label.length);
    const view = { label: "aa" };
    const s = slot(() => <ByLength label={view.label} />);
    s.render();
    view.label = "bb";
    expect(s.render()?.props).toEqual({ value: "aa" });
    view.label = "ccc";
    expect(s.render()?.props).toEqual({ value: "ccc" });
    expect(renders).toEqual(["aa", "ccc"]);
  });

  it("mounts afresh when its key changes, running its effects again", () => {
    renders.length = 0;
    const events: string[] = [];
    const Keyed = memo(({ label }: { label: string }) => {
      useEffect(() => {
        events.push(`mount ${label}`);
        return () => events.push(`unmount ${label}`);
      }, [label]);
      renders.push(label);
      return <Text value={label} />;
    });
    const view = { key: "1" };
    const s = slot(() => <Keyed key={view.key} label="a" />);
    s.render();
    s.render();
    view.key = "2";
    s.render();
    expect(renders).toEqual(["a", "a"]);
    expect(events).toEqual(["mount a", "unmount a", "mount a"]);
  });

  it("keeps its handlers alive in the slot while it keeps its nodes, and names its component in errors", () => {
    const pressed: string[] = [];
    const Pressing = memo(function Pressing() {
      return <Button label="go" onPress={() => pressed.push("go")} />;
    });
    expect(Pressing.name).toBe("Pressing");
    const seen: unknown[] = [];
    const root = new Root(
      (() => (
        <Stack>
          <Pressing />
        </Stack>
      )) as never,
      (handler) => {
        seen.push(handler);
        return "h";
      },
    );
    root.render();
    root.render();
    expect(seen).toHaveLength(2);
    expect(seen[1]).toBe(seen[0]);
    const Throws = memo(function Broken(): Child {
      throw new Error("boom");
    });
    expect(() =>
      new Root(
        () => <Throws />,
        () => "h",
        () => {},
        "expanded",
      ).render(),
    ).toThrow("boom (in <Broken> < <Anonymous>, expanded)");
  });

  it("is a no-op for the effects of a kept component, which run only when it renders", () => {
    const events: string[] = [];
    const Effects = memo(() => {
      useEffect(() => {
        events.push("effect");
      });
      return <Text value="x" />;
    });
    const s = slot(() => <Effects />);
    s.render();
    s.render();
    expect(events).toEqual(["effect"]);
  });

  it("renders again when a store it reads changes", () => {
    const value = store(1);
    const Reader = memo(() => <Text value={String(useStore(value))} />);
    const s = slot(() => (
      <Stack>
        <Reader />
      </Stack>
    ));
    s.render();
    value.set(2);
    expect(s.updates).toBe(1);
    expect(s.render()?.children?.[0]?.props).toEqual({ value: "2" });
  });

  it("renders only the row that changed in a list of 1,000 memo rows (the win: 1 render, not 1,000)", () => {
    renders.length = 0;
    const MemoRow = memo(Row);
    let setPicked: (n: number) => void = () => {};
    function Rows() {
      const [picked, set] = useState(0);
      setPicked = set;
      return (
        <Stack>
          {Array.from({ length: 1000 }, (_, i) => (
            <MemoRow key={String(i)} label={i === picked ? "picked" : `row ${i}`} />
          ))}
        </Stack>
      );
    }
    const s = slot(() => <Rows />);
    s.render();
    renders.length = 0;
    setPicked(1);
    s.render();
    expect(renders).toEqual(["row 0", "picked"]);
  });
});
