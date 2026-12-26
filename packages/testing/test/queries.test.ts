import { describe, expect, it } from "vitest";
import type { Node, NotchState, RenderFrame } from "../src/protocol.ts";
import { accessibilityWarnings, byLabel, byText, latest, single, uiEvent } from "../src/queries.ts";

const text = (value: string): Node => ({ type: "Text", props: { value } }) as Node;
const button = (label: string, onPress?: string): Node =>
  ({ type: "Button", props: { label }, ...(onPress ? { handlers: { onPress } } : {}) }) as Node;
const stack = (...children: Node[]): Node => ({ type: "Stack", props: {}, children }) as Node;
const frame = (plugin: string, revision: number, slots: RenderFrame["slots"]): RenderFrame => ({ seq: revision, plugin, revision, slots });

const frames = [
  frame("a.b.one", 1, { expanded: stack(text("Count 0"), button("Add", "1.1")), compactLeading: text("0") }),
  frame("a.b.two", 1, { compactTrailing: text("two") }),
  frame("a.b.one", 2, { expanded: stack(text("Count 1"), button("Add", "1.2"), button("Off")) }),
  frame("a.b.two", 2, { compactTrailing: null }),
];

describe("latest", () => {
  it("folds frames into each plugin's current trees: a slot left out is kept, null empties it", () => {
    expect(latest(frames)).toEqual([
      { plugin: "a.b.one", revision: 2, slots: { expanded: frames[2]?.slots.expanded, compactLeading: text("0") } },
      { plugin: "a.b.two", revision: 2, slots: { compactTrailing: null } },
    ]);
  });
});

describe("byText and byLabel", () => {
  const views = latest(frames);

  it("find text and button labels, with each element's path", () => {
    const [found] = byText(views, "Count 1");
    expect(found).toMatchObject({ plugin: "a.b.one", slot: "expanded", revision: 2, path: "expanded > Stack[0] > Text[0]" });
    expect(byText(views, /^Add$/).map((e) => e.path)).toEqual(["expanded > Stack[0] > Button[1]"]);
    expect(byText(views, "0").map((e) => e.slot)).toEqual(["compactLeading"]);
  });

  it("find by accessibility label, then a control's own label or placeholder", () => {
    const tree = stack(
      { type: "Button", props: { icon: "play", accessibilityLabel: "Play" } } as Node,
      { type: "Toggle", props: { value: true, label: "Sound" } } as Node,
      { type: "TextField", props: { value: "", placeholder: "Name" } } as Node,
      { type: "Slider", props: { value: 1, min: 0, max: 2 } } as Node,
    );
    const views = latest([frame("a.b.c", 1, { expanded: tree })]);
    expect(byLabel(views, "Play")).toHaveLength(1);
    expect(byLabel(views, "Sound")[0]?.node.type).toBe("Toggle");
    expect(byLabel(views, "Name")[0]?.node.type).toBe("TextField");
    expect(byText(views, "Sound")).toEqual([]);
  });
});

describe("single", () => {
  const views = latest(frames);

  it("returns the one element found", () => {
    expect(single(byText(views, "Off"), 'text "Off"', views).node).toEqual(button("Off"));
  });

  it("lists what is there when nothing matches", () => {
    expect(() => single([], 'text "Nope"', views)).toThrow(
      'No element with text "Nope". Text rendered: "Count 1" (a.b.one, expanded), "Add" (a.b.one, expanded), "Off" (a.b.one, expanded), "0" (a.b.one, compactLeading).',
    );
  });

  it("says when there is no text at all", () => {
    expect(() => single([], 'label "X"', [])).toThrow('No element with label "X". Nothing with text is rendered.');
  });

  it("lists every match when there is more than one", () => {
    const twice = latest([frame("a.b.c", 1, { expanded: stack(text("hi"), text("hi")) })]);
    expect(() => single(byText(twice, "hi"), 'text "hi"', twice)).toThrow(
      '2 elements with text "hi": expanded > Stack[0] > Text[0] (a.b.c), expanded > Stack[0] > Text[1] (a.b.c). Narrow the query.',
    );
  });
});

