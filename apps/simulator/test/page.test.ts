import { Window } from "happy-dom";
import { describe, expect, it } from "vitest";
import { Page } from "../src/page.ts";
import type { HostEvent, Node, StateFrame } from "../src/protocol.ts";
import { Store } from "../src/store.ts";
import { FakeFrames, FakeMotionQuery, FakeTimers } from "./fakes.ts";
import { envelope, render, state, text } from "./frames.ts";

const A = "com.example.a";
const B = "com.example.b";

function setup(reducedMotion = new FakeMotionQuery()) {
  const window = new Window();
  const document = window.document as unknown as Document;
  const root = document.createElement("main");
  document.body.appendChild(root);
  const store = new Store(() => 0);
  const frames = new FakeFrames();
  const timers = new FakeTimers();
  const sent: HostEvent[] = [];
  const page = new Page(root, store, {
    send: (event) => sent.push(event),
    setting: () => {},
    platform: () => {},
    reload: () => {},
    os: "macos",
    languages: ["en-US"],
    reducedMotion,
    grant: () => {},
    edit: () => {},
    timers,
    frames,
    now: () => 0,
    locale: { locale: "en-US", timeZone: "UTC" },
  });
  const apply = (type: string, payload: unknown) => store.apply(envelope(type, payload));
  const notch = (display = "built-in") => root.querySelector<HTMLElement>(`.notch[data-display="${display}"]`);
  const slot = (name: string, display = "built-in") => notch(display)?.querySelector<HTMLElement>(`[data-slot="${name}"]`);
  return { window, root, store, frames, timers, sent, page, apply, notch, slot };
}

const both = (prefix: string): Record<string, Node> => ({
  compactLeading: text(`${prefix} leading`),
  compactTrailing: text(`${prefix} trailing`),
  expanded: text(`${prefix} page`),
});

const open = (seq: number, visible: StateFrame["visible"]): StateFrame => ({
  ...state(seq, "idle", "built-in", visible),
  state: { type: "expanded", value: { openedBy: "user", focused: false } },
  frame: { x: 516, y: 0, width: 480, height: 200 },
});

