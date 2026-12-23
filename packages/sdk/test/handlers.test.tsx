import { describe, expect, it, vi } from "vitest";
import { Button } from "../src/components.ts";
import { HandlerTable } from "../src/handlers.ts";
import { useState } from "../src/hooks.ts";
import { Root } from "../src/reconciler.ts";

describe("HandlerTable", () => {
  it("gives each function a monotonic id, the same one when used twice", () => {
    const table = new HandlerTable();
    const ids = table.slot("expanded");
    const f = () => {};
    const g = () => {};
    expect([ids(f), ids(g), ids(f)]).toEqual(["0.1", "0.2", "0.1"]);
    expect(table.commit()).toBe(1);
  });

  it("gives a slot the same ids function every time", () => {
    const table = new HandlerTable();
    expect(table.slot("expanded")).toBe(table.slot("expanded"));
  });

  it("keeps a function's id while it stays in the tree", () => {
    const table = new HandlerTable();
    const f = () => {};
    const first = table.slot("expanded")(f);
    table.commit();
    expect(table.slot("expanded")(f)).toBe(first);
  });

  it("calls the handler with the event's value, or with nothing for null", () => {
    const table = new HandlerTable();
    const f = vi.fn();
    const id = table.slot("expanded")(f);
    const revision = table.commit();
    expect(table.dispatch({ revision, handler: id, value: 0.5 })).toBe(true);
    expect(table.dispatch({ revision, handler: id, value: null })).toBe(true);
    expect(f.mock.calls).toEqual([[0.5], []]);
  });

  it("ignores an unknown id", () => {
    expect(new HandlerTable().dispatch({ revision: 0, handler: "9.9", value: null })).toBe(false);
  });

  it("keeps a released handler for two further revisions, then drops it", () => {
    const table = new HandlerTable();
    const f = vi.fn();
    const id = table.slot("expanded")(f);
    table.commit(); // 1: f in the tree
    table.slot("expanded");
    table.commit(); // 2: f released
    expect(table.dispatch({ revision: 1, handler: id, value: null })).toBe(true); // from revision N−1
    table.slot("expanded");
    table.commit(); // 3
    expect(table.dispatch({ revision: 1, handler: id, value: null })).toBe(true);
    table.slot("expanded");
    table.commit(); // 4: dropped
    expect(table.dispatch({ revision: 1, handler: id, value: null })).toBe(false);
    expect(f).toHaveBeenCalledTimes(2);
  });

  it("never reuses an id, even for a function that comes back after being dropped", () => {
    const table = new HandlerTable();
    const f = () => {};
    const first = table.slot("expanded")(f);
    for (let i = 0; i < 4; i++) {
      table.commit();
      table.slot("expanded");
    }
    expect(table.slot("expanded")(f)).not.toBe(first);
  });

  it("keeps the handlers of a slot that did not re-render", () => {
    const table = new HandlerTable();
    const f = vi.fn();
    const id = table.slot("expanded")(f);
    table.commit();
    for (let i = 0; i < 5; i++) {
      table.slot("compactLeading")(() => {});
      table.commit();
    }
    expect(table.dispatch({ revision: 6, handler: id, value: null })).toBe(true);
  });

  it("keeps a function shared by two slots while either still uses it", () => {
    const table = new HandlerTable();
    const f = vi.fn();
    const id = table.slot("expanded")(f);
    table.slot("compactTrailing")(f);
    table.commit();
    for (let i = 0; i < 3; i++) {
      table.slot("expanded");
      table.commit();
    }
    expect(table.dispatch({ revision: 4, handler: id, value: null })).toBe(true);
  });

  it("gives ids that stay unique across hot reloads, one generation per load", () => {
    const f = () => {};
    const before = new HandlerTable(0).slot("expanded")(f);
    const after = new HandlerTable(1).slot("expanded")(f);
    expect([before, after]).toEqual(["0.1", "1.1"]);
  });

  it("serves a Root's handlers", () => {
    const table = new HandlerTable();
    function Counter() {
      const [n, setN] = useState(0);
      return <Button label={String(n)} onPress={() => setN(n + 1)} />;
    }
    const root = new Root(Counter, table.slot("expanded"));
    const first = root.render();
    expect(first?.handlers?.onPress).toBe("0.1");
    const revision = table.commit();
    expect(table.dispatch({ revision, handler: first?.handlers?.onPress ?? "", value: null })).toBe(true);
    table.slot("expanded");
    expect(root.render()?.props).toEqual({ label: "1" });
  });
});
