import { describe, expect, it } from "vitest";
import { Text } from "../src/components.ts";
import { useEffect, useState } from "../src/hooks.ts";
import type { Node } from "../src/protocol.ts";
import { Root } from "../src/reconciler.ts";
import { batch } from "../src/scheduler.ts";

/** A fake event loop: deferred tasks wait until `next()` runs them. */
function loop() {
  const tasks: (() => void)[] = [];
  return {
    defer: (task: () => void) => tasks.push(task),
    get waiting() {
      return tasks.length;
    },
    next: () => (tasks.shift() as () => void)(),
  };
}

const ids = () => "h";
const text = (node: Node | null) => (node?.type === "Text" ? node.props.value : undefined);

describe("batch", () => {
  it("renders once for 1,000 sets in one task", () => {
    const events = loop();
    let renders = 0;
    let set: (n: number) => void = () => {};
    function Count() {
      renders++;
      const [n, setN] = useState(0);
      set = setN;
      return <Text value={String(n)} />;
    }
    let tree: Node | null = null;
    const request = batch(events.defer, () => {
      tree = root.render();
    });
    const root = new Root(Count, ids, () => request("expanded"));
    root.render();
    renders = 0;
    for (let i = 1; i <= 1000; i++) set(i);
    expect(events.waiting).toBe(1);
    events.next();
    expect(renders).toBe(1);
    expect(text(tree)).toBe("1000");
  });

  it("flushes every key requested in the task together, once each", () => {
    const events = loop();
    const flushed: string[][] = [];
    const request = batch<string>(events.defer, (keys) => flushed.push(keys));
    request("compactLeading");
    request("expanded");
    request("compactLeading");
    events.next();
    expect(flushed).toEqual([["compactLeading", "expanded"]]);
    expect(events.waiting).toBe(0);
  });

  it("batches a request made during the flush into the next task", () => {
    const events = loop();
    const flushed: string[][] = [];
    const request = batch<string>(events.defer, (keys) => {
      flushed.push(keys);
      if (flushed.length === 1) request("expanded");
    });
    request("compactLeading");
    events.next();
    expect(events.waiting).toBe(1);
    events.next();
    expect(flushed).toEqual([["compactLeading"], ["expanded"]]);
  });

  it("renders a set made in a microtask after the render in the next task", async () => {
    const events = loop();
    function Later() {
      const [n, setN] = useState(0);
      useEffect(() => queueMicrotask(() => setN(1)), []);
      return <Text value={String(n)} />;
    }
    let tree: Node | null = null;
    const request = batch(events.defer, () => {
      tree = root.render();
    });
    const root = new Root(Later, ids, () => request("expanded"));
    expect(text(root.render())).toBe("0");
    await Promise.resolve();
    expect(events.waiting).toBe(1);
    events.next();
    expect(text(tree)).toBe("1");
  });
});

describe("setting state during a render", () => {
  it("is an error naming the component", () => {
    function Loop() {
      const [n, setN] = useState(0);
      setN(n + 1);
      return null;
    }
    expect(() => new Root(Loop, ids).render()).toThrow(
      "Loop set state while it rendered. Set state in an event handler or an effect instead.",
    );
  });

  it("is an error for another root's state too", () => {
    let set: (n: number) => void = () => {};
    function Other() {
      set = useState(0)[1];
      return null;
    }
    new Root(Other, ids).render();
    function Meddler() {
      set(1);
      return null;
    }
    expect(() => new Root(Meddler, ids).render()).toThrow("Meddler set state while it rendered.");
  });
});
