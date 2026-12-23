import { describe, expect, it, vi } from "vitest";
import { Stack, Text } from "../src/components.ts";
import type { Node } from "../src/protocol.ts";
import { Root } from "../src/reconciler.ts";
import { store, useStore } from "../src/stores.ts";

const ids = () => "h";
const text = (node: Node | null) => (node?.type === "Text" ? node.props.value : undefined);

describe("store", () => {
  it("gets, sets a value or a function of the current value, and notifies subscribers", () => {
    const count = store(1);
    const listener = vi.fn();
    count.subscribe(listener);
    count.set(2);
    count.set((n) => n * 10);
    expect(count.get()).toBe(20);
    expect(listener.mock.calls).toEqual([[2], [20]]);
  });

  it("doesn't notify when set to the same value", () => {
    const name = store("a");
    const listener = vi.fn();
    name.subscribe(listener);
    name.set("a");
    name.set((v) => v);
    expect(listener).not.toHaveBeenCalled();
  });

  it("stops notifying after unsubscribe", () => {
    const flag = store(false);
    const listener = vi.fn();
    flag.subscribe(listener)();
    flag.set(true);
    expect(listener).not.toHaveBeenCalled();
  });

  it("notifies everyone subscribed when the set began, even if one unsubscribes another during the notify", () => {
    const level = store(0);
    const calls: string[] = [];
    let unsubscribeB = () => {};
    const unsubscribeA = level.subscribe(() => {
      calls.push("a");
      unsubscribeA();
      unsubscribeB();
      level.subscribe(() => calls.push("late"));
    });
    unsubscribeB = level.subscribe(() => calls.push("b"));
    level.set(1);
    expect(calls).toEqual(["a", "b"]);
    level.set(2);
    expect(calls).toEqual(["a", "b", "late"]);
  });

  it("rejects a key another store already has", () => {
    store(0, { key: "duplicate" });
    expect(() => store(1, { key: "duplicate" })).toThrow(
      'Two stores have the key "duplicate". Give each store its own key, so hot reload keeps the right value.',
    );
  });
});

describe("useStore", () => {
  it("renders the store's value and re-renders when it changes", () => {
    const label = store("start");
    function Label() {
      return <Text value={useStore(label)} />;
    }
    const onUpdate = vi.fn();
    const root = new Root(Label, ids, onUpdate);
    expect(text(root.render())).toBe("start");
    label.set("start");
    expect(onUpdate).not.toHaveBeenCalled();
    label.set("next");
    expect(onUpdate).toHaveBeenCalledTimes(1);
    expect(text(root.render())).toBe("next");
  });

  it("updates every slot that uses the store, each with its own root", () => {
    const shared = store(0);
    function Shared() {
      return <Text value={String(useStore(shared))} />;
    }
    const leading = vi.fn();
    const expanded = vi.fn();
    const roots = [new Root(Shared, ids, leading), new Root(Shared, ids, expanded)];
    for (const root of roots) root.render();
    shared.set(7);
    expect(leading).toHaveBeenCalledTimes(1);
    expect(expanded).toHaveBeenCalledTimes(1);
    expect(roots.map((root) => text(root.render()))).toEqual(["7", "7"]);
  });

  it("subscribes once across renders, and unsubscribes on unmount", () => {
    const value = store(0);
    const subscribe = vi.spyOn(value, "subscribe");
    function Value() {
      return <Text value={String(useStore(value))} />;
    }
    const onUpdate = vi.fn();
    const root = new Root(Value, ids, onUpdate);
    root.render();
    root.render();
    expect(subscribe).toHaveBeenCalledTimes(1);
    root.unmount();
    value.set(1);
    expect(onUpdate).not.toHaveBeenCalled();
  });

  it("follows a component to the other store it now reads", () => {
    const first = store("first");
    const second = store("second");
    let which = first;
    function Which() {
      return <Text value={useStore(which)} />;
    }
    const onUpdate = vi.fn();
    const root = new Root(Which, ids, onUpdate);
    root.render();
    which = second;
    expect(text(root.render())).toBe("second");
    first.set("ignored");
    expect(onUpdate).not.toHaveBeenCalled();
    second.set("seen");
    expect(onUpdate).toHaveBeenCalledTimes(1);
  });

  it("is a hook: called outside a render, it is an error naming it", () => {
    expect(() => useStore(store(0))).toThrow("useStore can only be called inside a component while it renders.");
  });

  it("makes a store set during a render an error", () => {
    const watched = store(0);
    function Watcher() {
      return <Text value={String(useStore(watched))} />;
    }
    new Root(Watcher, ids).render();
    function Setter() {
      watched.set(1);
      return null;
    }
    expect(() => new Root(Setter, ids).render()).toThrow("Setter set state while it rendered.");
  });
});

describe("useStore after a render that throws", () => {
  it("leaves no listener behind once the root unmounts", () => {
    const source = store(0);
    let listeners = 0;
    const subscribe = source.subscribe;
    source.subscribe = (listener) => {
      listeners++;
      const unsubscribe = subscribe(listener);
      return () => {
        listeners--;
        unsubscribe();
      };
    };
    const state = { boom: false };
    const Reader = () => <Text value={String(useStore(source))} />;
    const Bad = () => {
      if (state.boom) throw new Error("bad");
      return null;
    };
    const root = new Root(() => (state.boom ? <Stack>{[<Reader key="k" />, <Bad key="b" />]}</Stack> : null), ids);
    root.render();
    state.boom = true;
    for (let i = 0; i < 5; i++) expect(() => root.render()).toThrow("bad");
    expect(listeners).toBe(0);
    root.unmount();
    expect(listeners).toBe(0);
  });
});
