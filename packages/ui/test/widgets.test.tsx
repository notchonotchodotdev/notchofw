import { Text } from "@notcho/sdk";
import { describe, expect, it, vi } from "vitest";
import type { Node } from "../../sdk/src/protocol.ts";
import { defaultTheme, Gauge, Grid, MediaControls, Stat } from "../src/index.ts";
import { find, nodes, render, texts, warnings } from "./render.ts";

// The notch widgets (T-1110o): composed from primitives, no protocol change.
const t = defaultTheme;
const props = (node: Node | null | undefined) => node?.props as Record<string, unknown>;
const all = (node: Node | null, type: string) => nodes(node).filter((n) => n.type === type);
/** The numbers in `tree` JSON can't carry (NaN, ±Infinity): it sends them as null, and the core refuses the frame. */
const unsendable = (tree: Node | null) => {
  const found: number[] = [];
  JSON.stringify(tree, (_, value) => {
    if (typeof value === "number" && !Number.isFinite(value)) found.push(value);
    return value;
  });
  return found;
};

describe("Gauge", () => {
  const ring = (ui: () => ReturnType<typeof Gauge>) => props(find(render(ui).tree, "ProgressRing"));

  it("is a ring filled to its value with the value as a percent in the middle, read as a progress bar with its label", () => {
    const { tree } = render(() => <Gauge value={0.72} label="CPU" />);
    expect(tree?.type).toBe("Overlay");
    expect(props(tree)).toMatchObject({ width: 40, height: 40, accessibilityRole: "progressbar", accessibilityValue: "CPU" });
    expect(props(find(tree, "ProgressRing"))).toMatchObject({ value: 0.72, size: 40, color: t.colors.accent, accessibilityHidden: true });
    // The host formats the percent in the user's locale.
    expect(props(find(tree, "Text")).format).toEqual({ number: { value: 0.72, style: "percent", maximumFractionDigits: 0 } });
    expect(props(find(tree, "Text"))).toMatchObject({ style: t.text.caption.style, color: t.colors.foreground, tabularDigits: true });
    expect(warnings(tree)).toEqual([]);
  });

  it("holds a value outside 0-1, or not a number, within it", () => {
    expect(ring(() => <Gauge value={1.4} label="x" />).value).toBe(1);
    expect(ring(() => <Gauge value={-0.2} label="x" />).value).toBe(0);
    expect(ring(() => <Gauge value={Number.NaN} label="x" />).value).toBe(0);
    expect(props(find(render(() => <Gauge value={1.4} label="x" />).tree, "Text")).format).toMatchObject({ number: { value: 1 } });
  });

  it("takes the tone of the highest threshold its value reaches, in any order, the accent below them all", () => {
    const thresholds = [
      { at: 0.9, tone: "danger" },
      { at: 0.7, tone: "warning" },
    ] as const;
    const color = (value: number) => ring(() => <Gauge value={value} label="x" thresholds={thresholds} />).color;
    expect(color(0.5)).toBe(t.colors.accent);
    expect(color(0.7)).toBe(t.colors.warning);
    expect(color(0.89)).toBe(t.colors.warning);
    expect(color(0.95)).toBe(t.colors.danger);
  });

  it("shows a display text instead of the percent, and takes a size", () => {
    const { tree } = render(() => <Gauge value={0.5} label="Battery" display="5h" size={56} />);
    expect(texts(tree)).toEqual(["5h"]);
    expect(props(tree)).toMatchObject({ width: 56, height: 56 });
    expect(props(find(tree, "ProgressRing")).size).toBe(56);
    expect(props(find(tree, "Text"))).toMatchObject({ value: "5h", tabularDigits: true });
  });
});

