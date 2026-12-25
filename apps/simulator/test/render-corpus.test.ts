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
    // CSS's shrink-to-fit width around content of a width when offered one: `maxWidth` caps it, never grows it.
    for (const { content, offered, width } of expected.fits ?? []) {
      expect(Math.max(points(style.minWidth) ?? 0, Math.min(content, offered, points(style.maxWidth) ?? content))).toBe(width);
    }
    expect(root.getAttribute("dir")).toBe(expected.rightToLeft ? "rtl" : "ltr");
  });
});