describe("Page", () => {
  it("says how the link to the devserver stands", () => {
    const { root, store } = setup();
    const status = () => root.querySelector<HTMLElement>(".status");
    expect(status()?.dataset.connection).toBe("connecting");
    expect(status()?.textContent).toMatch(/connecting/i);
    store.setConnection("open");
    expect(status()?.textContent).toBe("");
    store.setConnection("closed");
    expect(status()?.textContent).toMatch(/closed/i);
    store.setConnection("incompatible");
    expect(status()?.textContent).toMatch(/version/i);
    store.setConnection("unreachable");
    expect(status()?.textContent).toMatch(/notcho dev/);
  });

  it("draws a notch per display at its state frame's shape", () => {
    const { apply, notch } = setup();
    apply("state.frame", state(1));
    apply("state.frame", state(2, "peek", "external"));
    expect(notch()?.dataset.state).toBe("idle");
    expect(notch("external")?.dataset.state).toBe("peek");
    expect(notch()?.style.left).toBe("662px");
    expect(notch()?.style.width).toBe("188px");
    expect(notch()?.style.top).toBe("0px");
    expect(notch()?.style.height).toBe("32px");
    expect(notch()?.style.transition).toBe("");
    const svg = notch()?.querySelector("svg");
    expect(svg?.namespaceURI).toBe("http://www.w3.org/2000/svg");
    expect([svg?.getAttribute("width"), svg?.getAttribute("height")]).toEqual(["188", "32"]);
    expect(svg?.querySelector("path")?.getAttribute("d")).toMatch(/^M -8 0 A 8 8 0 0 1 0 8 L 0 18 A 14 14 0 0 0 14 32/);
  });

  it("springs to a new shape over animation frames", () => {
    const { apply, notch, frames } = setup();
    apply("state.frame", state(1));
    apply("state.frame", {
      ...open(2, { compact: null, page: null, pages: [] }),
      animation: { type: "spring", value: { response: 0.38, dampingFraction: 0.82 } },
    });
    expect(notch()?.dataset.state).toBe("expanded");
    expect(notch()?.style.width).toBe("188px");
    frames.run(600);
    expect(notch()?.style.width).toBe("480px");
  });

  it("cross-fades a Reduce Motion change", () => {
    const { apply, notch } = setup();
    apply("state.frame", state(1));
    apply("state.frame", { ...state(2), animation: { type: "crossFade" } });
    expect(notch()?.style.transition).toBe("opacity 150ms");
  });

  it("draws the compact owner's compact trees and the page's expanded tree, as the core says", () => {
    const { apply, slot } = setup();
    apply("render.frame", render(1, both("a"), A));
    apply("render.frame", render(2, both("b"), B));
    apply("state.frame", state(3, "idle", "built-in", { compact: B, page: null, pages: [] }));
    expect(slot("compactLeading")?.textContent).toBe("b leading");
    expect(slot("compactTrailing")?.textContent).toBe("b trailing");
    expect(slot("expanded")?.textContent).toBe("");
    expect(slot("expanded")?.dataset.plugin).toBeUndefined();
    expect(slot("compactLeading")?.dataset.plugin).toBe(B);
    apply("state.frame", open(4, { compact: null, page: A, pages: [A] }));
    expect(slot("compactLeading")?.textContent).toBe("");
    expect(slot("compactLeading")?.dataset.plugin).toBeUndefined();
    expect(slot("expanded")?.textContent).toBe("a page");
    expect(slot("expanded")?.dataset.plugin).toBe(A);
  });

  it("redraws a visible plugin's new trees, and UI events carry their revision", () => {
    const { apply, slot, window, sent } = setup();
    apply("state.frame", state(1, "idle", "built-in", { compact: A, page: null, pages: [] }));
    expect(slot("compactLeading")?.textContent).toBe("");
    const button: Node = { type: "Button", props: { label: "Go" }, handlers: { onPress: "1.1" } };
    apply("render.frame", { ...render(2, { compactLeading: button }, A), revision: 7 });
    const element = slot("compactLeading")?.querySelector("button");
    const press = Object.assign(new window.Event("click", { bubbles: true }), { clientX: 700, clientY: 16 });
    element?.dispatchEvent(press as unknown as Event);
    // The press is also a click on the notch, as the Mac host's mouse monitor reports it (§15.2).
    expect(sent.map((e) => e.type)).toEqual(["uiEvent", "pointer"]);
    expect(sent[0]).toEqual({ type: "uiEvent", value: { revision: 7, handler: "1.1", value: null } });
  });

  it("draws a visible plugin's images from the pixels the devserver serves", () => {
    const { apply, slot } = setup();
    apply("state.frame", state(1, "idle", "built-in", { compact: A, page: null, pages: [] }));
    apply("render.frame", render(2, { compactLeading: { type: "Image", props: { src: "a.png" } } }, A));
    expect(slot("compactLeading")?.querySelector("img")?.hasAttribute("src")).toBe(false);
    apply("image.ready", { plugin: A, src: "a.png", width: 1, height: 1, url: "/images/1.png?token=t" });
    expect(slot("compactLeading")?.querySelector("img")?.getAttribute("src")).toBe("/images/1.png?token=t");
  });

  it("leaves a slot empty for a plugin that isn't loaded or sent no tree for it", () => {
    const { apply, slot } = setup();
    apply("render.frame", render(1, { compactLeading: text("only leading") }, A));
    apply("state.frame", state(2, "idle", "built-in", { compact: A, page: null, pages: [] }));
    expect(slot("compactTrailing")?.textContent).toBe("");
    apply("state.frame", open(3, { compact: null, page: "com.example.gone", pages: ["com.example.gone"] }));
    expect(slot("expanded")?.textContent).toBe("");
  });

  it("draws a dot per page under the open panel, and a clicked dot selects its page (§9.2)", () => {
    const { apply, notch, sent, window } = setup();
    const dots = () => [...(notch()?.querySelectorAll<HTMLButtonElement>(".page-dots button") ?? [])];
    apply("state.frame", open(1, { compact: null, page: B, pages: [A, B] }));
    expect(dots().map((d) => d.getAttribute("aria-label"))).toEqual(["Page 1 of 2", "Page 2 of 2"]);
    expect(dots().map((d) => d.getAttribute("aria-current"))).toEqual([null, "page"]);
    expect(dots().map((d) => d.type)).toEqual(["button", "button"]);
    expect(notch()?.querySelector(".page-dots")?.getAttribute("aria-label")).toBe("Pages");
    const first = dots()[0];
    first?.dispatchEvent(new window.Event("click", { bubbles: true }) as unknown as Event);
    expect(sent[0]).toEqual({ type: "selectPage", value: { plugin: A } });
    // The same pages again keep the same buttons, so a focused dot stays focused.
    apply("state.frame", { ...open(2, { compact: null, page: B, pages: [A, B] }), animation: { type: "crossFade" } });
    expect(dots()[0]).toBe(first);
    apply("state.frame", open(3, { compact: null, page: A, pages: [A, B] }));
    expect(dots().map((d) => d.getAttribute("aria-current"))).toEqual(["page", null]);
    // A page that went takes its dot with it.
    apply("state.frame", open(4, { compact: null, page: B, pages: [B, "com.example.c"] }));
    expect(dots().map((d) => d.getAttribute("aria-current"))).toEqual(["page", null]);
  });

  it("draws no page dots for a single page, nor at rest", () => {
    const { apply, notch } = setup();
    const dots = () => notch()?.querySelector<HTMLElement>(".page-dots");
    apply("state.frame", open(1, { compact: null, page: A, pages: [A, B] }));
    expect(dots()?.hidden).toBe(false);
    apply("state.frame", open(2, { compact: null, page: A, pages: [A] }));
    expect(dots()?.hidden).toBe(true);
    expect(dots()?.children).toHaveLength(0);
    apply("state.frame", state(3, "idle", "built-in", { compact: A, page: null, pages: [] }));
    expect(dots()?.hidden).toBe(true);
  });

  it("removes the notch of a display that went, and stops its clocks", () => {
    const { apply, store, notch, root, timers } = setup();
    apply("state.frame", state(1, "idle", "built-in", { compact: A, page: null, pages: [] }));
    apply("render.frame", render(2, { compactLeading: { type: "DateText", props: { date: 0, style: "time" } } }, A));
    store.reset();
    expect(notch()).toBeNull();
    expect(root.querySelectorAll(".notch")).toHaveLength(0);
    expect(timers.pending.every((t) => t.cancelled)).toBe(true);
    apply("state.frame", state(1));
    expect(root.querySelectorAll(".notch")).toHaveLength(1);
  });

  it("asks for a plugin's permissions and sends the user's decision", () => {
    const { apply, root, sent, store, window } = setup();
    const prompt = { id: 3, plugin: A, name: "Weather", version: "1.0.0", permissions: ["network", "storage"], preselected: [] };
    apply("permission.prompt", prompt);
    apply("permission.prompt", { ...prompt, id: 4 });
    const click = (el: Element | null | undefined) => el?.dispatchEvent(new window.Event("click", { bubbles: true }) as unknown as Event);
    const dialogs = () => Array.from(root.querySelectorAll<HTMLElement>(".prompts > .prompt"));
    expect(dialogs()).toHaveLength(2);
    expect(dialogs()[0]?.querySelector("p")?.textContent).toBe("Weather wants network, storage");
    const labels = Array.from(dialogs()[0]?.querySelectorAll("button") ?? []).map((b) => b.textContent);
    expect(labels).toEqual(["Allow", "Deny"]);
    const allow = dialogs()[0]?.querySelector('[data-answer="allow"]');
    apply("render.frame", render(1, {}, A));
    expect(dialogs()[0]?.querySelector('[data-answer="allow"]')).toBe(allow);
    click(dialogs()[0]?.querySelector('[data-answer="allow"]'));
    click(dialogs()[0]?.querySelector('[data-answer="deny"]'));
    expect(sent).toEqual([
      { type: "permissionDecision", value: { requestId: 3, granted: ["network", "storage"] } },
      { type: "permissionCancelled", value: { requestId: 4 } },
    ]);
    expect(dialogs()).toHaveLength(0);
    expect(store.state.prompts).toEqual([]);
  });

  it("lists notices and the URLs plugins opened", () => {
    const { apply, root } = setup();
    apply("host.notice", { severity: "warning", plugin: A, message: "slow" });
    apply("host.notice", { severity: "error", message: "bad package" });
    apply("url.open", { url: "https://example.com/" });
    const entries = Array.from(root.querySelectorAll<HTMLElement>(".notices li"));
    expect(entries.map((e) => [e.dataset.severity, e.textContent])).toEqual([
      ["warning", `${A}: slow`],
      ["error", "bad package"],
      ["info", "Opened https://example.com/"],
    ]);
    apply("render.frame", render(1, {}, A));
    expect(root.querySelector(".notices li")).toBe(entries[0]);
    const link = entries[2]?.querySelector("a");
    expect([link?.getAttribute("href"), link?.getAttribute("target"), link?.getAttribute("rel")]).toEqual([
      "https://example.com/",
      "_blank",
      "noopener noreferrer",
    ]);
  });

  it("draws each simulated display as a screen at its bounds, on the chosen wallpaper", () => {
    const { root, window } = setup();
    const screens = () => Array.from(root.querySelectorAll<HTMLElement>(".screens > .screen"));
    expect(screens().map((s) => [s.dataset.display, s.style.left, s.style.width, s.style.height])).toEqual([
      ["display-1", "0px", "1512px", "982px"],
    ]);
    expect(root.dataset.wallpaper).toBe("dark");
    root.querySelector('[name="add"]')?.dispatchEvent(new window.Event("click", { bubbles: true }) as unknown as Event);
    expect(screens().map((s) => [s.dataset.display, s.style.left, s.style.top])).toEqual([
      ["display-1", "0px", "0px"],
      ["display-2", "1512px", "0px"],
    ]);
    const wallpaper = root.querySelector<HTMLSelectElement>('[name="wallpaper"]') as HTMLSelectElement;
    wallpaper.value = "light";
    wallpaper.dispatchEvent(new window.Event("change", { bubbles: true }) as unknown as Event);
    expect(root.dataset.wallpaper).toBe("light");
  });

  it("tells a core it connects to about the simulated displays and appearance", () => {
    const { store, sent } = setup();
    expect(sent).toEqual([]);
    store.setConnection("open");
    expect(sent.map((e) => e.type)).toEqual(["displaysChanged", "appearanceChanged"]);
    store.setConnection("open");
    store.apply(envelope("url.open", { url: "https://example.com/" }));
    store.setConnection("closed");
    expect(sent).toHaveLength(2);
    store.setConnection("open");
    expect(sent).toHaveLength(4);
  });

  it("tells the core the setup when the page starts on an open connection", () => {
    const window = new Window();
    const root = window.document.createElement("main") as unknown as HTMLElement;
    const store = new Store(() => 0);
    store.setConnection("open");
    const sent: HostEvent[] = [];
    const settings: unknown[][] = [];
    const platforms: string[] = [];
    const ports = {
      send: (e: HostEvent) => sent.push(e),
      platform: (p: string) => platforms.push(p),
      reload: () => {},
      os: "linux" as const,
      languages: ["en-US"],
      reducedMotion: new FakeMotionQuery(),
      grant: () => {},
      edit: () => {},
      timers: new FakeTimers(),
      frames: new FakeFrames(),
      now: () => 0,
    };
    new Page(root, store, { ...ports, setting: (key, value) => settings.push([key, value]), locale: { locale: "en-US" } });
    expect(sent.map((e) => e.type)).toEqual(["displaysChanged", "appearanceChanged"]);
    expect(settings).toEqual([["display", "builtIn"]]);
    expect(platforms).toEqual(["linux"]);
  });

  it("sends the pointer over a notch in display-local points, and a click elsewhere as a click outside", () => {
    const { apply, notch, sent, window, root } = setup();
    apply("state.frame", state(1, "idle", "display-1"));
    apply("state.frame", state(2, "idle", "built-in"));
    const fire = (target: Element | null | undefined, type: string, init: Record<string, unknown> = {}) =>
      target?.dispatchEvent(Object.assign(new window.Event(type, { bubbles: true }), init) as unknown as Event);
    const element = notch("display-1");
    const screen = root.querySelector(".screen") as HTMLElement;
    screen.getBoundingClientRect = () => ({ left: 100, top: 20 }) as DOMRect;
    // Display-local (700, 15) on display-1; (800, 35) is below the built-in notch, which has no screen.
    fire(screen, "pointermove", { clientX: 800, clientY: 35 });
    fire(element, "click", { clientX: 801, clientY: 36 });
    fire(root, "pointerleave");
    fire(notch("built-in"), "click", { clientX: 5, clientY: 6 });
    fire(root.querySelector(".screen"), "click");
    fire(root.querySelector('[name="hotkey"]'), "click");
    expect(sent).toEqual([
      { type: "pointer", value: { display: "display-1", kind: { type: "enter" } } },
      { type: "pointer", value: { display: "display-1", kind: { type: "move", value: { x: 700, y: 15 } } } },
      { type: "pointer", value: { display: "display-1", kind: { type: "click", value: { x: 701, y: 16 } } } },
      { type: "pointer", value: { display: "display-1", kind: { type: "exit" } } },
      { type: "pointer", value: { display: "built-in", kind: { type: "click", value: { x: 5, y: 6 } } } },
      { type: "pointer", value: { display: "display-1", kind: { type: "clickOutside" } } },
      { type: "pointer", value: { display: "built-in", kind: { type: "clickOutside" } } },
      { type: "hotkey", value: { display: "display-1" } },
    ]);
  });

  it("takes the pointer over the notch's shape as drawn, not its frame box, as the host does (§9.1)", () => {
    const { apply, notch, sent, window, root } = setup();
    apply("state.frame", state(1, "idle", "built-in"));
    const move = (clientX: number, clientY: number) =>
      root.dispatchEvent(Object.assign(new window.Event("pointermove", { bubbles: true }), { clientX, clientY }) as unknown as Event);
    const kinds = () => sent.splice(0).map((e) => (e.type === "pointer" ? e.value.kind : e.type));
    const over = () => notch()?.hasAttribute("data-over");
    // The frame is 662…850 × 0…32 with 14 pt bottom corners and 8 pt ears.
    move(663, 31);
    expect(kinds()).toEqual([]);
    expect(over()).toBe(false);
    move(659, 0.5);
    expect(kinds()).toEqual([{ type: "enter" }, { type: "move", value: { x: 659, y: 0.5 } }]);
    expect(over()).toBe(true);
    move(700, 16);
    expect(kinds()).toEqual([{ type: "move", value: { x: 700, y: 16 } }]);
    move(849, 31);
    expect(kinds()).toEqual([{ type: "exit" }]);
    expect(over()).toBe(false);
    move(849, 31);
    expect(kinds()).toEqual([]);
    move(851, 0.5);
    expect(kinds()).toEqual([{ type: "enter" }, { type: "move", value: { x: 851, y: 0.5 } }]);
    move(850, 16);
    expect(kinds()).toEqual([{ type: "exit" }]);
    // The shape moving under a still pointer decides again, with the shape it is moving to.
    move(700, 100);
    apply("state.frame", { ...open(2, { compact: null, page: null, pages: [] }), display: "built-in" });
    expect(kinds()).toEqual([{ type: "enter" }]);
    apply("state.frame", state(3, "idle", "built-in"));
    expect(kinds()).toEqual([{ type: "exit" }]);
  });

  it("keeps an expanded notch while its display switches preset, and moves it to the core's next frame", () => {
    const { apply, notch, root, sent, window } = setup();
    apply("state.frame", { ...open(1, { compact: null, page: null, pages: [] }), display: "display-1" });
    const select = root.querySelector<HTMLSelectElement>('[name="preset"]') as HTMLSelectElement;
    select.value = "pro16";
    select.dispatchEvent(new window.Event("change", { bubbles: true }) as unknown as Event);
    expect(sent.at(-1)).toMatchObject({ type: "displaysChanged", value: [{ id: "display-1", bounds: { width: 1728 } }] });
    expect(root.querySelector<HTMLElement>(".screen")?.style.width).toBe("1728px");
    expect(notch("display-1")?.dataset.state).toBe("expanded");
    apply("state.frame", {
      ...open(2, { compact: null, page: null, pages: [] }),
      display: "display-1",
      frame: { x: 624, y: 0, width: 480, height: 200 },
    });
    expect(notch("display-1")?.style.left).toBe("624px");
  });

  it("lays slots out right to left, and slows animations down, as the controls say", () => {
    const { apply, slot, notch, root, window } = setup();
    apply("state.frame", state(1));
    const toggle = (name: string) => {
      const input = root.querySelector<HTMLInputElement>(`[name="${name}"]`) as HTMLInputElement;
      input.checked = !input.checked;
      input.dispatchEvent(new window.Event("change", { bubbles: true }) as unknown as Event);
    };
    toggle("rightToLeft");
    toggle("slowMotion");
    expect(slot("compactLeading")?.getAttribute("dir")).toBe("rtl");
    apply("state.frame", state(2, "idle", "external"));
    expect(slot("expanded", "external")?.getAttribute("dir")).toBe("rtl");
    apply("state.frame", { ...state(3), animation: { type: "crossFade" } });
    expect(notch()?.style.transition).toBe("opacity 1500ms");
    apply("state.frame", { ...state(3, "idle", "external"), seq: 4, animation: { type: "crossFade" } });
    expect(notch("external")?.style.transition).toBe("opacity 1500ms");
  });

  it("marks the page for the stylesheet's Reduce Motion rules while the control is on", () => {
    const { root, window } = setup();
    const input = root.querySelector<HTMLInputElement>('[name="reduceMotion"]') as HTMLInputElement;
    const toggle = () => {
      input.checked = !input.checked;
      input.dispatchEvent(new window.Event("change", { bubbles: true }) as unknown as Event);
    };
    expect(root.hasAttribute("data-reduce-motion")).toBe(false);
    toggle();
    expect(root.hasAttribute("data-reduce-motion")).toBe(true);
    toggle();
    expect(root.hasAttribute("data-reduce-motion")).toBe(false);
  });

  it("marks the page from the start when the browser prefers reduced motion", () => {
    const query = new FakeMotionQuery(true);
    const { root } = setup(query);
    expect(root.hasAttribute("data-reduce-motion")).toBe(true);
    query.set(false);
    expect(root.hasAttribute("data-reduce-motion")).toBe(false);
  });

  it("shows plugin errors over the page, one per plugin with its stack, until dismissed and again on the next", () => {
    const { apply, root, window } = setup();
    const overlay = () => root.querySelector<HTMLElement>(".errors") as HTMLElement;
    const cards = () =>
      Array.from(overlay().querySelectorAll("article")).map((a) => [
        a.querySelector("h2")?.textContent,
        a.querySelector("p")?.textContent,
        a.querySelector("pre")?.textContent,
      ]);
    expect(overlay().hidden).toBe(true);
    expect(overlay().getAttribute("role")).toBe("alert");
    apply("host.notice", {
      severity: "error",
      plugin: A,
      message: `${A} failed: Error: boom\n    at render (src/index.tsx:3:9)\n    at App (src/index.tsx:9:1)`,
    });
    apply("plugin.error", { plugin: B, message: "crashed" });
    expect(overlay().hidden).toBe(false);
    expect(cards()).toEqual([
      [A, `${A} failed: Error: boom`, "    at render (src/index.tsx:3:9)\n    at App (src/index.tsx:9:1)"],
      [B, "crashed", ""],
    ]);
    const card = overlay().querySelector("article");
    apply("url.open", { url: "https://example.com/" });
    expect(overlay().querySelector("article")).toBe(card);
    const dismiss = overlay().querySelector<HTMLButtonElement>('button[name="dismiss"]');
    expect([dismiss?.textContent, dismiss?.getAttribute("type")]).toEqual(["Dismiss", "button"]);
    dismiss?.dispatchEvent(new window.Event("click", { bubbles: true }) as unknown as Event);
    expect(overlay().hidden).toBe(true);
    expect(cards()).toEqual([]);
    apply("plugin.error", { plugin: B, message: "crashed again" });
    expect(overlay().hidden).toBe(false);
    expect(cards()).toEqual([[B, "crashed again", ""]]);
  });

  it("stops drawing once disposed", () => {
    const { apply, page, notch, timers, frames } = setup();
    apply("state.frame", state(1, "idle", "built-in", { compact: A, page: null, pages: [] }));
    apply("render.frame", render(2, { compactLeading: { type: "DateText", props: { date: 0, style: "time" } } }, A));
    apply("state.frame", {
      ...open(3, { compact: A, page: null, pages: [] }),
      animation: { type: "spring", value: { response: 0.38, dampingFraction: 0.82 } },
    });
    page.dispose();
    expect(timers.pending.every((t) => t.cancelled)).toBe(true);
    expect(frames.pending).toBe(false);
    apply("state.frame", state(4, "peek"));
    expect(notch()?.dataset.state).toBe("expanded");
  });
});