describe("Stat", () => {
  const delta = (node: Node | null) => find(node, "Stack")?.children?.at(-1) as Node;

  it("shows its label over its value, with no delta row without a delta", () => {
    const { tree } = render(() => <Stat label="Visitors" value="1,204" />);
    expect(texts(tree)).toEqual(["Visitors", "1,204"]);
    expect(all(tree, "Icon")).toEqual([]);
  });

  it("shows a rise in the success colour with an up arrow, a fall in the danger colour with a down arrow, and no change muted", () => {
    const rise = render(() => <Stat label="Visitors" value="1,204" delta={0.12} />).tree;
    expect(props(find(delta(rise), "Icon"))).toMatchObject({ name: "arrow-up", color: t.colors.success, accessibilityHidden: true });
    expect(props(delta(rise))).toMatchObject({ accessibilityValue: "Up" });
    const fall = render(() => <Stat label="Visitors" value="1,204" delta={-0.05} />).tree;
    expect(props(find(delta(fall), "Icon"))).toMatchObject({ name: "arrow-down", color: t.colors.danger });
    expect(props(find(delta(fall), "Text")).color).toBe(t.colors.danger);
    expect(props(delta(fall))).toMatchObject({ accessibilityValue: "Down" });
    const flat = render(() => <Stat label="Visitors" value="1,204" delta={0} />).tree;
    expect(find(delta(flat), "Icon")).toBeUndefined();
    expect(props(find(delta(flat), "Text")).color).toBe(t.colors.muted);
    expect(props(delta(flat)).accessibilityValue).toBeUndefined();
  });

  it("shows the size of the change, formatted by the host, so its sign is the arrow in either direction of text", () => {
    const fall = render(() => <Stat label="Visitors" value="1,204" delta={-0.05} />).tree;
    expect(props(find(delta(fall), "Text")).format).toEqual({ number: { value: 0.05, style: "percent", maximumFractionDigits: 1 } });
    const points = render(() => <Stat label="Score" value="88" delta={-3} deltaStyle="decimal" />).tree;
    expect(props(find(delta(points), "Text")).format).toEqual({ number: { value: 3, style: "decimal", maximumFractionDigits: 1 } });
  });

  it("shows no delta row for a delta that isn't a finite number", () => {
    for (const delta of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
      const { tree } = render(() => <Stat label="Visitors" value="1,204" delta={delta} />);
      expect(texts(tree)).toEqual(["Visitors", "1,204"]);
      expect(unsendable(tree)).toEqual([]);
    }
  });
});

describe("Grid", () => {
  const tile = (n: number) => <Text key={n} value={`T${n}`} />;
  const rows = (node: Node | null) => (node?.children ?? []).map((row) => (row.children ?? []).map((cell) => texts(cell).join("")));

  it("lays its children out in rows of a fixed number of columns that share the row", () => {
    const { tree } = render(() => <Grid columns={2}>{[1, 2, 3, 4].map(tile)}</Grid>);
    expect(tree?.type).toBe("Stack");
    expect(rows(tree)).toEqual([
      ["T1", "T2"],
      ["T3", "T4"],
    ]);
    expect(props(tree?.children?.[0])).toMatchObject({ direction: "row", spacing: t.space.md });
    expect(props(tree?.children?.[0]?.children?.[0])).toMatchObject({ grow: 1 });
  });

  it("pads the last row with empty cells when the children don't fill it", () => {
    const { tree } = render(() => <Grid columns={3}>{[1, 2, 3, 4].map(tile)}</Grid>);
    expect(rows(tree)).toEqual([
      ["T1", "T2", "T3"],
      ["T4", "", ""],
    ]);
    expect(props(tree?.children?.[1]?.children?.[2])).toMatchObject({ grow: 1 });
  });

  it("skips empty children, takes one child, and has at least one whole column", () => {
    expect(rows(render(() => <Grid columns={2}>{[tile(1), null, false, [tile(2), [tile(3)]]]}</Grid>).tree)).toEqual([
      ["T1", "T2"],
      ["T3", ""],
    ]);
    expect(rows(render(() => <Grid columns={2}>{tile(1)}</Grid>).tree)).toEqual([["T1", ""]]);
    expect(rows(render(() => <Grid columns={0}>{[1, 2].map(tile)}</Grid>).tree)).toEqual([["T1"], ["T2"]]);
    expect(rows(render(() => <Grid columns={1.7}>{[1, 2].map(tile)}</Grid>).tree)).toEqual([["T1"], ["T2"]]);
    expect(render(() => <Grid columns={2} spacing={2} />).tree?.children ?? []).toEqual([]);
    expect(props(render(() => <Grid columns={2} spacing={2} />).tree)).toMatchObject({ spacing: 2 });
  });
});

