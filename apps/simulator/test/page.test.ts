import { Window } from "happy-dom";
import { describe, expect, it } from "vitest";
import { Page } from "../src/page.ts";
import type { HostEvent, Node, StateFrame } from "../src/protocol.ts";
import { Store } from "../src/store.ts";
import { FakeFrames, FakeTimers } from "./fakes.ts";
import { envelope, render, state, text } from "./frames.ts";

const A = "com.example.a";
const B = "com.example.b";

function setup() {
  const window = new Window();
  const document = window.document as unknown as Document;
  const root = document.createElement("main");
  document.body.appendChild(root);
  const store = new Store();
  const frames = new FakeFrames();
  const timers = new FakeTimers();
  const sent: HostEvent[] = [];
  const page = new Page(root, store, {
    send: (event) => sent.push(event),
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
    expect(svg?.querySelector("path")?.getAttribute("d")).toMatch(/^M 0 0 Q 0 0 0 0 L 0 18/);
  });

  it("springs to a new shape over animation frames", () => {
    const { apply, notch, frames } = setup();
    apply("state.frame", state(1));
    apply("state.frame", {
      ...open(2, { compact: null, page: null }),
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
    apply("state.frame", state(3, "idle", "built-in", { compact: B, page: null }));
    expect(slot("compactLeading")?.textContent).toBe("b leading");
    expect(slot("compactTrailing")?.textContent).toBe("b trailing");
    expect(slot("expanded")?.textContent).toBe("");
    expect(slot("expanded")?.dataset.plugin).toBeUndefined();
    expect(slot("compactLeading")?.dataset.plugin).toBe(B);
    apply("state.frame", open(4, { compact: null, page: A }));
    expect(slot("compactLeading")?.textContent).toBe("");
    expect(slot("compactLeading")?.dataset.plugin).toBeUndefined();
    expect(slot("expanded")?.textContent).toBe("a page");
    expect(slot("expanded")?.dataset.plugin).toBe(A);
  });

  it("redraws a visible plugin's new trees, and UI events carry their revision", () => {
    const { apply, slot, window, sent } = setup();
    apply("state.frame", state(1, "idle", "built-in", { compact: A, page: null }));
    expect(slot("compactLeading")?.textContent).toBe("");
    const button: Node = { type: "Button", props: { label: "Go" }, handlers: { onPress: "1.1" } };
    apply("render.frame", { ...render(2, { compactLeading: button }, A), revision: 7 });
    const element = slot("compactLeading")?.querySelector("button");
    element?.dispatchEvent(new window.Event("click", { bubbles: true }) as unknown as Event);
    expect(sent).toEqual([{ type: "uiEvent", value: { revision: 7, handler: "1.1", value: null } }]);
  });

  it("draws a visible plugin's images from the pixels the devserver serves", () => {
    const { apply, slot } = setup();
    apply("state.frame", state(1, "idle", "built-in", { compact: A, page: null }));
    apply("render.frame", render(2, { compactLeading: { type: "Image", props: { src: "a.png" } } }, A));
    expect(slot("compactLeading")?.querySelector("img")?.hasAttribute("src")).toBe(false);
    apply("image.ready", { plugin: A, src: "a.png", width: 1, height: 1, url: "/images/1.png?token=t" });
    expect(slot("compactLeading")?.querySelector("img")?.getAttribute("src")).toBe("/images/1.png?token=t");
  });

  it("leaves a slot empty for a plugin that isn't loaded or sent no tree for it", () => {
    const { apply, slot } = setup();
    apply("render.frame", render(1, { compactLeading: text("only leading") }, A));
    apply("state.frame", state(2, "idle", "built-in", { compact: A, page: null }));
    expect(slot("compactTrailing")?.textContent).toBe("");
    apply("state.frame", open(3, { compact: null, page: "com.example.gone" }));
    expect(slot("expanded")?.textContent).toBe("");
  });

  it("removes the notch of a display that went, and stops its clocks", () => {
    const { apply, store, notch, root, timers } = setup();
    apply("state.frame", state(1, "idle", "built-in", { compact: A, page: null }));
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
      { type: "permissionDecision", value: { requestId: 4, granted: [] } },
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

  it("stops drawing once disposed", () => {
    const { apply, page, notch, timers, frames } = setup();
    apply("state.frame", state(1, "idle", "built-in", { compact: A, page: null }));
    apply("render.frame", render(2, { compactLeading: { type: "DateText", props: { date: 0, style: "time" } } }, A));
    apply("state.frame", {
      ...open(3, { compact: A, page: null }),
      animation: { type: "spring", value: { response: 0.38, dampingFraction: 0.82 } },
    });
    page.dispose();
    expect(timers.pending.every((t) => t.cancelled)).toBe(true);
    expect(frames.pending).toBe(false);
    apply("state.frame", state(4, "peek"));
    expect(notch()?.dataset.state).toBe("expanded");
  });
});