describe("uiEvent", () => {
  const views = latest(frames);
  /** The notch in `state`, showing `plugin`'s compact slots and page. */
  const shown = (state: NotchState["type"], plugin: string | null = "a.b.one") => ({
    state,
    visible: { compact: plugin, page: plugin, pages: plugin === null ? [] : [plugin] },
  });
  const add = single(byText(views, "Add"), "", views);

  it("fires the element's handler from the revision it was found in", () => {
    expect(uiEvent(add, "onPress", null, shown("expanded"))).toEqual({ revision: 2, handler: "1.2", value: null });
  });

  it("refuses an element without that handler: it is disabled", () => {
    const off = single(byText(views, "Off"), "", views);
    expect(() => uiEvent(off, "onPress", null, shown("expanded"))).toThrow('Button "Off" has no onPress handler, so it is disabled.');
  });

  it("refuses a disabled Pressable, which the host sends nothing for (§10.5)", () => {
    const off = {
      plugin: "p",
      slot: "expanded",
      revision: 1,
      path: "",
      node: { type: "Pressable", props: { disabled: true, accessibilityLabel: "Focus" }, handlers: { onPress: "1.1" } } as Node,
    } as const;
    expect(() => uiEvent(off, "onPress", null, shown("expanded", "p"))).toThrow('Pressable "Focus" is disabled.');
    const on = { ...off, node: { ...off.node, props: { disabled: false } } as Node };
    expect(uiEvent(on, "onPress", null, shown("expanded", "p"))).toEqual({ revision: 1, handler: "1.1", value: null });
  });

  it("refuses an element whose slot is not visible in the notch's state", () => {
    expect(() => uiEvent(add, "onPress", null, shown("idle"))).toThrow(
      'Button "Add" is in the expanded slot, which is not visible while the notch is idle. Call expand() first.',
    );
    const zero = single(byText(views, "0"), "", views);
    expect(() => uiEvent(zero, "onPress", null, shown("expanding"))).toThrow(
      "compactLeading slot, which is not visible while the notch is expanding. Call collapse() first.",
    );
    expect(() => uiEvent(zero, "onPress", null, shown("hidden"))).toThrow("not visible while the notch is hidden");
    expect(() => uiEvent(zero, "onPress", null, shown("peek"))).toThrow('Text "0" has no onPress handler');
  });

  it("refuses an element of a plugin whose compact slots or page the notch isn't showing, and says whose it shows", () => {
    const zero = { ...single(byText(views, "0"), "", views), node: button("0", "1.9") };
    expect(() => uiEvent(zero, "onPress", null, shown("idle", "a.b.two"))).toThrow(
      `Button "0" is in a.b.one's compactLeading slot, but the notch shows a.b.two's compact slots.`,
    );
    expect(() => uiEvent(zero, "onPress", null, shown("peek", null))).toThrow(
      `Button "0" is in a.b.one's compactLeading slot, but the notch shows no plugin's compact slots.`,
    );
    expect(() => uiEvent(add, "onPress", null, shown("expanded", "a.b.two"))).toThrow(
      `Button "Add" is in a.b.one's expanded slot, but the open page is a.b.two's.`,
    );
    expect(() => uiEvent(add, "onPress", null, shown("collapsing", null))).toThrow(
      `Button "Add" is in a.b.one's expanded slot, but no page is open.`,
    );
    expect(uiEvent(zero, "onPress", null, { state: "idle", visible: { compact: "a.b.one", page: null, pages: [] } })).toEqual({
      revision: 2,
      handler: "1.9",
      value: null,
    });
  });

  it("names an element by its label, else its type", () => {
    const toggle = {
      plugin: "p",
      slot: "expanded",
      revision: 1,
      path: "",
      node: { type: "Toggle", props: { value: true, label: "Sound" } } as Node,
    } as const;
    expect(() => uiEvent(toggle, "onPress", null, shown("expanded", "p"))).toThrow('Toggle "Sound" has no onPress');
    const spacer = { ...toggle, node: { type: "Spacer", props: {} } as Node };
    expect(() => uiEvent(spacer, "onPress", null, shown("expanded", "p"))).toThrow("Spacer has no onPress");
  });
});