describe("MediaControls", () => {
  // `undefined` leaves a prop out, as a plugin does.
  const media = (extra: Record<string, unknown> = {}) => {
    const handlers = { onPlayPause: vi.fn(), onNext: vi.fn(), onPrevious: vi.fn(), onSeek: vi.fn() };
    const view = render(() => (
      <MediaControls title="A very long song title" subtitle="An artist" playing={false} {...handlers} {...(extra as object)} />
    ));
    const button = (label: string) => nodes(view.tree).find((n) => n.type === "Button" && props(n).accessibilityLabel === label);
    return { view, handlers, button };
  };

  it("shows the artwork, a title that scrolls when too long, the subtitle and labelled buttons that call their handlers", () => {
    const { view, handlers, button } = media({ artwork: "assets/cover.png" });
    expect(props(find(view.tree, "Image"))).toMatchObject({ src: "assets/cover.png", width: 40, height: 40, fit: "cover" });
    const [title, subtitle] = all(view.tree, "Text");
    // `marquee` scrolls it on a core that has it; an older one drops the prop, and `lines` keeps it on one line.
    expect(props(title)).toMatchObject({ value: "A very long song title", marquee: true, lines: 1 });
    expect(props(subtitle)).toMatchObject({ value: "An artist", lines: 1, color: t.colors.muted });
    expect(props(button("Play"))).toMatchObject({ icon: "play" });
    view.press(button("Previous"));
    view.press(button("Play"));
    view.press(button("Next"));
    expect([handlers.onPrevious, handlers.onPlayPause, handlers.onNext].map((f) => f.mock.calls.length)).toEqual([1, 1, 1]);
    expect(warnings(view.tree)).toEqual([]);
  });

  it("shows a music placeholder without artwork, Pause while playing, and leaves out the skips it has no handler for", () => {
    const { view, button } = media({ playing: true, onNext: undefined, onPrevious: undefined, subtitle: undefined });
    expect(find(view.tree, "Image")).toBeUndefined();
    expect(props(find(view.tree, "Icon"))).toMatchObject({ name: "music", accessibilityHidden: true });
    expect(props(button("Pause"))).toMatchObject({ icon: "pause" });
    expect(all(view.tree, "Button")).toHaveLength(1);
    expect(all(view.tree, "Text")).toHaveLength(1);
  });

  it("has a scrubber with a duration, held to it, that seeks when let go", () => {
    const { view, handlers } = media({ position: 250, duration: 200 });
    const slider = find(view.tree, "Slider") as Node;
    expect(props(slider)).toMatchObject({ value: 200, min: 0, max: 200, accessibilityLabel: "Position" });
    view.fire(slider, "onCommit", 42);
    expect(handlers.onSeek).toHaveBeenCalledWith(42);
    expect(props(find(media({ position: -5, duration: 200 }).view.tree, "Slider")).value).toBe(0);
    expect(props(find(media({ duration: 200 }).view.tree, "Slider")).value).toBe(0);
  });

  it("has no scrubber without a duration above 0", () => {
    expect(find(media().view.tree, "Slider")).toBeUndefined();
    expect(find(media({ duration: 0, position: 0 }).view.tree, "Slider")).toBeUndefined();
  });

  it("has no scrubber for a live stream's endless or unknown duration, and starts it at 0 for an unknown position", () => {
    for (const duration of [Number.POSITIVE_INFINITY, Number.NaN]) {
      const { tree } = media({ duration, position: 3 }).view;
      expect(find(tree, "Slider")).toBeUndefined();
      expect(unsendable(tree)).toEqual([]);
    }
    for (const position of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
      const { tree } = media({ duration: 200, position }).view;
      expect(props(find(tree, "Slider")).value).toBe(0);
      expect(unsendable(tree)).toEqual([]);
    }
  });
});
