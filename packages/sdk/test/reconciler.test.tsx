import { Fragment } from "@notcho/sdk/jsx-runtime";
import { describe, expect, it } from "vitest";
import { List, Stack, Text } from "../src/components.ts";
import type { Child } from "../src/element.ts";
import { hookSlot, type Instance, Root } from "../src/reconciler.ts";

const ids = () => "h";
let created = 0;

/** A component that remembers when it was mounted (its hook state) and exposes its instance. */
const seen: Instance[] = [];
function Counter({ label }: { label: string }) {
  const state = hookSlot("test", (instance) => {
    seen.push(instance);
    return { born: ++created, instance };
  });
  return <Text value={`${label}:${state.born}`} />;
}

const texts = (child: Child, root?: Root): string[] => {
  const node = (root ?? new Root(() => child, ids)).render();
  const all: string[] = [];
  const walk = (n: typeof node) => {
    if (!n) return;
    if (n.type === "Text") all.push(n.props.value ?? "");
    n.children?.forEach(walk);
  };
  walk(node);
  return all;
};

/** A root whose output is whatever `view` currently holds. */
const slot = (initial: Child) => {
  const state = { view: initial };
  const root = new Root(() => state.view, ids);
  return { state, root, render: () => texts(null, root) };
};

describe("Root", () => {
  it("keeps hook state between renders at the same position", () => {
    created = 0;
    const s = slot(<Counter label="a" />);
    expect(s.render()).toEqual(["a:1"]);
    expect(s.render()).toEqual(["a:1"]);
    expect(seen.at(-1)?.hooks).toHaveLength(1);
  });

  it("resets state when another component type takes the same position", () => {
    created = 0;
    seen.length = 0;
    function Other() {
      return <Counter label="o" />;
    }
    const s = slot(
      <Stack>
        <Counter label="a" />
      </Stack>,
    );
    expect(s.render()).toEqual(["a:1"]);
    s.state.view = (
      <Stack>
        <Other />
      </Stack>
    );
    expect(s.render()).toEqual(["o:2"]);
    expect(seen[0]?.mounted).toBe(false);
    s.state.view = (
      <Stack>
        <Counter label="a" />
      </Stack>
    );
    expect(s.render()).toEqual(["a:3"]);
  });

  it("resets the state below a built-in component whose type changes", () => {
    created = 0;
    const s = slot(
      <Stack>
        <Counter label="a" />
      </Stack>,
    );
    expect(s.render()).toEqual(["a:1"]);
    s.state.view = (
      <List>
        <Counter label="a" />
      </List>
    );
    expect(s.render()).toEqual(["a:2"]);
  });

  it("keeps state with its key when keyed children reorder", () => {
    created = 0;
    const list = (keys: string[]) => (
      <Stack>
        {keys.map((k) => (
          <Counter key={k} label={k} />
        ))}
      </Stack>
    );
    const s = slot(list(["x", "y", "z"]));
    expect(s.render()).toEqual(["x:1", "y:2", "z:3"]);
    s.state.view = list(["z", "x", "y"]);
    expect(s.render()).toEqual(["z:3", "x:1", "y:2"]);
  });

  it("keeps state with a keyed fragment when fragments reorder", () => {
    created = 0;
    const group = (k: string) => (
      <Fragment key={k}>
        <Counter label={k} />
      </Fragment>
    );
    const s = slot(<Stack>{[group("x"), group("y")]}</Stack>);
    expect(s.render()).toEqual(["x:1", "y:2"]);
    s.state.view = <Stack>{[group("y"), group("x")]}</Stack>;
    expect(s.render()).toEqual(["y:2", "x:1"]);
  });

  it("keeps state with the position when unkeyed children reorder", () => {
    created = 0;
    const s = slot(
      <Stack>
        <Counter label="x" />
        <Counter label="y" />
      </Stack>,
    );
    expect(s.render()).toEqual(["x:1", "y:2"]);
    s.state.view = (
      <Stack>
        <Counter label="y" />
        <Counter label="x" />
      </Stack>
    );
    expect(s.render()).toEqual(["y:1", "x:2"]);
  });

  it("falls back to the position for duplicate keys", () => {
    created = 0;
    const s = slot(
      <Stack>
        <Counter key="k" label="a" />
        <Counter key="k" label="b" />
        <Counter key="k" label="c" />
      </Stack>,
    );
    expect(s.render()).toEqual(["a:1", "b:2", "c:3"]);
    expect(s.render()).toEqual(["a:1", "b:2", "c:3"]);
  });

  it("keeps the state of a component that returns null", () => {
    created = 0;
    const show = { on: false };
    function Maybe() {
      const state = hookSlot("test", () => ({ born: ++created }));
      return show.on ? <Text value={`m:${state.born}`} /> : null;
    }
    const s = slot(
      <Stack>
        <Maybe />
        <Text value="after" />
      </Stack>,
    );
    expect(s.render()).toEqual(["after"]);
    show.on = true;
    expect(s.render()).toEqual(["m:1", "after"]);
  });

  it("gives the same component in two slots separate state", () => {
    created = 0;
    const leading = new Root(() => <Counter label="l" />, ids);
    const trailing = new Root(() => <Counter label="t" />, ids);
    expect(texts(null, leading)).toEqual(["l:1"]);
    expect(texts(null, trailing)).toEqual(["t:2"]);
    expect(texts(null, leading)).toEqual(["l:1"]);
  });

  it("unmounts removed children and all their descendants", () => {
    seen.length = 0;
    function Wrapper() {
      return (
        <Stack>
          <Counter label="inner" />
        </Stack>
      );
    }
    const s = slot(
      <Stack>
        <Wrapper />
        <Counter label="kept" />
      </Stack>,
    );
    s.render();
    const [inner, kept] = seen;
    s.state.view = (
      <Stack>
        {null}
        <Counter label="kept" />
      </Stack>
    );
    s.render();
    expect([inner?.mounted, kept?.mounted]).toEqual([false, true]);
  });

  it("unmounts everything when the root unmounts", () => {
    seen.length = 0;
    const s = slot(<Counter label="a" />);
    s.render();
    expect(seen[0]?.mounted).toBe(true);
    s.root.unmount();
    expect(seen[0]?.mounted).toBe(false);
  });
});

describe("a render that throws", () => {
  const Bad = () => {
    throw new Error("bad");
  };

  it("unmounts the instances it mounted, so nothing outside the tree keeps them", () => {
    const { state, render } = slot(null);
    render();
    seen.length = 0;
    state.view = (
      <Stack>
        <Counter key="k" label="a" />
        <Counter label="b" />
        <Bad />
      </Stack>
    );
    for (let i = 0; i < 3; i++) expect(render).toThrow("bad");
    expect(seen).toHaveLength(6);
    expect(seen.every((instance) => !instance.mounted)).toBe(true);
  });

  it("keeps the instances it had before, with their state", () => {
    const { state, root, render } = slot(
      <Stack>
        <Counter key="k" label="a" />
      </Stack>,
    );
    seen.length = 0;
    expect(render()).toEqual([`a:${created}`]);
    const kept = seen[0];
    state.view = (
      <Stack>
        <Counter key="k" label="a" />
        <Bad />
      </Stack>
    );
    expect(render).toThrow("bad");
    expect(kept?.mounted).toBe(true);
    root.unmount();
    expect(kept?.mounted).toBe(false);
  });
});
