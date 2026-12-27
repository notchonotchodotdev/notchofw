import { icons } from "lucide";
import { describe, expect, it } from "vitest";
import curated from "../../../crates/notcho-protocol/generated/icons.json" with { type: "json" };
import type { Node } from "../src/protocol.ts";
import { THROTTLE_MS } from "../src/render/components.ts";
import { menuPosition } from "../src/render/menu.ts";
import { setup } from "./dom.ts";

const text = (value: string, extra: Record<string, unknown> = {}): Node => ({ type: "Text", props: { value, ...extra } }) as Node;
const stack = (children: Node[], props: Record<string, unknown> = {}): Node => ({ type: "Stack", props, children }) as Node;
const slider = (value: number, extra: Record<string, unknown> = {}): Node =>
  ({ type: "Slider", props: { value, min: 0, max: 10, ...extra }, handlers: { onChange: "1.1", onCommit: "1.2" } }) as Node;
const toggle = (value: boolean): Node => ({ type: "Toggle", props: { value, label: "Wi-Fi" }, handlers: { onChange: "1.3" } }) as Node;
const field = (value: string): Node =>
  ({ type: "TextField", props: { value, placeholder: "Name" }, handlers: { onChange: "1.4", onSubmit: "1.5" } }) as Node;

describe("Renderer: tree and layout (§10.6)", () => {
  it("draws nothing for an empty slot", () => {
    const { root, draw } = setup();
    draw(text("a"));
    draw(null);
    expect(root.innerHTML).toBe("");
  });

  it("Stack is a flex box with its direction, spacing, alignment and justification", () => {
    const { one, draw } = setup();
    draw(stack([text("a"), text("b")], { direction: "row", spacing: 4, align: "stretch", justify: "between" }));
    const box = one('[data-type="Stack"]');
    expect(box.style.display).toBe("flex");
    expect(box.style.flexDirection).toBe("row");
    expect(box.style.gap).toBe("4px");
    expect(box.style.alignItems).toBe("stretch");
    expect(box.style.justifyContent).toBe("space-between");
    expect(box.children).toHaveLength(2);
  });

  it("Stack defaults to a column, aligned and justified at the start", () => {
    const { one, draw } = setup();
    draw(stack([]));
    const box = one('[data-type="Stack"]');
    expect(box.style.flexDirection).toBe("column");
    expect(box.style.gap).toBe("0px");
    expect(box.style.alignItems).toBe("flex-start");
    expect(box.style.justifyContent).toBe("flex-start");
    draw(stack([], { align: "center", justify: "end" }));
    expect(box.style.alignItems).toBe("center");
    expect(box.style.justifyContent).toBe("flex-end");
    draw(stack([], { align: "end", justify: "center" }));
    expect(box.style.alignItems).toBe("flex-end");
    expect(box.style.justifyContent).toBe("center");
  });

  it("layout props apply to every component, and are cleared when dropped", () => {
    const { one, draw } = setup();
    draw(text("a", { padding: 2, width: 10, height: 12, minWidth: 5, maxWidth: 20, grow: 1 }));
    const el = one('[data-type="Text"]');
    expect([el.style.padding, el.style.width, el.style.height, el.style.minWidth, el.style.maxWidth, el.style.flexGrow]).toEqual([
      "2px",
      "10px",
      "12px",
      "10px",
      "20px",
      "1",
    ]);
    draw(text("a"));
    expect([el.style.padding, el.style.width, el.style.flexGrow]).toEqual(["", "", ""]);
  });

  it("a node's smallest size is its set size, or else its minWidth or nothing, as in SwiftUI (docs/parity.md)", () => {
    const { one, draw } = setup();
    draw(text("a", { width: 10, height: 12 }));
    const el = one('[data-type="Text"]');
    expect([el.style.minWidth, el.style.minHeight]).toEqual(["10px", "12px"]);
    draw(text("a", { width: 30, minWidth: 5, maxWidth: 20 }));
    expect(el.style.minWidth).toBe("20px");
    draw(text("a", { width: 30, minWidth: 25, maxWidth: 20 }));
    expect(el.style.minWidth).toBe("25px");
    draw(text("a", { minWidth: 5 }));
    expect([el.style.minWidth, el.style.minHeight]).toEqual(["5px", "0px"]);
    draw(text("a"));
    expect([el.style.minWidth, el.style.minHeight]).toEqual(["0px", "0px"]);
  });

  it.each([
    ["a text field without a width", field("x"), "width"],
    ["a slider without a width", slider(1), "width"],
    ["a progress bar", { type: "ProgressBar", props: {} } as Node, "width"],
    ["a slider with a width", slider(1, { width: 40 }), undefined],
    ["a text", text("a"), undefined],
    ["a row with a growing child", stack([text("a", { grow: 1 })], { direction: "row" }), "width"],
    ["a row with a Spacer", stack([{ type: "Spacer", props: {} } as Node], { direction: "row" }), "width"],
    ["a row spreading two children", stack([text("a"), text("b")], { direction: "row", justify: "between" }), "width"],
    ["a row spreading one child", stack([text("a")], { direction: "row", justify: "between" }), undefined],
    ["a row whose child doesn't grow", stack([text("a", { grow: 0 })], { direction: "row" }), undefined],
    ["a row with a width", stack([text("a", { grow: 1 })], { direction: "row", width: 50 }), undefined],
    ["a column with a growing child", stack([text("a", { grow: 1 })]), "height"],
    ["a column with a height", stack([text("a", { grow: 1 })], { height: 50 }), undefined],
    ["a column with a width", stack([text("a", { grow: 1 })], { width: 50 }), "height"],
    ["a column that stretches", stack([text("a")], { align: "stretch" }), "width"],
    ["a row that stretches and grows", stack([text("a", { grow: 1 })], { direction: "row", align: "stretch" }), "width height"],
    ["a row that stretches with a height", stack([text("a")], { direction: "row", align: "stretch", height: 9 }), undefined],
  ])("%s fills %s when offered more (docs/parity.md)", (_, node, fills) => {
    const { root, draw } = setup();
    draw(node);
    expect((root.firstElementChild as HTMLElement).dataset.fills).toBe(fills);
  });

  it.each([
    ["a list with a divider", { type: "List", props: {}, children: [text("a"), { type: "Divider", props: {} }] } as Node, "width"],
    ["a row with a divider", stack([text("a"), { type: "Divider", props: {} } as Node], { direction: "row" }), "height"],
    ["an overlay with a divider", { type: "Overlay", props: {}, children: [{ type: "Divider", props: {} }] } as Node, undefined],
    ["an overlay with a growing child", { type: "Overlay", props: {}, children: [text("a", { grow: 1 })] } as Node, undefined],
    ["a pressable with a growing child", { type: "Pressable", props: {}, children: [text("a", { grow: 1 })] } as Node, "height"],
    ["an overlay with a slider", { type: "Overlay", props: {}, children: [slider(1)] } as Node, "width"],
    ["a column holding a filling child", stack([stack([slider(1)])]), "width"],
    ["a row holding a column that fills its height", stack([stack([text("a", { grow: 1 })])], { direction: "row" }), "height"],
    ["a sized column holding a filling child", stack([slider(1)], { width: 20 }), undefined],
    ["a pressable with a slider", { type: "Pressable", props: {}, handlers: { onPress: "1.9" }, children: [slider(1)] } as Node, "width"],
  ])("%s fills %s, from its children (docs/parity.md)", (_, node, fills) => {
    const { root, draw } = setup();
    draw(node);
    expect((root.firstElementChild as HTMLElement).dataset.fills).toBe(fills);
  });

  it("a divider stretches across its list or stack, and a filling child across an overlay", () => {
    const { root, draw } = setup();
    const top = () => root.firstElementChild as HTMLElement;
    const item = (i: number) => top().children[i] as HTMLElement;
    draw({ type: "List", props: {}, children: [{ type: "Divider", props: {} }, text("a")] } as Node);
    expect([item(0).style.alignSelf, item(1).style.alignSelf]).toEqual(["stretch", ""]);
    draw({ type: "Overlay", props: {}, children: [slider(1), stack([text("a", { grow: 1 })]), text("a")] } as Node);
    expect([0, 1, 2].map((i) => [item(i).style.justifySelf, item(i).style.alignSelf])).toEqual([
      ["stretch", ""],
      ["", "stretch"],
      ["", ""],
    ]);
    draw({ type: "Pressable", props: {}, children: [slider(1)] } as Node);
    expect(item(0).style.alignSelf).toBe("stretch");
  });

  it("a stack's filling children take its whole length along it, and stretch across it", () => {
    const { root, draw } = setup();
    const children = [
      slider(1),
      slider(1, { grow: 1 }),
      stack([text("a", { grow: 1 })]),
      text("a"),
      { type: "Spacer", props: { minLength: 4 } } as Node,
      stack([text("a", { grow: 1 })], { direction: "row", align: "stretch" }),
    ];
    draw(stack(children, { direction: "row" }));
    const items = () => Array.from((root.firstElementChild as HTMLElement).children) as HTMLElement[];
    expect(items().map((item) => [item.style.flexBasis, item.style.alignSelf])).toEqual([
      ["100%", ""],
      ["", ""],
      ["", "stretch"],
      ["", ""],
      ["4px", ""],
      ["100%", "stretch"],
    ]);
    draw(stack(children));
    expect(items().map((item) => [item.style.flexBasis, item.style.alignSelf])).toEqual([
      ["", "stretch"],
      ["", "stretch"],
      ["100%", ""],
      ["", ""],
      ["4px", ""],
      ["100%", "stretch"],
    ]);
  });

  it.each(["Stack", "Overlay"])("%s draws its box style, the border inside the box, and clears it when dropped", (type) => {
    const { one, draw } = setup();
    const box = (props: Record<string, unknown>) => ({ type, props, children: [text("a")] }) as Node;
    draw(box({ background: "#2C2C2E", radius: 12, borderColor: "orange", borderWidth: 2 }));
    const el = one(`[data-type="${type}"]`);
    expect(el.style.backgroundColor).toBe("#2C2C2E");
    expect(el.style.borderRadius).toBe("12px");
    // An outline inset by its width: inside the box, so it moves no layout and never leaves a compact slot.
    expect([el.style.outlineWidth, el.style.outlineStyle, el.style.outlineColor, el.style.outlineOffset]).toEqual([
      "2px",
      "solid",
      "var(--notcho-orange)",
      "-2px",
    ]);
    draw(box({}));
    const { backgroundColor, borderRadius, overflow, outlineStyle, outlineWidth, outlineColor, outlineOffset } = el.style;
    expect([backgroundColor, borderRadius, overflow, outlineStyle, outlineWidth, outlineColor, outlineOffset]).toEqual([
      "",
      "",
      "",
      "",
      "",
      "",
      "",
    ]);
  });

  it("a background clips the children to the radius, and only a rounded box clips", () => {
    const { one, draw } = setup();
    draw(stack([text("a")], { background: "blue", radius: 20 }));
    const el = one('[data-type="Stack"]');
    expect(el.style.overflow).toBe("hidden");
    draw(stack([text("a")], { background: "blue" }));
    expect(el.style.overflow).toBe("");
    draw(stack([text("a")], { background: "blue", radius: 0 }));
    expect(el.style.overflow).toBe("");
  });

  it("a radius above half the side is drawn as given: CSS scales overlapping corners into a capsule", () => {
    const { one, draw } = setup();
    draw(stack([], { width: 24, height: 14, radius: 100 }));
    expect(one('[data-type="Stack"]').style.borderRadius).toBe("100px");
  });

  it("a border width alone takes the default border colour, a colour alone a 1 pt width, a 0 width none", () => {
    const { one, draw } = setup();
    draw(stack([], { borderWidth: 3 }));
    const el = one('[data-type="Stack"]');
    expect([el.style.outlineWidth, el.style.outlineColor]).toEqual(["3px", "var(--notcho-tertiary)"]);
    draw(stack([], { borderColor: "#FFF" }));
    expect([el.style.outlineWidth, el.style.outlineColor, el.style.outlineOffset]).toEqual(["1px", "#FFF", "-1px"]);
    draw(stack([], { borderColor: "#FFF", borderWidth: 0 }));
    expect([el.style.outlineStyle, el.style.outlineOffset]).toEqual(["", ""]);
  });

  it("opacity applies to every component, and is cleared when dropped", () => {
    const { one, draw } = setup();
    draw(stack([text("a", { opacity: 0.5 }), { type: "Icon", props: { name: "bell", opacity: 0 } } as Node], { opacity: 1 }));
    expect(one('[data-type="Stack"]').style.opacity).toBe("1");
    expect(one('[data-type="Text"]').style.opacity).toBe("0.5");
    expect(one('[data-type="Icon"]').style.opacity).toBe("0");
    draw(stack([text("a")]));
    expect(one('[data-type="Text"]').style.opacity).toBe("");
  });

  it("box style leaves a right-to-left row mirrored", () => {
    const { root, one, renderer, draw } = setup();
    renderer.setRightToLeft(true);
    draw(stack([text("a"), text("b")], { direction: "row", background: "red", radius: 8 }));
    expect(root.getAttribute("dir")).toBe("rtl");
    expect(one('[data-type="Stack"]').style.flexDirection).toBe("row");
  });

  it("Overlay stacks its children in one cell, aligned by logical edges", () => {
    const { one, draw } = setup();
    draw({ type: "Overlay", props: { align: "bottomEnd" }, children: [text("a"), text("b")] } as Node);
    const box = one('[data-type="Overlay"]');
    expect(box.style.display).toBe("grid");
    expect(box.style.alignItems).toBe("end");
    expect(box.style.justifyItems).toBe("end");
    for (const child of Array.from(box.children)) expect((child as HTMLElement).style.gridArea).toBe("1 / 1");
    draw({ type: "Overlay", props: { align: "topStart" }, children: [] } as Node);
    expect([box.style.alignItems, box.style.justifyItems]).toEqual(["start", "start"]);
    draw({ type: "Overlay", props: {}, children: [] } as Node);
    expect([box.style.alignItems, box.style.justifyItems]).toEqual(["center", "center"]);
    const aligned = {
      top: ["start", "center"],
      topEnd: ["start", "end"],
      start: ["center", "start"],
      end: ["center", "end"],
      bottomStart: ["end", "start"],
      bottom: ["end", "center"],
    };
    for (const [align, expected] of Object.entries(aligned)) {
      draw({ type: "Overlay", props: { align }, children: [] } as Node);
      expect([box.style.alignItems, box.style.justifyItems], align).toEqual(expected);
    }
  });

  it("Spacer fills free space from its minimum length", () => {
    const { one, draw } = setup();
    draw({ type: "Spacer", props: { minLength: 8 } } as Node);
    const el = one('[data-type="Spacer"]');
    expect([el.style.flexGrow, el.style.flexBasis, el.style.flexShrink]).toEqual(["1", "8px", "0"]);
    draw({ type: "Spacer", props: {} } as Node);
    expect(el.style.flexBasis).toBe("0px");
  });

  it("List and Divider", () => {
    const { one, draw } = setup();
    draw({ type: "List", props: {}, children: [{ type: "Divider", props: {} }] } as Node);
    const list = one('[data-type="List"]');
    expect([list.getAttribute("role"), list.style.display, list.style.flexDirection]).toEqual(["list", "flex", "column"]);
    expect(one('[data-type="Divider"]').tagName).toBe("HR");
  });

  it("right-to-left mirrors rows through the layout direction", () => {
    const { root, renderer } = setup();
    renderer.setRightToLeft(true);
    expect(root.getAttribute("dir")).toBe("rtl");
    renderer.setRightToLeft(false);
    expect(root.getAttribute("dir")).toBe("ltr");
  });

  it("accessibility props become ARIA attributes", () => {
    const { one, draw } = setup();
    draw({ type: "Button", props: { icon: "play", accessibilityLabel: "Play", accessibilityHidden: true }, handlers: {} } as Node);
    const button = one("button");
    expect(button.textContent).toBe("");
    expect(button.getAttribute("aria-label")).toBe("Play");
    expect(button.getAttribute("aria-hidden")).toBe("true");
    draw({ type: "Button", props: { label: "Go" } } as Node);
    expect(button.hasAttribute("aria-label")).toBe(false);
    expect(button.hasAttribute("aria-hidden")).toBe(false);
  });
});

