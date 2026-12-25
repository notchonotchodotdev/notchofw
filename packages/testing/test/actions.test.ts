import { join } from "node:path";
import { describe, expect, it } from "vitest";
import type { Node } from "../src/protocol.ts";
import { render } from "../src/render.ts";
import { answerAll, FakeProcess, fakePorts } from "./fakes.ts";

const project = "/work/plugin";
const manifest = JSON.stringify({ id: "dev.example.one", permissions: [] });
const files = { [join(project, "notcho.json")]: manifest, [join(project, "src", "index.tsx")]: "" };

const expanded: Node = {
  type: "Stack",
  props: {},
  children: [
    { type: "Text", props: { value: "Count 0" } },
    { type: "Button", props: { label: "Add" }, handlers: { onPress: "1.1" } },
    { type: "Toggle", props: { value: false, label: "Sound" }, handlers: { onChange: "1.2" } },
    { type: "Slider", props: { value: 0, min: 0, max: 10, accessibilityLabel: "Volume" }, handlers: { onChange: "1.3", onCommit: "1.4" } },
    { type: "Slider", props: { value: 0, min: 0, max: 10, accessibilityLabel: "Balance" }, handlers: { onChange: "1.5" } },
    { type: "TextField", props: { value: "", placeholder: "Name" }, handlers: { onChange: "1.6" } },
    { type: "Menu", props: { label: "More" }, children: [{ type: "MenuItem", props: { label: "Copy" }, handlers: { onSelect: "1.7" } }] },
  ],
} as Node;

/** A host that renders `expanded` on load and moves to `state`, on `display`, on any notch input. */
function host(state = { type: "expanding", value: { openedBy: "user", focused: true } }, display = "built-in") {
  return new FakeProcess((message, h) => {
    if (message.type === "dev.load")
      h.write({
        v: 1,
        type: "render.frame",
        payload: {
          seq: 1,
          plugin: "dev.example.one",
          revision: 1,
          slots: { expanded, compactLeading: { type: "Text", props: { value: "C" } } },
        },
      });
    const event = (message.payload as { type?: string }).type;
    if (message.type === "host.event" && event !== "uiEvent")
      h.write({
        v: 1,
        type: "state.frame",
        payload: {
          seq: 2,
          state,
          display,
          frame: { x: 0, y: 0, width: 1, height: 1 },
          animation: { type: "none" },
          visible: { compact: "dev.example.one", page: "dev.example.one", pages: ["dev.example.one"] },
        },
      });
    answerAll(message, h);
  });
}

const events = (h: FakeProcess) => h.sent.filter((m) => m.type === "host.event").map((m) => m.payload);

describe("queries and actions", () => {
  it("reads a slot's current tree, null when the plugin rendered none there", async () => {
    const h = host();
    const r = await render(project, {}, fakePorts(files, h).ports);
    expect(r.getTree("expanded")).toEqual(expanded);
    expect(r.getTree("compactTrailing")).toBeNull();
    expect(r.getTree("expanded", "dev.example.nobody")).toBeNull();
    expect(r.state).toBe("idle");
  });

  it("expands with the pointer, then presses, toggles, slides, types and chooses a menu item", async () => {
    const h = host();
    const r = await render(project, {}, fakePorts(files, h).ports);
    await r.expand();
    expect(r.state).toBe("expanding");
    await r.press(r.getByText("Add"));
    await r.toggle(r.getByLabel("Sound"));
    await r.toggle(r.getByLabel("Sound"), false);
    await r.slide(r.getByLabel("Volume"), 7);
    await r.slide(r.getByLabel("Balance"), 2);
    await r.type(r.getByLabel("Name"), "Ada");
    await r.press(r.getByLabel("Copy"));
    expect(events(h)).toEqual([
      { type: "pointer", value: { display: "built-in", kind: { type: "enter" } } },
      { type: "pointer", value: { display: "built-in", kind: { type: "click", value: { x: 0, y: 0 } } } },
      { type: "uiEvent", value: { revision: 1, handler: "1.1", value: null } },
      { type: "uiEvent", value: { revision: 1, handler: "1.2", value: true } },
      { type: "uiEvent", value: { revision: 1, handler: "1.2", value: false } },
      { type: "uiEvent", value: { revision: 1, handler: "1.3", value: 7 } },
      { type: "uiEvent", value: { revision: 1, handler: "1.4", value: 7 } },
      { type: "uiEvent", value: { revision: 1, handler: "1.5", value: 2 } },
      { type: "uiEvent", value: { revision: 1, handler: "1.6", value: "Ada" } },
      { type: "uiEvent", value: { revision: 1, handler: "1.7", value: null } },
    ]);
  });

  it("hovers, collapses and presses the hotkey on the display it was given", async () => {
    const h = host({ type: "peek" } as never, "ext");
    const display = {
      id: "ext",
      bounds: { x: 0, y: 0, width: 100, height: 100 },
      scale: 1,
      notch: null,
      menuBarHeight: 0,
      isBuiltin: false,
    };
    const r = await render(project, { display }, fakePorts(files, h).ports);
    await r.hover();
    await r.collapse();
    await r.pressHotkey();
    expect(r.state).toBe("peek");
    expect(events(h)).toEqual([
      { type: "pointer", value: { display: "ext", kind: { type: "enter" } } },
      { type: "pointer", value: { display: "ext", kind: { type: "exit" } } },
      { type: "pointer", value: { display: "ext", kind: { type: "clickOutside" } } },
      { type: "hotkey", value: { display: "ext" } },
    ]);
  });

  it("refuses to press what isn't visible, and explains a failed query", async () => {
    const r = await render(project, {}, fakePorts(files, host()).ports);
    await expect(r.press(r.getByText("Add"))).rejects.toThrow("not visible while the notch is idle. Call expand() first.");
    expect(() => r.getByText("Nope")).toThrow('No element with text "Nope". Text rendered: "Count 0"');
    expect(() => r.getByLabel(/nope/i)).toThrow("No element with label /nope/i");
  });
});

