/** @jsxImportSource @notcho/sdk */
import { ThemeProvider } from "@notcho/ui";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PRESETS } from "../../../apps/simulator/src/displays.ts";
import corpus from "../../../crates/notcho-protocol/tests/fixtures/render-corpus.json" with { type: "json" };
import type { Node } from "../../../packages/sdk/src/protocol.ts";
import { fakeHost } from "../../../packages/sdk/test/fake-host.ts";
import { bindHost, depth, nodes, render } from "../../../packages/ui/test/render.ts";
import { Choices, CompactLeading, CompactTrailing, CUSTOM_THEME, Gallery, Tones } from "../src/index.tsx";

type Props = Record<string, unknown>;
const props = (node: Node) => node.props as Props;
/** The text of `node` and everything in it. */
const text = (node: Node) =>
  nodes(node)
    .flatMap((n) => (n.type === "Text" ? [props(n).value] : []))
    .join(" ");

beforeEach(() => {
  bindHost(fakeHost().host);
  vi.useFakeTimers();
});
afterEach(() => vi.useRealTimers());

/** The gallery in the expanded slot, with ways to pick a page and a theme as a click does. */
function gallery() {
  const view = render(Gallery);
  const pressables = () => nodes(view.tree).filter((n) => n.type === "Pressable");
  const tabs = () => pressables().filter((n) => props(n).accessibilityRole === "tab");
  /** The innermost pressable showing `label`. */
  const pressable = (label: string) => pressables().findLast((n) => text(n).split(" ").includes(label)) as Node;
  return {
    view,
    tabs,
    open(label: string) {
      view.press(tabs().find((n) => text(n) === label));
      view.rerender();
    },
    theme(label: "Dark" | "Custom") {
      view.press(pressable(label));
      view.rerender();
    },
  };
}

// The render corpus's gallery cases are these gallery trees, so both renderers' snapshots draw what the gallery shows.
const SPECIMENS: Record<string, { slot: string; ui: () => ReturnType<typeof Tones> }> = {
  "gallery-tones": { slot: "expanded", ui: () => <Tones /> },
  "gallery-tones-custom-theme": {
    slot: "expanded",
    ui: () => (
      <ThemeProvider theme={CUSTOM_THEME}>
        <Tones />
      </ThemeProvider>
    ),
  },
  "gallery-choices-right-to-left": { slot: "expanded", ui: () => <Choices /> },
  "gallery-compact": { slot: "compactTrailing", ui: () => <CompactTrailing /> },
};

describe("the render corpus's gallery cases (spec §17)", () => {
  const cases = corpus.filter((c) => c.name.startsWith("gallery-"));

  it("are the gallery's specimens, no more", () => {
    expect(cases.map((c) => c.name).sort()).toEqual(Object.keys(SPECIMENS).sort());
  });

  it.each(cases)("$name is the tree the gallery renders", ({ name, slot, tree }) => {
    const specimen = SPECIMENS[name] as (typeof SPECIMENS)[string];
    expect(slot).toBe(specimen.slot);
    expect(render(specimen.ui).tree).toEqual(tree);
  });

  it("mirrors the gallery's selection controls in a right-to-left locale", () => {
    const rtl = cases.find((c) => c.name === "gallery-choices-right-to-left");
    expect(rtl).toMatchObject({ locale: "ar", expect: { rightToLeft: true } });
  });
});

/**
 * How tall `node` is, from the sizes it sets: its `height` or `size` (an `Icon`'s default 16), else a row's or an
 * overlay's tallest child, plus its padding. Anything else (text, a column) has no fixed height, so it gives NaN.
 */
function height(node: Node): number {
  const p = props(node) as { height?: number; size?: number; padding?: number; direction?: string };
  const children = node.children ?? [];
  const tallest = () => Math.max(...children.map(height));
  const own =
    p.height ??
    p.size ??
    (node.type === "Icon" ? 16 : (node.type === "Stack" && p.direction === "row") || node.type === "Overlay" ? tallest() : NaN);
  return own + 2 * (p.padding ?? 0);
}