describe("Renderer: reconciling", () => {
  it("keeps elements of the same type and key across frames", () => {
    const { one, draw } = setup();
    draw(stack([text("a")]));
    const before = one('[data-type="Text"]');
    draw(stack([text("b")]), 2);
    expect(one('[data-type="Text"]')).toBe(before);
    expect(before.textContent).toBe("b");
  });

  it("replaces an element whose type or key changed, and drops extra children", () => {
    const { root, one, draw } = setup();
    draw(stack([text("a"), text("b")]));
    const first = one('[data-type="Text"]');
    draw(stack([{ ...text("a"), key: "k" } as Node]), 2);
    expect(one('[data-type="Text"]')).not.toBe(first);
    expect(root.querySelectorAll('[data-type="Text"]')).toHaveLength(1);
    draw(stack([{ type: "Divider", props: {} } as Node]), 3);
    expect(root.querySelectorAll('[data-type="Text"]')).toHaveLength(0);
    draw({ type: "Divider", props: {} } as Node, 4);
    expect(root.children).toHaveLength(1);
  });

  it("empties a container whose children all went, which the core sends with no children", () => {
    const { root, draw } = setup();
    draw(stack([text("a")]));
    draw({ type: "Stack", props: {} } as Node, 2);
    expect(root.querySelectorAll('[data-type="Text"]')).toHaveLength(0);
  });
});