describe("whose trees the notch shows", () => {
  const two = "/work/two";
  const both = {
    ...files,
    [join(two, "notcho.json")]: JSON.stringify({ id: "dev.example.two", permissions: [] }),
    [join(two, "src", "index.tsx")]: "",
  };
  /** A host whose plugins each render a compact and a page button named after them, and whose notch shows `visible` in `state`. */
  const showing = (state: string | undefined, visible: { compact: string | null; page: string | null; pages: string[] }) =>
    new FakeProcess((message, h) => {
      if (message.type === "hello" && state)
        h.write({
          v: 1,
          type: "state.frame",
          payload: { seq: 1, state: { type: state }, display: "built-in", frame: { x: 0, y: 0, width: 1, height: 1 }, visible },
        });
      if (message.type === "dev.load") {
        const plugin = (message.payload as { manifest: { id: string } }).manifest.id;
        const slots = {
          compactLeading: { type: "Button", props: { label: plugin }, handlers: { onPress: `${plugin}.c` } },
          expanded: { type: "Button", props: { label: `${plugin} page` }, handlers: { onPress: `${plugin}.p` } },
        };
        h.write({ v: 1, type: "render.frame", payload: { seq: 2, plugin, revision: 1, slots } });
      }
      answerAll(message, h);
    });

  it("presses only the compact owner's compact slots, and says who owns them", async () => {
    const h = showing("idle", { compact: "dev.example.two", page: null, pages: [] });
    const r = await render([project, two], {}, fakePorts(both, h).ports);
    await r.press(r.getByText("dev.example.two"));
    await expect(r.press(r.getByText("dev.example.one"))).rejects.toThrow(
      "is in dev.example.one's compactLeading slot, but the notch shows dev.example.two's compact slots.",
    );
    expect(events(h)).toEqual([{ type: "uiEvent", value: { revision: 1, handler: "dev.example.two.c", value: null } }]);
  });

  it("presses only the open page", async () => {
    const h = showing("expanded", { compact: null, page: "dev.example.one", pages: ["dev.example.one"] });
    const r = await render([project, two], {}, fakePorts(both, h).ports);
    await expect(r.press(r.getByText("dev.example.two page"))).rejects.toThrow(
      "is in dev.example.two's expanded slot, but the open page is dev.example.one's.",
    );
    await r.press(r.getByText("dev.example.one page"));
    expect(events(h)).toEqual([{ type: "uiEvent", value: { revision: 1, handler: "dev.example.one.p", value: null } }]);
  });

  it("tells whose compact slots and page the notch shows: the last state frame's, nobody's before one", async () => {
    const none = await render(project, {}, fakePorts(files, showing(undefined, { compact: null, page: null, pages: [] })).ports);
    expect(none.visible).toEqual({ compact: null, page: null, pages: [] });
    const h = showing("idle", { compact: "dev.example.one", page: null, pages: [] });
    const r = await render(project, {}, fakePorts(files, h).ports);
    expect(r.visible).toEqual({ compact: "dev.example.one", page: null, pages: [] });
    // With a notch on each display, the one whose frame came last.
    const visible = { compact: "dev.example.two", page: "dev.example.two", pages: ["dev.example.two"] };
    h.write({ v: 1, type: "state.frame", payload: { seq: 3, state: { type: "expanded" }, display: "ext", visible } });
    expect(r.visible).toEqual(visible);
  });

  it("presses nothing before the first state frame", async () => {
    const r = await render(project, {}, fakePorts(files, showing(undefined, { compact: null, page: null, pages: [] })).ports);
    await expect(r.press(r.getByText("dev.example.one"))).rejects.toThrow("but the notch shows no plugin's compact slots.");
  });
});