describe("the compact slots", () => {
  // A display without a notch draws the 200 × 32 pt island (spec §15.5).
  const ISLAND = 32;
  const heights = Object.values(PRESETS).map((preset) => preset.notch?.height ?? ISLAND);

  it.each([
    ["leading", CompactLeading],
    ["trailing", CompactTrailing],
  ] as const)("%s fits every display preset's notch height", (_, Slot) => {
    for (const theme of [{}, CUSTOM_THEME]) {
      const { tree } = render(() => (
        <ThemeProvider theme={theme}>
          <Slot />
        </ThemeProvider>
      ));
      for (const notch of heights) expect(height(tree as Node)).toBeLessThanOrEqual(notch);
    }
  });

  it("measures text and columns as unbounded", () => {
    expect(height({ type: "Text", props: { value: "x" } } as Node)).toBeNaN();
    expect(height({ type: "Stack", props: {}, children: [{ type: "Icon", props: { name: "star" } }] } as Node)).toBeNaN();
    expect(
      height({
        type: "Stack",
        props: { direction: "row", padding: 2 },
        children: [{ type: "Icon", props: { name: "x", size: 20 } }],
      } as Node),
    ).toBe(24);
  });
});

describe("the gallery", () => {
  it("has a page per component group", () => {
    expect(gallery().tabs().map(text)).toEqual(["Layout", "Content", "Controls", "Display", "Feedback", "Selection", "Widgets"]);
  });

  it("switches to the custom theme live: the toggle re-renders every page with its tokens", () => {
    const g = gallery();
    const accent = CUSTOM_THEME.colors?.accent as string;
    expect(JSON.stringify(g.view.tree)).not.toContain(accent);
    g.theme("Custom");
    for (const tab of g.tabs().map(text)) {
      g.open(tab);
      expect(JSON.stringify(g.view.tree), tab).toContain(accent);
    }
    g.theme("Dark");
    expect(JSON.stringify(g.view.tree)).not.toContain(accent);
  });

  it("keeps its largest tree far within the core's 2,000 nodes and depth 32 (spec §10.2)", () => {
    const g = gallery();
    const sizes: Record<string, [number, number]> = {};
    for (const theme of ["Dark", "Custom"] as const) {
      g.theme(theme);
      for (const tab of g.tabs().map(text)) {
        g.open(tab);
        const tree = g.view.tree as Node;
        sizes[`${theme} ${tab}`] = [nodes(tree).length, depth(tree)];
      }
    }
    const [largest, count] = Object.entries(sizes)
      .map(([page, [n]]) => [page, n] as const)
      .reduce((a, b) => (b[1] > a[1] ? b : a));
    const deepest = Math.max(...Object.values(sizes).map(([, d]) => d));
    expect([largest, count, deepest]).toEqual(["Dark Widgets", 110, 9]);
    expect(count).toBeLessThan(2000);
    expect(deepest).toBeLessThanOrEqual(32);
  });

  it("answers every control on every page without throwing", () => {
    const g = gallery();
    const changes: Record<string, unknown> = { Toggle: true, Slider: 3, TextField: "note" };
    const values: Record<string, unknown> = { onCommit: 3, onSubmit: "note" };
    // The page's own controls first: the tabs and the theme switch above them would unmount it.
    const fireAll = () => {
      for (const node of nodes(g.view.tree).reverse()) {
        for (const handler of Object.keys(node.handlers ?? {})) {
          const value = handler === "onChange" ? changes[node.type] : values[handler];
          g.view.fire(node, handler, value);
          g.view.rerender();
        }
      }
    };
    for (const tab of g.tabs().map(text)) {
      g.open(tab);
      fireAll();
      // Again once its timers ran (the toast dismissed), since pressing the tabs above left the page.
      g.open(tab);
      vi.runAllTimers();
      g.view.rerender();
      fireAll();
    }
    expect(g.view.tree).not.toBeNull();
    g.view.unmount();
  });
});