describe("Renderer: components", () => {
  it("Text shows its value, style, weight, colour and line limit", () => {
    const { one, draw } = setup();
    draw(text("hi", { style: "headline", weight: "bold", color: "accent", lines: 2 }));
    const el = one('[data-type="Text"]');
    expect(el.textContent).toBe("hi");
    expect(el.className).toBe("text-headline");
    expect(el.style.fontWeight).toBe("700");
    expect(el.style.color).toBe("var(--notcho-accent)");
    expect(el.style.getPropertyValue("--lines")).toBe("2");
    expect(el.getAttribute("data-lines")).toBe("");
    draw(text("hi", { color: "#ff000080" }));
    expect(el.className).toBe("text-body");
    expect(el.style.fontWeight).toBe("400");
    expect(el.style.color).toBe("#ff000080");
    expect(el.style.getPropertyValue("--lines")).toBe("");
    expect(el.hasAttribute("data-lines")).toBe(false);
  });

  it("Text may ask for tabular digits, proportional by default", () => {
    const { one, draw } = setup();
    draw(text("12:00", { tabularDigits: true }));
    const el = one('[data-type="Text"]');
    expect(el.style.fontVariantNumeric).toBe("tabular-nums");
    draw(text("12:00"));
    expect(el.style.fontVariantNumeric).toBe("");
  });

  it("DateText takes Text's style, weight and colour, with tabular digits unless turned off", () => {
    const { one, draw } = setup();
    draw({ type: "DateText", props: { style: "clock" } } as Node);
    const el = one('[data-type="DateText"]');
    expect([el.className, el.style.fontWeight, el.style.color, el.style.fontVariantNumeric]).toEqual([
      "text-body",
      "400",
      "",
      "tabular-nums",
    ]);
    draw({
      type: "DateText",
      props: { style: "timer", date: 0, textStyle: "largeTitle", weight: "semibold", color: "#6EE7A0", tabularDigits: false },
    } as Node);
    expect([el.className, el.style.fontWeight, el.style.color, el.style.fontVariantNumeric]).toEqual([
      "text-largeTitle",
      "600",
      "#6EE7A0",
      "",
    ]);
  });

  it("a Text with neither value nor format shows nothing", () => {
    const { one, draw } = setup();
    draw({ type: "Text", props: {} } as Node);
    expect(one('[data-type="Text"]').textContent).toBe("");
  });

  it("Text weights", () => {
    const { one, draw } = setup();
    const weights = { regular: "400", medium: "500", semibold: "600", bold: "700" };
    for (const [weight, css] of Object.entries(weights)) {
      draw(text("w", { weight }));
      expect(one('[data-type="Text"]').style.fontWeight).toBe(css);
    }
  });

  it("formatted Text is formatted in the locale", () => {
    const { one, draw } = setup();
    draw({ type: "Text", props: { format: { number: { value: 0.5, style: "percent" } } } } as Node);
    expect(one('[data-type="Text"]').textContent).toBe("50%");
  });

  it("Icon draws circle as Lucide's outline and circle-filled as it filled in the current colour (§10.5)", () => {
    const { one, draw } = setup();
    draw({ type: "Icon", props: { name: "circle", size: 8 } } as Node);
    const svg = () => one('[data-type="Icon"] svg');
    expect([svg().getAttribute("data-lucide"), svg().getAttribute("fill")]).toEqual(["circle", "none"]);
    draw({ type: "Icon", props: { name: "circle-filled", size: 8 } } as Node);
    expect([svg().getAttribute("data-lucide"), svg().getAttribute("fill")]).toEqual(["circle", "currentColor"]);
  });

  it("Icon names its icon, sized", () => {
    const { one, draw } = setup();
    draw({ type: "Icon", props: { name: "play", size: 20, color: "red" } } as Node);
    const icon = one('[data-type="Icon"]');
    expect(icon.dataset.icon).toBe("play");
    expect([icon.style.width, icon.style.height, icon.style.color]).toEqual(["20px", "20px", "var(--notcho-red)"]);
    draw({ type: "Icon", props: { name: "pause" } } as Node);
    expect([icon.dataset.icon, icon.style.width]).toEqual(["pause", "16px"]);
  });

  it("Icon draws every curated name as its Lucide glyph (§10.4)", () => {
    const { one, draw } = setup();
    const pascal = (name: string) => name.replace(/(?:^|-)([a-z0-9])/g, (_, c: string) => c.toUpperCase());
    for (const [name, { lucide }] of Object.entries(curated)) {
      draw({ type: "Icon", props: { name } } as Node);
      const svg = one('[data-type="Icon"] > svg');
      expect(svg.getAttribute("data-lucide")).toBe(lucide);
      expect(svg.children.length).toBe(icons[pascal(lucide) as keyof typeof icons].length);
    }
  });

  it("Icon's glyph is stroked in the current colour, filling its box", () => {
    const { one, draw } = setup();
    draw({ type: "Icon", props: { name: "alert" } } as Node);
    const svg = one('[data-type="Icon"] > svg');
    expect(svg.namespaceURI).toBe("http://www.w3.org/2000/svg");
    const attrs = ["viewBox", "fill", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin", "width", "height"];
    expect(attrs.map((a) => svg.getAttribute(a))).toEqual(["0 0 24 24", "none", "currentColor", "2", "round", "round", "100%", "100%"]);
    const path = one('[data-type="Icon"] path');
    expect(path.namespaceURI).toBe("http://www.w3.org/2000/svg");
    expect(path.getAttribute("d")).toBe(icons.TriangleExclamationPoint[0]?.[1].d);
  });

  it("Icon keeps its glyph while the name stays, and swaps it when the name changes", () => {
    const { one, draw } = setup();
    draw({ type: "Icon", props: { name: "play" } } as Node);
    const first = one('[data-type="Icon"] > svg');
    draw({ type: "Icon", props: { name: "play", size: 30 } } as Node);
    expect(one('[data-type="Icon"] > svg')).toBe(first);
    draw({ type: "Icon", props: { name: "pause" } } as Node);
    expect(one('[data-type="Icon"] > svg').getAttribute("data-lucide")).toBe("pause");
    expect(one('[data-type="Icon"]').children.length).toBe(1);
  });

  it("Icon with a name outside the curated set draws nothing", () => {
    const { one, draw } = setup();
    draw({ type: "Icon", props: { name: "play" } } as Node);
    for (const name of ["no-such-icon", "constructor", "__proto__"]) {
      draw({ type: "Icon", props: { name } } as Node);
      expect([one('[data-type="Icon"]').dataset.icon, one('[data-type="Icon"]').childNodes.length]).toEqual([name, 0]);
    }
  });

  it("Image keeps its box, fit and radius", () => {
    const { one, draw } = setup();
    draw({ type: "Image", props: { src: "assets/a.png", width: 30, height: 20, fit: "cover", radius: 4 } } as Node);
    const image = one('[data-type="Image"]');
    expect(image.dataset.src).toBe("assets/a.png");
    expect([image.style.width, image.style.height, image.style.objectFit, image.style.borderRadius]).toEqual([
      "30px",
      "20px",
      "cover",
      "4px",
    ]);
    draw({ type: "Image", props: { src: "assets/b.png" } } as Node);
    expect([image.style.objectFit, image.style.borderRadius]).toEqual(["contain", "0px"]);
  });

  it("Image draws the core's pixels once they are ready, and is a placeholder until then", () => {
    const { one, renderer } = setup();
    const tree = (src: string, fit: "contain" | "cover" = "contain") =>
      ({
        type: "Stack",
        props: {},
        children: [
          { type: "Image", props: { src, width: 30, height: 20, fit } },
          { type: "Image", props: { src } },
        ],
      }) as Node;
    renderer.render(tree("https://example.com/a.png"), 1);
    const image = one<HTMLImageElement>('[data-type="Image"]');
    expect(image.tagName).toBe("IMG");
    expect(image.getAttribute("alt")).toBe("");
    expect(image.hasAttribute("src")).toBe(false);
    renderer.render(tree("https://example.com/a.png", "cover"), 2, { "https://example.com/a.png": "/images/1.png?token=t" });
    const both = Array.from(image.parentElement?.children ?? []).map((el) => el.getAttribute("src"));
    expect(both).toEqual(["/images/1.png?token=t", "/images/1.png?token=t"]);
    expect(image.style.objectFit).toBe("cover");
    renderer.render(tree("https://example.com/b.png"), 3, { "https://example.com/a.png": "/images/1.png?token=t" });
    expect(image.hasAttribute("src")).toBe(false);
  });

  it("Button shows its label and icon, and presses", () => {
    const { one, draw, fire, events } = setup();
    draw({ type: "Button", props: { label: "Go", icon: "play", variant: "primary" }, handlers: { onPress: "1.9" } } as Node, 4);
    const button = one<HTMLButtonElement>("button");
    expect(button.textContent).toBe("Go");
    expect(button.querySelector('[data-icon="play"] > svg')?.getAttribute("data-lucide")).toBe("play");
    expect(button.className).toBe("button-primary");
    fire(button, "click");
    expect(events()).toEqual([["1.9", null, 4]]);
    draw({ type: "Button", props: { label: "Off" } } as Node, 5);
    expect(button.textContent).toBe("Off");
    expect(button.querySelector("[data-icon]")).toBeNull();
    expect(button.className).toBe("button-secondary");
    expect(button.disabled).toBe(true);
    fire(button, "click");
    expect(events()).toHaveLength(1);
  });

  it("Button takes its tint: a primary button's fill, another's label, cleared when dropped", () => {
    const { one, draw } = setup();
    draw({ type: "Button", props: { label: "Skip", variant: "plain", color: "mint" }, handlers: { onPress: "1.9" } } as Node);
    const button = one<HTMLButtonElement>("button");
    expect([button.style.backgroundColor, button.style.color]).toEqual(["", "var(--notcho-mint)"]);
    draw({ type: "Button", props: { label: "Start", variant: "primary", color: "#FFB547" }, handlers: { onPress: "1.9" } } as Node);
    expect([button.style.backgroundColor, button.style.color]).toEqual(["#FFB547", ""]);
    draw({ type: "Button", props: { label: "Skip" }, handlers: { onPress: "1.9" } } as Node);
    expect([button.style.backgroundColor, button.style.color]).toEqual(["", ""]);
  });

  it("Slider takes its tint as its accent colour", () => {
    const { one, draw } = setup();
    draw(slider(2, { color: "orange" }));
    const range = one<HTMLInputElement>('input[type="range"]');
    expect(range.style.accentColor).toBe("var(--notcho-orange)");
    draw(slider(2));
    expect(range.style.accentColor).toBe("");
  });

  it("ProgressBar shows its value, or none while indeterminate", () => {
    const { one, draw } = setup();
    draw({ type: "ProgressBar", props: { value: 0.4, color: "green" } } as Node);
    const bar = one<HTMLProgressElement>("progress");
    expect([bar.getAttribute("value"), bar.getAttribute("max"), bar.style.accentColor]).toEqual(["0.4", "1", "var(--notcho-green)"]);
    draw({ type: "ProgressBar", props: { color: "orange" } } as Node);
    // An indeterminate bar's sliding segment is drawn in its text colour (style.css).
    expect([bar.hasAttribute("value"), bar.style.color]).toEqual([false, "var(--notcho-orange)"]);
    draw({ type: "ProgressBar", props: {} } as Node);
    expect([bar.style.accentColor, bar.style.color]).toEqual(["", ""]);
  });

  it("ProgressRing draws an arc of its value", () => {
    const { one, draw } = setup();
    draw({ type: "ProgressRing", props: { value: 0.25, size: 40, lineWidth: 4 } } as Node);
    const ring = one('[data-type="ProgressRing"]');
    const arc = ring.querySelector("circle:last-child") as Element;
    expect([ring.style.width, ring.style.height]).toEqual(["40px", "40px"]);
    expect(arc.getAttribute("stroke-width")).toBe("4");
    expect(arc.getAttribute("pathLength")).toBe("1");
    expect(arc.getAttribute("stroke-dasharray")).toBe("0.25 1");
    expect(ring.getAttribute("aria-valuenow")).toBe("0.25");
    expect(ring.getAttribute("role")).toBe("progressbar");
    expect(ring.classList.contains("indeterminate")).toBe(false);
    const svg = ring.querySelector("svg") as Element;
    expect([svg.namespaceURI, svg.getAttribute("viewBox")]).toEqual(["http://www.w3.org/2000/svg", "0 0 1 1"]);
    expect(["cx", "cy", "fill", "r"].map((name) => arc.getAttribute(name))).toEqual(["0.5", "0.5", "none", "0.45"]);
    draw({ type: "ProgressRing", props: {} } as Node);
    expect([ring.style.width, arc.getAttribute("stroke-width"), arc.getAttribute("stroke-dasharray")]).toEqual(["20px", "3", "0.25 1"]);
    expect(ring.hasAttribute("aria-valuenow")).toBe(false);
    expect(ring.classList.contains("indeterminate")).toBe(true);
  });
});

describe("Renderer: Text marquee (§10.5)", () => {
  const song = (marquee: unknown, extra: Record<string, unknown> = {}) =>
    ({ type: "Text", props: { value: "A long song title", marquee, ...extra } }) as Node;
  /** Lays the marquee out as a browser would, its text `text` wide in a box `box` wide, and draws `tree` again. */
  function laidOut(el: HTMLElement, text: number, box: number, redraw: () => void) {
    Object.defineProperty(el.querySelector(".marquee > span"), "offsetWidth", { configurable: true, get: () => text });
    Object.defineProperty(el, "clientWidth", { configurable: true, get: () => box });
    redraw();
  }

  it("draws the text on one line with a hidden copy, still while it fits", () => {
    const { one, draw } = setup();
    draw(song(true));
    const el = one('[data-type="Text"]');
    laidOut(el, 80, 80, () => draw(song(true), 2));
    expect(el.dataset.marquee).toBe("still");
    const [text, copy] = Array.from(el.querySelectorAll(".marquee > span"));
    expect([text?.textContent, copy?.textContent, copy?.getAttribute("aria-hidden")]).toEqual([
      "A long song title",
      "A long song title",
      "true",
    ]);
    expect([el.style.getPropertyValue("--marquee-speed"), el.style.getPropertyValue("--marquee-delay")]).toEqual(["30", "1.5s"]);
  });

  it("scrolls text that overflows its box, a loop being the text and the 24 px gap, at its speed after its delay", () => {
    const { one, draw } = setup();
    draw(song({ speed: 60, delay: 0 }));
    const el = one('[data-type="Text"]');
    laidOut(el, 200, 80, () => draw(song({ speed: 60, delay: 0 }), 2));
    expect(el.dataset.marquee).toBe("scrolling");
    expect(el.style.getPropertyValue("--marquee-distance")).toBe("224");
    expect([el.style.getPropertyValue("--marquee-speed"), el.style.getPropertyValue("--marquee-delay")]).toEqual(["60", "0s"]);
    // A copy of the defaults: an options object may leave either out.
    draw(song({}, { lines: 2 }));
    expect([el.style.getPropertyValue("--marquee-speed"), el.style.getPropertyValue("--marquee-delay")]).toEqual(["30", "1.5s"]);
    expect(el.hasAttribute("data-lines"), "one line whatever its lines").toBe(false);
  });

  it("keeps the moving text across renders, so a new frame doesn't restart it, and takes a new value", () => {
    const { one, draw } = setup();
    draw(song(true));
    const track = one(".marquee");
    draw(song(true, { color: "red" }), 2);
    expect(one(".marquee")).toBe(track);
    draw({ type: "Text", props: { value: "Another song", marquee: true } } as Node, 3);
    expect(Array.from(one(".marquee").children).map((span) => span.textContent)).toEqual(["Another song", "Another song"]);
  });

  it("draws a plain text again when the marquee goes, with its line limit", () => {
    const { one, draw } = setup();
    draw(song(true));
    const el = one('[data-type="Text"]');
    laidOut(el, 200, 80, () => draw(song(true), 2));
    expect(el.dataset.marquee).toBe("scrolling");
    draw(song(false, { lines: 1 }), 3);
    expect([el.textContent, el.hasAttribute("data-marquee")]).toEqual(["A long song title", false]);
    expect(el.querySelector(".marquee")).toBeNull();
    expect(el.hasAttribute("data-lines")).toBe(true);
  });
});

describe("Renderer: animation hint (§10.5)", () => {
  it("marks a Stack or an Icon with its animation for the stylesheet, and clears it when it goes or is none", () => {
    const { one, draw } = setup();
    draw(stack([{ type: "Icon", props: { name: "circle-filled", animation: "pulse" } } as Node], { animation: "shimmer" }));
    const box = one('[data-type="Stack"]');
    const dot = one('[data-type="Icon"]');
    expect([box.dataset.animation, dot.dataset.animation]).toEqual(["shimmer", "pulse"]);
    draw(stack([{ type: "Icon", props: { name: "circle-filled" } } as Node], { animation: "none" }), 2);
    expect([box.hasAttribute("data-animation"), dot.hasAttribute("data-animation")]).toEqual([false, false]);
  });
});

describe("Renderer: Sparkline (§10.5)", () => {
  const spark = (props: Record<string, unknown>) => ({ type: "Sparkline", props }) as Node;
  const paths = (el: Element) => Array.from(el.querySelectorAll("path")).map((path) => path.getAttribute("d"));

  it("draws a line of its values left to right, scaled to their own range, 64 × 20 pt in the accent colour", () => {
    const { one, draw } = setup();
    draw(spark({ values: [0, 10, 5] }));
    const el = one('[data-type="Sparkline"]');
    expect(paths(el)).toEqual(["", "M0 1L0.5 0L1 0.5"]);
    expect([el.style.width, el.style.height, el.style.color]).toEqual(["64px", "20px", "var(--notcho-accent)"]);
    const [line] = Array.from(el.querySelectorAll("path")).slice(1);
    const look = ["stroke-width", "stroke", "fill", "vector-effect", "stroke-linecap", "stroke-linejoin"];
    expect(look.map((name) => line?.getAttribute(name))).toEqual(["1.5", "currentColor", "none", "non-scaling-stroke", "round", "round"]);
    expect(el.querySelector("path")?.getAttribute("fill")).toBe("currentColor");
    const svg = el.querySelector("svg") as Element;
    expect([svg.getAttribute("viewBox"), svg.getAttribute("preserveAspectRatio")]).toEqual(["0 0 1 1", "none"]);
    expect([el.getAttribute("role"), el.getAttribute("aria-valuetext")]).toEqual(["img", "Lowest 0, highest 10, last 5"]);
  });

  it("takes its size, colour, line width and fill, and clamps values to its min and max", () => {
    const { one, draw } = setup();
    draw(spark({ values: [-5, 5, 15], min: 0, max: 10, width: 100, height: 30, color: "green", lineWidth: 3, fill: true }));
    const el = one('[data-type="Sparkline"]');
    expect(paths(el)).toEqual(["M0 1L0 1L0.5 0.5L1 0L1 1Z", "M0 1L0.5 0.5L1 0"]);
    expect([el.style.width, el.style.height, el.style.color]).toEqual(["100px", "30px", "var(--notcho-green)"]);
    expect(el.querySelector("path:last-child")?.getAttribute("stroke-width")).toBe("3");
    expect(el.querySelector("path")?.getAttribute("fill-opacity")).toBe("0.25");
  });

  it("draws bars side by side, filled, from the bottom", () => {
    const { one, draw } = setup();
    draw(spark({ values: [1, 2], kind: "bar", fill: false }));
    const el = one('[data-type="Sparkline"]');
    expect(paths(el)).toEqual(["M0.05 1H0.45V1H0.05ZM0.55 0H0.95V1H0.55Z", ""]);
    expect(el.querySelector("path")?.getAttribute("fill-opacity")).toBe("1");
  });

  it("draws nothing for no values, and says nothing of them", () => {
    const { one, draw } = setup();
    draw(spark({ values: [], fill: true }));
    const el = one('[data-type="Sparkline"]');
    expect(paths(el)).toEqual(["", ""]);
    expect(el.hasAttribute("aria-valuetext")).toBe(false);
    expect(el.style.width).toBe("64px");
  });

  it("draws one value, or values all equal, as a flat line at the middle", () => {
    const { one, draw } = setup();
    draw(spark({ values: [7] }));
    const el = one('[data-type="Sparkline"]');
    expect(paths(el)).toEqual(["", "M0 0.5L1 0.5"]);
    expect(el.getAttribute("aria-valuetext")).toBe("Lowest 7, highest 7, last 7");
    draw(spark({ values: [2, 2, 2], kind: "bar" }));
    expect(paths(el)[0]?.match(/M[\d.]+ 0\.5H/g)).toHaveLength(3);
    // One value with a bound sits at its level.
    draw(spark({ values: [5], min: 0 }));
    expect(paths(el)).toEqual(["", "M0 0L1 0"]);
    draw(spark({ values: [5], min: 0, max: 20 }));
    expect(paths(el)).toEqual(["", "M0 0.75L1 0.75"]);
  });

  it("keeps the plugin's own accessibility value, and doesn't mirror in a right-to-left language", () => {
    const { one, draw, renderer } = setup();
    renderer.setRightToLeft(true);
    draw(spark({ values: [1, 2], accessibilityValue: "Rising" }));
    const el = one('[data-type="Sparkline"]');
    expect(el.getAttribute("aria-valuetext")).toBe("Rising");
    expect(paths(el)).toEqual(["", "M0 1L1 0"]);
  });
});

describe("Renderer: controlled inputs (§10.5)", () => {
  it("Toggle flips at once, sends the new value, and reconciles with the plugin's answer", () => {
    const { one, draw, fire, events } = setup();
    draw(toggle(false), 3);
    const box = one<HTMLInputElement>('input[type="checkbox"]');
    expect(box.getAttribute("role")).toBe("switch");
    expect(box.disabled).toBe(false);
    expect(box.closest("label")?.textContent).toBe("Wi-Fi");
    box.checked = true;
    fire(box, "change");
    expect(events()).toEqual([["1.3", true, 3]]);
    // A redraw of the frame the event came from doesn't undo the flip.
    draw(toggle(false), 3);
    expect(box.checked).toBe(true);
    // The plugin's newer frame decides: here it refused.
    draw(toggle(false), 4);
    expect(box.checked).toBe(false);
  });

  it("Slider sends changes throttled to 30 a second, on the trailing edge, and commits at the end", () => {
    const { one, draw, fire, timers, events } = setup();
    draw(slider(2, { step: 0.5 }), 5);
    const range = one<HTMLInputElement>('input[type="range"]');
    expect(THROTTLE_MS).toBeCloseTo(33.33, 2);
    expect([range.min, range.max, range.step, range.value]).toEqual(["0", "10", "0.5", "2"]);
    fire(range, "pointerdown");
    range.value = "3";
    fire(range, "input");
    range.value = "4";
    fire(range, "input");
    expect(events()).toEqual([]);
    expect(timers.fire()).toEqual([THROTTLE_MS]);
    expect(events()).toEqual([["1.1", 4, 5]]);
    range.value = "5";
    fire(range, "input");
    range.value = "6";
    fire(range, "change");
    expect(events()).toEqual([
      ["1.1", 4, 5],
      ["1.1", 6, 5],
      ["1.2", 6, 5],
    ]);
    expect(timers.fire()).toEqual([]);
  });

  it("Slider keeps the dragged value against a late echo", () => {
    const { one, draw, fire, timers } = setup();
    draw(slider(2), 5);
    const range = one<HTMLInputElement>('input[type="range"]');
    fire(range, "pointerdown");
    range.value = "7";
    fire(range, "input");
    timers.fire();
    // The plugin's frames during the drag echo older values: the user owns the value meanwhile.
    draw(slider(3), 6);
    expect(range.value).toBe("7");
    fire(range, "change");
    // A redraw of the frame the commit came from keeps it; a newer frame applies.
    draw(slider(3), 6);
    expect(range.value).toBe("7");
    draw(slider(7), 7);
    expect(range.value).toBe("7");
    draw(slider(1), 8);
    expect(range.value).toBe("1");
  });

  it("Slider is continuous without a step, and commits without a pending change", () => {
    const { one, draw, fire, events } = setup();
    draw({ type: "Slider", props: { value: 1, min: 0, max: 2 }, handlers: { onChange: "1.1" } } as Node, 2);
    const range = one<HTMLInputElement>('input[type="range"]');
    expect(range.disabled).toBe(false);
    draw({ type: "Slider", props: { value: 1, min: 0, max: 2 }, handlers: { onCommit: "1.2" } } as Node, 2);
    expect([range.step, range.disabled]).toEqual(["any", false]);
    fire(range, "change");
    expect(events()).toEqual([["1.2", 1, 2]]);
  });

  it("an input without handlers is disabled and sends nothing", () => {
    const { one, draw, fire, timers, events } = setup();
    draw({ type: "Slider", props: { value: 1, min: 0, max: 2 } } as Node);
    const range = one<HTMLInputElement>('input[type="range"]');
    expect(range.disabled).toBe(true);
    fire(range, "input");
    timers.fire();
    fire(range, "change");
    draw({ type: "Toggle", props: { value: true, label: "x" } } as Node);
    expect(one<HTMLInputElement>('input[type="checkbox"]').disabled).toBe(true);
    fire(one('input[type="checkbox"]'), "change");
    draw({ type: "TextField", props: { value: "" } } as Node);
    const input = one<HTMLInputElement>('input[type="text"]');
    expect([input.disabled, input.placeholder]).toEqual([true, ""]);
    fire(input, "input");
    fire(input, "keydown", { key: "Enter" });
    expect(events()).toEqual([]);
  });

  it("TextField sends each change, nothing during IME composition, and submits on Enter", () => {
    const { one, draw, fire, events } = setup();
    draw(field(""), 2);
    const input = one<HTMLInputElement>('input[type="text"]');
    expect([input.placeholder, input.disabled]).toEqual(["Name", false]);
    input.value = "a";
    fire(input, "input");
    fire(input, "compositionstart");
    input.value = "aに";
    fire(input, "input");
    fire(input, "keydown", { key: "Enter", isComposing: true });
    input.value = "a日本";
    fire(input, "compositionend");
    fire(input, "keydown", { key: "a" });
    expect(events()).toHaveLength(2);
    fire(input, "keydown", { key: "Enter" });
    expect(events()).toEqual([
      ["1.4", "a", 2],
      ["1.4", "a日本", 2],
      ["1.5", "a日本", 2],
    ]);
  });

  it("a control's value is the plugin's at the first revision, and after a change it has no handler for", () => {
    const { one, draw, fire } = setup();
    draw({ type: "TextField", props: { value: "x" }, handlers: { onSubmit: "1.5" } } as Node, 1);
    const input = one<HTMLInputElement>('input[type="text"]');
    expect([input.value, input.disabled]).toEqual(["x", false]);
    input.value = "typed";
    fire(input, "input");
    draw({ type: "TextField", props: { value: "y" }, handlers: { onSubmit: "1.5" } } as Node, 1);
    expect(input.value).toBe("y");
  });

  it("TextField keeps what was typed against a late echo, and takes newer values", () => {
    const { one, draw, fire } = setup();
    draw(field(""), 2);
    const input = one<HTMLInputElement>('input[type="text"]');
    input.value = "ab";
    fire(input, "input");
    draw(field("a"), 2);
    expect(input.value).toBe("ab");
    draw(field("AB"), 3);
    expect(input.value).toBe("AB");
  });

  it("TextField keeps the text typed since against the plugin's answer to an earlier keystroke", () => {
    const { one, draw, fire } = setup();
    draw(field(""), 2);
    const input = one<HTMLInputElement>('input[type="text"]');
    for (const typed of ["h", "he", "hel"]) {
      input.value = typed;
      fire(input, "input");
    }
    draw(field("h"), 3);
    expect(input.value).toBe("hel");
    draw(field("he"), 4);
    expect(input.value).toBe("hel");
    draw(field("hel"), 5);
    draw(field("x"), 6);
    expect(input.value).toBe("x");
    // The plugin's new value puts the caret at its end.
    expect(input.selectionStart).toBe(1);
  });

  it("TextField keeps only the newest 64 values it sent unanswered", () => {
    const typed65 = () => {
      const { one, draw, fire } = setup();
      draw(field(""), 2);
      const input = one<HTMLInputElement>('input[type="text"]');
      for (let i = 0; i <= 64; i++) {
        input.value = `v${i}`;
        fire(input, "input");
      }
      return { input, draw };
    };
    const oldest = typed65();
    oldest.draw(field("v0"), 3);
    expect(oldest.input.value).toBe("v0");
    const kept = typed65();
    kept.draw(field("v1"), 3);
    expect(kept.input.value).toBe("v64");
  });

  it("TextField takes a value the plugin changed, and its clearing on submit", () => {
    const { one, draw, fire } = setup();
    draw(field(""), 2);
    const input = one<HTMLInputElement>('input[type="text"]');
    for (const typed of ["h", "hi"]) {
      input.value = typed;
      fire(input, "input");
    }
    draw(field("H"), 3);
    expect(input.value).toBe("H");
    input.value = "Hi";
    fire(input, "input");
    fire(input, "keydown", { key: "Enter" });
    draw(field("Hi"), 4);
    draw(field(""), 5);
    expect(input.value).toBe("");
  });

  it("TextField waits for the answer to a value typed twice, and after a composition", () => {
    const { one, draw, fire } = setup();
    draw(field(""), 2);
    const input = one<HTMLInputElement>('input[type="text"]');
    for (const typed of ["a", "ab", "a"]) {
      input.value = typed;
      fire(input, "input");
    }
    draw(field("a"), 3);
    draw(field("ab"), 4);
    expect(input.value).toBe("a");
    // The second a is still unanswered when a composition follows it.
    fire(input, "compositionstart");
    input.value = "aに";
    draw(field("a"), 6);
    expect(input.value).toBe("aに");
    input.value = "a日";
    fire(input, "compositionend");
    draw(field("a"), 7);
    expect(input.value).toBe("a日");
    draw(field("b"), 8);
    expect(input.value).toBe("b");
  });

  it("TextField forgets an answer once drawn, and takes the answer to the latest value over a change never sent", () => {
    const { one, draw, fire } = setup();
    draw(field(""), 2);
    const input = one<HTMLInputElement>('input[type="text"]');
    for (const typed of ["h", "he", "hel"]) {
      input.value = typed;
      fire(input, "input");
    }
    draw(field("h"), 3);
    draw(field("h"), 4);
    expect(input.value).toBe("h");
    const submitOnly = (value: string) => ({ type: "TextField", props: { value }, handlers: { onSubmit: "1.5" } }) as Node;
    draw(submitOnly(""), 5);
    input.value = "x";
    fire(input, "keydown", { key: "Enter" });
    input.value = "xy";
    fire(input, "input");
    draw(submitOnly("x"), 6);
    expect(input.value).toBe("x");
  });

  it("a drag's change and commit of one value wait for one answer", () => {
    const { one, draw, fire } = setup();
    draw(slider(2), 2);
    const range = one<HTMLInputElement>('input[type="range"]');
    fire(range, "pointerdown");
    range.value = "6";
    fire(range, "input");
    fire(range, "change");
    draw(slider(6), 3);
    range.value = "7";
    fire(range, "change");
    draw(slider(6), 4);
    expect(range.value).toBe("6");
  });

  it("Toggle and Slider keep their last value over the answer to an earlier one", () => {
    const { one, draw, fire } = setup();
    draw(stack([toggle(false), slider(2)]), 2);
    const box = one<HTMLInputElement>('input[type="checkbox"]');
    const range = one<HTMLInputElement>('input[type="range"]');
    for (const checked of [true, false]) {
      box.checked = checked;
      fire(box, "change");
    }
    for (const value of ["3", "4"]) {
      range.value = value;
      fire(range, "change");
    }
    draw(stack([toggle(true), slider(3)]), 3);
    expect([box.checked, range.value]).toEqual([false, "4"]);
    draw(stack([toggle(false), slider(4)]), 4);
    range.value = "5";
    fire(range, "change");
    draw(stack([toggle(true), slider(4)]), 5);
    expect([box.checked, range.value]).toEqual([true, "4"]);
  });
});

describe("Renderer: DateText", () => {
  it("ticks on wall-clock second boundaries while one is drawn", () => {
    const { one, draw, timers, clock } = setup();
    draw({ type: "DateText", props: { style: "timer", date: clock.now - 4_250 } } as Node);
    const el = one('[data-type="DateText"]');
    expect(el.textContent).toBe("0:04");
    clock.now += 750;
    expect(timers.fire()).toEqual([750]);
    expect(el.textContent).toBe("0:05");
    clock.now += 1000;
    expect(timers.fire()).toEqual([1000]);
    expect(el.textContent).toBe("0:06");
  });

  it("a countdown stops at zero and stops ticking", () => {
    const { one, draw, timers, clock } = setup();
    draw({ type: "DateText", props: { style: "timer", date: clock.now + 1_750, countsDown: true } } as Node);
    const el = one('[data-type="DateText"]');
    expect(el.textContent).toBe("0:02");
    clock.now += 750;
    timers.fire();
    expect(el.textContent).toBe("0:01");
    clock.now += 1000;
    timers.fire();
    expect(el.textContent).toBe("0:00");
    expect(timers.fire()).toEqual([]);
  });

  it("stops ticking when no DateText is drawn, and starts again for a new one", () => {
    const { draw, timers, clock } = setup();
    draw({ type: "DateText", props: { style: "clock" } } as Node);
    draw(text("a"));
    expect(timers.fire()).toEqual([]);
    draw({ type: "DateText", props: { style: "relative", date: clock.now } } as Node, 2);
    draw({ type: "DateText", props: { style: "relative", date: clock.now } } as Node, 3);
    expect(timers.pending.filter((t) => !t.cancelled)).toHaveLength(1);
  });

  it("other styles keep ticking with a past date, whatever countsDown says", () => {
    const { draw, timers, clock } = setup();
    draw({ type: "DateText", props: { style: "relative", date: clock.now - 5_000, countsDown: true } } as Node);
    expect(timers.fire()).toEqual([750]);
    // A countdown with no date yet hasn't ended.
    draw({ type: "DateText", props: { style: "timer", countsDown: true } } as Node);
    expect(timers.fire()).toEqual([750]);
  });

  it("dispose before drawing anything is fine", () => {
    setup().renderer.dispose();
  });

  it("dispose stops the ticking", () => {
    const { draw, timers, renderer } = setup();
    draw({ type: "DateText", props: { style: "clock" } } as Node);
    renderer.dispose();
    expect(timers.fire()).toEqual([]);
  });
});

describe("Renderer: Pressable (§10.5)", () => {
  const pressable = (onPress: string | undefined, children: Node[], extra: Record<string, unknown> = {}): Node =>
    ({ type: "Pressable", props: extra, ...(onPress ? { handlers: { onPress } } : {}), children }) as Node;
  const goButton: Node = { type: "Button", props: { label: "Go" }, handlers: { onPress: "1.5" } } as Node;

  it("draws its children as a focusable button that presses with no value", () => {
    const { one, draw, fire, events } = setup();
    draw(pressable("1.1", [text("Focus")], { accessibilityLabel: "Focus mode" }), 3);
    const el = one('[data-type="Pressable"]');
    expect([el.getAttribute("role"), el.getAttribute("tabindex"), el.getAttribute("aria-label")]).toEqual(["button", "0", "Focus mode"]);
    expect(el.hasAttribute("aria-disabled")).toBe(false);
    expect([el.style.display, el.style.flexDirection, el.style.alignItems]).toEqual(["flex", "column", "flex-start"]);
    fire(one('[data-type="Text"]'), "click");
    expect(events()).toEqual([["1.1", null, 3]]);
  });

  it("an empty one is still drawn and presses", () => {
    const { one, draw, fire, events } = setup();
    draw(pressable("1.1", []));
    fire(one('[data-type="Pressable"]'), "click");
    expect(events()).toEqual([["1.1", null, 1]]);
  });

  it("nested: the inner one wins and the outer isn't fired", () => {
    const { one, draw, fire, events } = setup();
    draw(pressable("1.1", [text("outer"), pressable("1.2", [text("inner")])]));
    fire(one('[data-type="Pressable"] [data-type="Pressable"] [data-type="Text"]'), "click");
    expect(events()).toEqual([["1.2", null, 1]]);
    fire(one('[data-type="Text"]'), "click");
    expect(events()).toEqual([
      ["1.2", null, 1],
      ["1.1", null, 1],
    ]);
  });

  it("a Button inside wins, by pointer and by keyboard", () => {
    const { one, draw, fire, events } = setup();
    draw(pressable("1.1", [goButton]));
    const button = one("button");
    fire(button, "click");
    fire(button, "keydown", { key: "Enter" });
    fire(button, "keydown", { key: " " });
    expect(events()).toEqual([["1.5", null, 1]]);
  });

  it("controls inside it keep their own input", () => {
    const { one, draw, fire, events } = setup();
    draw(pressable("1.1", [toggle(false), field("")]));
    fire(one('input[type="checkbox"]'), "click");
    fire(one("label"), "click");
    fire(one('input[type="text"]'), "click");
    expect(events().filter(([handler]) => handler === "1.1")).toEqual([]);
  });

  it("Space and Return press it while it has focus, and Space doesn't scroll the panel", () => {
    const { window, one, draw, fire, events } = setup();
    draw(pressable("1.1", [text("Focus")]));
    const el = one('[data-type="Pressable"]');
    fire(el, "keydown", { key: "Enter" });
    expect(events()).toEqual([["1.1", null, 1]]);
    const space = new window.KeyboardEvent("keydown", { key: " ", bubbles: true, cancelable: true });
    el.dispatchEvent(space as unknown as Event);
    expect(space.defaultPrevented).toBe(true);
    expect(events()).toHaveLength(2);
    fire(el, "keydown", { key: "a" });
    expect(events()).toHaveLength(2);
  });

  it("disabled, or without onPress, sends nothing, leaves the Tab order and is announced as dimmed", () => {
    const { one, draw, fire, events } = setup();
    draw(pressable("1.1", [text("Off")], { disabled: true }));
    const el = one('[data-type="Pressable"]');
    expect([el.getAttribute("aria-disabled"), el.hasAttribute("tabindex")]).toEqual(["true", false]);
    fire(el, "click");
    fire(el, "keydown", { key: " " });
    fire(el, "keydown", { key: "Enter" });
    draw(pressable(undefined, [text("Off")]));
    expect(el.getAttribute("aria-disabled")).toBe("true");
    fire(el, "click");
    expect(events()).toEqual([]);
    draw(pressable("1.1", [text("On")]));
    expect([el.hasAttribute("aria-disabled"), el.getAttribute("tabindex")]).toEqual([false, "0"]);
  });
});

describe("Renderer: accessibility role, state and value (§19)", () => {
  const attrs = (el: Element) =>
    Object.fromEntries(
      ["role", "aria-selected", "aria-checked", "aria-disabled", "aria-valuetext"].map((name) => [name, el.getAttribute(name)]),
    );

  it("maps each role to its ARIA role", () => {
    const { one, draw } = setup();
    const roles = {
      button: "button",
      checkbox: "checkbox",
      radio: "radio",
      tab: "tab",
      link: "link",
      header: "heading",
      image: "img",
      progressbar: "progressbar",
      adjustable: "slider",
      alert: "alert",
    };
    for (const [role, aria] of Object.entries(roles)) {
      draw(stack([], { accessibilityRole: role }));
      expect(one('[data-type="Stack"]').getAttribute("role"), role).toBe(aria);
    }
  });

  it("puts the state and value in the DOM as ARIA, and clears them when dropped", () => {
    const { one, draw } = setup();
    draw(
      stack([text("Focus")], {
        accessibilityRole: "tab",
        accessibilityState: { selected: true, disabled: true },
        accessibilityValue: "2 of 3",
      }),
    );
    const el = one('[data-type="Stack"]');
    expect(attrs(el)).toEqual({
      role: "tab",
      "aria-selected": "true",
      "aria-checked": null,
      "aria-disabled": "true",
      "aria-valuetext": "2 of 3",
    });
    draw(stack([text("Focus")], { accessibilityState: { selected: false, disabled: false } }));
    expect(attrs(el)).toEqual({
      role: null,
      "aria-selected": "false",
      "aria-checked": null,
      "aria-disabled": null,
      "aria-valuetext": null,
    });
    draw(stack([text("Focus")]));
    expect(attrs(el)).toEqual({ role: null, "aria-selected": null, "aria-checked": null, "aria-disabled": null, "aria-valuetext": null });
  });

  it("reads checked only on a checkbox or a radio", () => {
    const { one, draw } = setup();
    for (const role of ["checkbox", "radio"]) {
      draw(stack([], { accessibilityRole: role, accessibilityState: { checked: false } }));
      expect(one('[data-type="Stack"]').getAttribute("aria-checked"), role).toBe("false");
    }
    for (const role of ["button", "tab", undefined]) {
      draw(stack([], { accessibilityRole: role, accessibilityState: { checked: true } }));
      expect(one('[data-type="Stack"]').hasAttribute("aria-checked"), String(role)).toBe(false);
    }
  });

  it("lets accessibilityHidden win over the role, state and value", () => {
    const { one, draw } = setup();
    draw(
      stack([], {
        accessibilityHidden: true,
        accessibilityRole: "button",
        accessibilityState: { selected: true, checked: true, disabled: true },
        accessibilityValue: "x",
      }),
    );
    const el = one('[data-type="Stack"]');
    expect(el.getAttribute("aria-hidden")).toBe("true");
    expect(attrs(el)).toEqual({ role: null, "aria-selected": null, "aria-checked": null, "aria-disabled": null, "aria-valuetext": null });
  });

  it("gives a component its own role back when the role is dropped", () => {
    const { one, draw } = setup();
    const pressable = (props: Record<string, unknown>) =>
      ({ type: "Pressable", props, handlers: { onPress: "1.1" }, children: [] }) as Node;
    draw(pressable({ accessibilityRole: "checkbox", accessibilityState: { checked: true } }));
    const el = one('[data-type="Pressable"]');
    expect([el.getAttribute("role"), el.getAttribute("aria-checked")]).toEqual(["checkbox", "true"]);
    draw(pressable({}));
    expect([el.getAttribute("role"), el.hasAttribute("aria-checked")]).toEqual(["button", false]);
  });

  it("leaves a control's disabled state to the control", () => {
    const { one, draw, events } = setup();
    const disabled = { accessibilityState: { disabled: true } };
    for (const node of [
      { type: "Button", props: { label: "Go", ...disabled }, handlers: { onPress: "1.1" } },
      { type: "Toggle", props: { value: true, label: "Wi-Fi", ...disabled }, handlers: { onChange: "1.3" } },
      { type: "Slider", props: { value: 1, min: 0, max: 10, ...disabled }, handlers: { onChange: "1.1" } },
      { type: "TextField", props: { value: "", ...disabled }, handlers: { onChange: "1.4" } },
    ]) {
      draw(node as Node);
      expect(one(`[data-type="${node.type}"]`).hasAttribute("aria-disabled"), node.type).toBe(false);
    }
    draw({ type: "Pressable", props: { accessibilityState: { disabled: true } }, handlers: { onPress: "1.1" }, children: [] } as Node);
    const el = one('[data-type="Pressable"]');
    expect(el.hasAttribute("aria-disabled")).toBe(false);
    el.click();
    expect(events()).toHaveLength(1);
  });
});

describe("Renderer: Menu (§10.5)", () => {
  const item = (label: string, extra: Record<string, unknown> = {}, onSelect: string | null = `1.${label.length}`): Node =>
    ({ type: "MenuItem", props: { label, ...extra }, ...(onSelect ? { handlers: { onSelect } } : {}) }) as Node;
  const menu = (items: Node[], extra: Record<string, unknown> = { label: "More" }): Node =>
    ({ type: "Menu", props: extra, ...(items.length > 0 ? { children: items } : {}) }) as Node;
  const items = () => [item("Copy", { icon: "copy" }), item("Archive", { disabled: true }), item("Delete", { destructive: true })];
  // A key goes to the focused item, as in a browser.
  const key = (window: { KeyboardEvent: unknown }, document: Document, k: string) => {
    const Key = window.KeyboardEvent as typeof KeyboardEvent;
    return (document.activeElement as Element).dispatchEvent(new Key("keydown", { key: k, bubbles: true, cancelable: true }));
  };

  it("draws its trigger as a secondary button, and its items, hidden, in a menu", () => {
    const { one, draw } = setup();
    draw(menu(items(), { label: "More", icon: "more-horizontal" }));
    const trigger = one<HTMLButtonElement>('[data-type="Menu"] > button');
    expect(trigger.className).toBe("button-secondary");
    expect(trigger.textContent).toBe("More");
    expect(trigger.querySelector('[data-icon="more-horizontal"]')).not.toBeNull();
    expect(trigger.getAttribute("aria-haspopup")).toBe("menu");
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(trigger.disabled).toBe(false);
    const list = one('[role="menu"]');
    expect(list.hidden).toBe(true);
    expect(list.className).toBe("menu");
    const [copy, archive, remove] = Array.from(list.children) as HTMLElement[];
    expect(copy?.getAttribute("role")).toBe("menuitem");
    expect(copy?.textContent).toBe("Copy");
    expect(copy?.querySelector('[data-icon="copy"]')).not.toBeNull();
    expect(copy?.getAttribute("tabindex")).toBe("-1");
    expect(copy?.classList.contains("destructive")).toBe(false);
    expect(archive?.hasAttribute("tabindex")).toBe(false);
    expect(archive?.getAttribute("aria-disabled")).toBe("true");
    expect(remove?.classList.contains("destructive")).toBe(true);
    expect(remove?.hasAttribute("aria-disabled")).toBe(false);
  });

  it("opens on a click with focus on the first item that can be chosen, and a choice sends onSelect and closes", () => {
    const { one, draw, events, document } = setup();
    draw(menu([item("Archive", { disabled: true }), ...items()]), 3);
    const trigger = one('[data-type="Menu"] > button');
    trigger.click();
    const list = one('[role="menu"]');
    expect(list.hidden).toBe(false);
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    expect(document.activeElement?.textContent).toBe("Copy");
    (list.children[0] as HTMLElement).click();
    list.click();
    expect(events()).toEqual([]);
    expect(list.hidden).toBe(false);
    (list.children[3] as HTMLElement).click();
    expect(events()).toEqual([["1.6", null, 3]]);
    expect(list.hidden).toBe(true);
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(trigger);
    trigger.click();
    expect(document.activeElement?.textContent).toBe("Copy");
    trigger.click();
    expect(list.hidden).toBe(true);
    expect(document.activeElement).toBe(trigger);
  });

  it("moves through the items it can choose with the arrow keys, Home and End, chooses with Return or Space, and closes on Escape", () => {
    const { one, draw, events, window, document, root } = setup();
    draw(menu(items()));
    const trigger = one('[data-type="Menu"] > button');
    trigger.click();
    const list = one('[role="menu"]');
    const focused = () => document.activeElement?.textContent;
    let bubbled = 0;
    root.addEventListener("keydown", () => bubbled++);
    expect(key(window, document, "ArrowDown")).toBe(false);
    expect(focused()).toBe("Delete");
    key(window, document, "ArrowDown");
    expect(focused()).toBe("Copy");
    key(window, document, "ArrowUp");
    expect(focused()).toBe("Delete");
    key(window, document, "ArrowUp");
    expect(focused()).toBe("Copy");
    key(window, document, "End");
    expect(focused()).toBe("Delete");
    key(window, document, "Home");
    expect(focused()).toBe("Copy");
    key(window, document, "End");
    expect(focused()).toBe("Delete");
    expect(key(window, document, "a")).toBe(true);
    expect(focused()).toBe("Delete");
    expect(bubbled).toBe(1);
    key(window, document, " ");
    expect(events()).toEqual([["1.6", null, 1]]);
    trigger.click();
    key(window, document, "Enter");
    expect(events()).toHaveLength(2);
    trigger.click();
    key(window, document, "Escape");
    expect(list.hidden).toBe(true);
    expect(document.activeElement).toBe(trigger);
    expect(events()).toHaveLength(2);
  });

  it("an empty menu, or one with nothing to choose, is a dimmed trigger that doesn't open", () => {
    const { one, draw } = setup();
    for (const tree of [menu([]), menu([item("Archive", { disabled: true }), item("Copy", {}, null)])]) {
      draw(tree);
      const trigger = one<HTMLButtonElement>('[data-type="Menu"] > button');
      expect(trigger.textContent).toBe("More");
      expect(trigger.disabled).toBe(true);
      trigger.click();
      expect(one('[role="menu"]').hidden).toBe(true);
    }
  });

  it("keeps open while the plugin removes an item, and closes when none is left to choose", () => {
    const { one, draw, root } = setup();
    draw(menu(items()));
    one('[data-type="Menu"] > button').click();
    draw(menu([item("Delete")]), 2);
    const list = one('[role="menu"]');
    expect(list.hidden).toBe(false);
    expect(list.children).toHaveLength(1);
    draw(menu([]), 3);
    expect(list.hidden).toBe(true);
    expect(root.querySelectorAll('[data-type="MenuItem"]')).toHaveLength(0);
    expect(one<HTMLButtonElement>('[data-type="Menu"] > button').disabled).toBe(true);
  });

  it("closes when the focus leaves it, not when it moves inside it", () => {
    const { one, draw, fire, document } = setup();
    draw(stack([menu(items()), text("x")]));
    one('[data-type="Menu"] > button').click();
    const list = one('[role="menu"]');
    fire(list, "focusout", { relatedTarget: list.children[2] });
    expect(list.hidden).toBe(false);
    fire(list, "focusout", { relatedTarget: document.body });
    expect(list.hidden).toBe(true);
    expect(document.activeElement?.textContent).toBe("Copy");
  });

  it("places its popup with menuPosition, at the trigger's end edge in a right-to-left language", () => {
    const { one, draw, renderer, window } = setup();
    renderer.setRightToLeft(true);
    draw(menu(items()));
    const trigger = one('[data-type="Menu"] > button');
    const list = one('[role="menu"]');
    trigger.getBoundingClientRect = () => ({ x: 100, y: 20, width: 60, height: 24 }) as DOMRect;
    Object.defineProperties(list, { offsetWidth: { value: 120 }, offsetHeight: { value: 80 } });
    Object.assign(window, { innerWidth: 400, innerHeight: 128 });
    trigger.click();
    expect([list.style.left, list.style.top]).toEqual(["40px", "48px"]);
  });

  it("labels its trigger with the accessibility label", () => {
    const { one, draw } = setup();
    draw(menu(items(), { icon: "more-horizontal", accessibilityLabel: "More" }));
    expect(one('[data-type="Menu"] > button').getAttribute("aria-label")).toBe("More");
    expect(one('[data-type="Menu"] > button').textContent).toBe("");
    expect(one('[data-type="Menu"]').hasAttribute("aria-label")).toBe(false);
  });
});

describe("menuPosition: a Menu's popup stays in the window (§10.5)", () => {
  const trigger = { x: 100, y: 20, width: 60, height: 24 };
  const size = { width: 120, height: 80 };
  const view = { width: 400, height: 300 };

  it("opens below the trigger at its start edge, the right one in a right-to-left language", () => {
    expect(menuPosition(trigger, size, view, false)).toEqual({ left: 100, top: 48 });
    expect(menuPosition(trigger, size, view, true)).toEqual({ left: 40, top: 48 });
  });

  it("opens above the trigger when there is no room below, and stays inside the window's edges", () => {
    expect(menuPosition({ ...trigger, y: 250 }, size, view, false)).toEqual({ left: 100, top: 166 });
    expect(menuPosition({ ...trigger, x: 350 }, size, view, false)).toEqual({ left: 280, top: 48 });
    expect(menuPosition({ ...trigger, x: 0 }, size, view, true)).toEqual({ left: 0, top: 48 });
    expect(menuPosition(trigger, { width: 120, height: 500 }, view, false)).toEqual({ left: 100, top: 0 });
    expect(menuPosition(trigger, size, { ...view, height: 128 }, false)).toEqual({ left: 100, top: 48 });
  });
});
