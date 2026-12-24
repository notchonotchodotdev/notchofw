import { describe, expect, it, vi } from "vitest";
import { Button, Stack, Text } from "../src/components.ts";
import { createContext, useContext } from "../src/context.ts";
import type { Child } from "../src/element.ts";
import { useState } from "../src/hooks.ts";
import type { Node } from "../src/protocol.ts";
import { Root } from "../src/reconciler.ts";

const handlers = new Map<string, unknown>();
const ids = (fn: unknown) => {
  const id = `h${handlers.size + 1}`;
  handlers.set(id, fn);
  return id;
};
const texts = (node: Node | null): unknown[] =>
  node === null ? [] : node.type === "Text" ? [node.props.value] : (node.children ?? []).flatMap(texts);

const Theme = createContext("light");
function Show() {
  return <Text value={useContext(Theme)} />;
}

describe("context", () => {
  it("gives the default value without a provider", () => {
    expect(texts(new Root(Show, ids).render())).toEqual(["light"]);
    expect(Theme.defaultValue).toBe("light");
  });

  it("gives the nearest provider's value, and the outer one again after the inner provider closes", () => {
    function App() {
      return (
        <Stack>
          <Show />
          <Theme.Provider value="dark">
            <Show />
            <Theme.Provider value="blue">
              <Show />
            </Theme.Provider>
            <Show />
          </Theme.Provider>
          <Show />
        </Stack>
      );
    }
    expect(texts(new Root(App, ids).render())).toEqual(["light", "dark", "blue", "dark", "light"]);
  });

  it("keeps separate contexts apart", () => {
    const Size = createContext(1);
    function Both() {
      return <Text value={`${useContext(Theme)} ${useContext(Size)}`} />;
    }
    function App() {
      return (
        <Size.Provider value={2}>
          <Both />
        </Size.Provider>
      );
    }
    expect(texts(new Root(App, ids).render())).toEqual(["light 2"]);
  });

  it("re-renders consumers with a new value, and gives the default once the provider unmounts", () => {
    let set: (v: string | null) => void = () => {};
    function App() {
      const [theme, setTheme] = useState<string | null>("dark");
      set = setTheme;
      return theme === null ? (
        <Show />
      ) : (
        <Theme.Provider value={theme}>
          <Show />
        </Theme.Provider>
      );
    }
    const root = new Root(App, ids, vi.fn());
    expect(texts(root.render())).toEqual(["dark"]);
    set("blue");
    expect(texts(root.render())).toEqual(["blue"]);
    set(null);
    expect(texts(root.render())).toEqual(["light"]);
  });

  it("does not cross slots: each root renders its own providers", () => {
    function Provided() {
      return (
        <Theme.Provider value="dark">
          <Show />
        </Theme.Provider>
      );
    }
    const a = new Root(Provided, ids);
    const b = new Root(Show, ids);
    expect(texts(a.render())).toEqual(["dark"]);
    expect(texts(b.render())).toEqual(["light"]);
  });

  it("closes the provider when a child throws, so the next render starts from the default", () => {
    function Throws(): Child {
      throw new Error("boom");
    }
    function App() {
      return (
        <Theme.Provider value="dark">
          <Throws />
        </Theme.Provider>
      );
    }
    expect(() => new Root(App, ids).render()).toThrow("boom");
    expect(texts(new Root(Show, ids).render())).toEqual(["light"]);
  });

  it("is a hook: reading it outside a render is an error naming it", () => {
    expect(() => useContext(Theme)).toThrow("useContext can only be called inside a component while it renders.");
  });

  it("keeps the state of a provider's children across renders", () => {
    let set: (v: number) => void = () => {};
    function Counter() {
      const [n, setN] = useState(0);
      set = setN;
      return <Button label={`${useContext(Theme)} ${n}`} />;
    }
    function App() {
      return (
        <Theme.Provider value="dark">
          <Counter />
        </Theme.Provider>
      );
    }
    const root = new Root(App, ids, vi.fn());
    root.render();
    set(3);
    expect(root.render()?.props).toEqual({ label: "dark 3" });
  });
});
