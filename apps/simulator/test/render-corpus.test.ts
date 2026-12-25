import { Window } from "happy-dom";
import { describe, expect, it } from "vitest";
import corpus from "../../../crates/notcho-protocol/tests/fixtures/render-corpus.json" with { type: "json" };
import type { Node } from "../src/protocol.ts";
import { Renderer } from "../src/render/renderer.ts";
import { FakeTimers } from "./fakes.ts";

/** CSS flex values back to the protocol's `align` and `justify` names. */
const FLEX: Record<string, string> = {
  "flex-start": "start",
  center: "center",
  "flex-end": "end",
  stretch: "stretch",
  "space-between": "between",
};

/** The `data-type` names of `el` and the elements it draws as children, e.g. `Stack(Icon,Text)`. */
function structure(el: Element): string {
  const children = Array.from(el.querySelectorAll("[data-type]"))
    .filter((child) => child.parentElement?.closest("[data-type]") === el)
    .map(structure);
  const type = (el as HTMLElement).dataset.type as string;
  return children.length === 0 ? type : `${type}(${children.join(",")})`;
}

const points = (value: string) => (value === "" ? undefined : Number.parseFloat(value));

/** The tree drawn by the simulator's renderer; its right-to-left toggle stands in for the locale (docs/parity.md). */
function draw(tree: Node, rightToLeft: boolean) {
  const document = new Window().document as unknown as Document;
  const root = document.createElement("div");
  const renderer = new Renderer(root, {
    send: () => {},
    timers: new FakeTimers(),
    now: () => 0,
    locale: { locale: "en-US", timeZone: "UTC" },
  });
  renderer.setRightToLeft(rightToLeft);
  renderer.render(tree, 1);
  return { root, top: root.firstElementChild as HTMLElement };
}

const sum = (values: number[]) => values.reduce((total, value) => total + value, 0);

/**
 * CSS's flexible lengths for `stack`'s children `bases` long when it is `available` long, from the flex styles the
 * renderer set: a child with `flex-basis: 100%` starts the stack's length long; the free space is shared by
 * `flex-grow` (grows adding up to under 1 share only that much of it), a child reaching its `max-width` (along a row)
 * frozen there; an overflow by `flex-shrink` times each base, a child reaching its `min-width` or `min-height` (along
 * the stack; a `flex-shrink: 0` child its base) frozen there.
 */
function flexLengths(stack: HTMLElement, items: HTMLElement[], available: number, bases: number[]) {
  const row = stack.style.flexDirection === "row";
  const starts = items.map((item, i) => (item.style.flexBasis === "100%" ? available : (bases[i] as number)));
  const minimums = items.map((item, i) =>
    item.style.flexShrink === "0" ? (starts[i] as number) : (points(row ? item.style.minWidth : item.style.minHeight) ?? 0),
  );
  const maximums = items.map((item) => (row ? points(item.style.maxWidth) : undefined) ?? Number.POSITIVE_INFINITY);
  const free = available - (points(stack.style.gap) ?? 0) * (items.length - 1) - sum(starts);
  const grows = items.map((item) => (free >= 0 ? Number(item.style.flexGrow || 0) : Number(item.style.flexShrink || 1) * 1));
  const frozen = new Map<number, number>();
  for (;;) {
    const open = starts.map((_, i) => i).filter((i) => !frozen.has(i));
    const left = free - sum([...frozen].map(([i, length]) => length - (starts[i] as number)));
    let lengths: number[];
    if (free >= 0) {
      const grow = sum(open.map((i) => grows[i] as number));
      const room = grow < 1 ? Math.min(left, free * grow) : left;
      lengths = starts.map((base, i) => frozen.get(i) ?? base + (grow > 0 ? (room * (grows[i] as number)) / grow : 0));
    } else {
      const weight = sum(open.map((i) => (grows[i] as number) * (starts[i] as number)));
      lengths = starts.map((base, i) => frozen.get(i) ?? base + (weight > 0 ? (left * (grows[i] as number) * base) / weight : 0));
    }
    const violated = open.filter((i) =>
      free >= 0 ? (lengths[i] as number) > (maximums[i] as number) : (lengths[i] as number) < (minimums[i] as number),
    );
    if (violated.length === 0) return { lengths, minimums, filling: filling(items) };
    for (const i of violated) frozen.set(i, free >= 0 ? (maximums[i] as number) : (minimums[i] as number));
  }
}

/** A corpus case's `shares` entry; `minimums` (0 when left out) and `filling` (none) only where they matter. */
interface Share {
  available: number;
  bases: number[];
  minimums?: number[];
  filling?: number[];
  lengths: number[];
}

/** The children that start the stack's length long, as SwiftUI's controls take what they are offered. */
const filling = (items: HTMLElement[]) => items.flatMap((item, i) => (item.style.flexBasis === "100%" ? [i] : []));

// The shared render corpus (spec §17): the same renderer-independent expectations NotchoHostKit's LayoutTests check.
describe("render corpus parity (§17)", () => {
  it.each(corpus)("$name", ({ tree, expect: expected }) => {
    const { root, top } = draw(tree as Node, expected.rightToLeft ?? false);
    expect(structure(top)).toBe(expected.structure);
    const style = top.style;
    const stack =
      top.dataset.type === "Stack"
        ? { direction: style.flexDirection, spacing: points(style.gap), align: FLEX[style.alignItems], justify: FLEX[style.justifyContent] }
        : undefined;
    expect(stack).toEqual(expected.stack);
    // CSS's used width: `width` held under `maxWidth`, then over `minWidth`.
    const width = points(style.width);
    const used = width === undefined ? undefined : Math.max(points(style.minWidth) ?? 0, Math.min(width, points(style.maxWidth) ?? width));
    const box = { padding: points(style.padding), width: used, height: points(style.height) };
    expect(box).toEqual({ padding: undefined, width: undefined, height: undefined, ...expected.box });
    const items = Array.from(top.querySelectorAll<HTMLElement>("[data-type]")).filter(
      (child) => child.parentElement?.closest("[data-type]") === top,
    );
    for (const { available, bases, minimums, filling, lengths } of (expected.shares ?? []) as Share[]) {
      const expectation = { lengths, minimums: minimums ?? bases.map(() => 0), filling: filling ?? [] };
      expect(flexLengths(top, items, available, bases)).toEqual(expectation);
    }
    // A root that fills the width of a wider offer, as the stylesheet grows it in its slot.
    expect((top.dataset.fills ?? "").split(" ").includes("width") ? "width" : undefined).toBe(expected.fills);
    if (expected.place) {
      // The one-cell grid's item alignment: `start`, `center` or `end` across (justify) and down (align).
      expect({ horizontal: style.justifyItems, vertical: style.alignItems }).toEqual(expected.place);
    }
    // CSS's shrink-to-fit width around content of a width when offered one: `maxWidth` caps it, never grows it.
    for (const { content, offered, width } of expected.fits ?? []) {
      expect(Math.max(points(style.minWidth) ?? 0, Math.min(content, offered, points(style.maxWidth) ?? content))).toBe(width);
    }
    expect(root.getAttribute("dir")).toBe(expected.rightToLeft ? "rtl" : "ltr");
  });
});