describe("accessibilityWarnings", () => {
  it("names each control VoiceOver has no name for, unless it is hidden", () => {
    const tree = stack(
      { type: "Button", props: { icon: "play" } } as Node,
      { type: "Button", props: { icon: "stop", accessibilityLabel: "Stop" } } as Node,
      { type: "Button", props: { label: "" } } as Node,
      { type: "Slider", props: { value: 1, min: 0, max: 2 } } as Node,
      { type: "Slider", props: { value: 1, min: 0, max: 2, accessibilityLabel: "Volume" } } as Node,
      { type: "TextField", props: { value: "" } } as Node,
      { type: "TextField", props: { value: "", placeholder: "Name" } } as Node,
      { type: "Toggle", props: { value: true, label: "Sound" } } as Node,
      { type: "Button", props: { icon: "play", accessibilityHidden: true } } as Node,
      { type: "Toggle", props: { value: true, label: "" } } as Node,
      text("not a control"),
    );
    expect(accessibilityWarnings(latest([frame("a.b.c", 1, { expanded: tree })]))).toEqual([
      "expanded > Stack[0] > Button[0] (a.b.c): a Button with no label needs an accessibilityLabel for VoiceOver to read.",
      "expanded > Stack[0] > Button[2] (a.b.c): a Button with no label needs an accessibilityLabel for VoiceOver to read.",
      "expanded > Stack[0] > Slider[3] (a.b.c): a Slider with no label needs an accessibilityLabel for VoiceOver to read.",
      "expanded > Stack[0] > TextField[5] (a.b.c): a TextField with no label needs an accessibilityLabel for VoiceOver to read.",
      "expanded > Stack[0] > Toggle[9] (a.b.c): a Toggle with no label needs an accessibilityLabel for VoiceOver to read.",
    ]);
  });

  it("names an icon-only Menu with no label, whose items aren't its name", () => {
    const item = { type: "MenuItem", props: { label: "Share" } } as Node;
    const menu = (props: Record<string, unknown>): Node => ({ type: "Menu", props, children: [item] }) as Node;
    const tree = stack(menu({ icon: "more" }), menu({ icon: "more", accessibilityLabel: "More" }), menu({ label: "More" }));
    expect(accessibilityWarnings(latest([frame("a.b.c", 1, { expanded: tree })]))).toEqual([
      "expanded > Stack[0] > Menu[0] (a.b.c): a Menu with no label needs an accessibilityLabel for VoiceOver to read.",
    ]);
  });

  it("names a Pressable with no label and no text inside it that VoiceOver reads", () => {
    const pressable = (props: Record<string, unknown>, ...children: Node[]): Node => ({ type: "Pressable", props, children }) as Node;
    const icon = { type: "Icon", props: { name: "play" } } as Node;
    const hidden = { type: "Text", props: { value: "x", accessibilityHidden: true } } as Node;
    const tree = stack(
      pressable({}, icon),
      pressable({}, stack(icon, hidden)),
      pressable({ accessibilityLabel: "Play" }, icon),
      pressable({}, stack(icon, text("Play"))),
      pressable({}, { type: "DateText", props: { style: "clock" } } as Node),
      pressable({}, button("Go")),
      pressable({ accessibilityHidden: true }, icon),
    );
    expect(accessibilityWarnings(latest([frame("a.b.c", 1, { expanded: tree })]))).toEqual([
      "expanded > Stack[0] > Pressable[0] (a.b.c): a Pressable with no label needs an accessibilityLabel for VoiceOver to read.",
      "expanded > Stack[0] > Pressable[1] (a.b.c): a Pressable with no label needs an accessibilityLabel for VoiceOver to read.",
    ]);
  });

  it("skips controls anywhere inside a hidden subtree, and still names those outside it", () => {
    const play = { type: "Button", props: { icon: "play" } } as Node;
    const hidden = (...children: Node[]): Node => ({ type: "Stack", props: { accessibilityHidden: true }, children }) as Node;
    const tree = stack(hidden(play, stack(play)), play);
    const views = latest([frame("a.b.c", 1, { expanded: tree, compactLeading: hidden(play) })]);
    expect(accessibilityWarnings(views)).toEqual([
      "expanded > Stack[0] > Button[1] (a.b.c): a Button with no label needs an accessibilityLabel for VoiceOver to read.",
    ]);
  });
});
