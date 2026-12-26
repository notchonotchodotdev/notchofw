import { Window } from "happy-dom";
import { describe, expect, it } from "vitest";
import { Page } from "../src/page.ts";
import type { HostEvent } from "../src/protocol.ts";
import { Store } from "../src/store.ts";
import { FakeFrames, FakeMotionQuery, FakeTimers } from "./fakes.ts";
import { envelope, render, state, text } from "./frames.ts";

const A = "com.example.a";

function setup() {
  const window = new Window();
  const document = window.document as unknown as Document;
  const root = document.createElement("main");
  document.body.appendChild(root);
  const clock = { now: Date.UTC(2026, 0, 2, 3, 4, 5, 250) };
  const store = new Store(() => clock.now);
  const sent: HostEvent[] = [];
  const grants: [string, string[]][] = [];
  const edits: [string, string, string?][] = [];
  const page = new Page(root, store, {
    send: (event) => sent.push(event),
    setting: () => {},
    platform: () => {},
    reload: () => {},
    os: "macos",
    languages: ["en-US"],
    reducedMotion: new FakeMotionQuery(),
    grant: (plugin, granted) => grants.push([plugin, granted]),
    edit: (plugin, key, value) => edits.push(value === undefined ? [plugin, key] : [plugin, key, value]),
    timers: new FakeTimers(),
    frames: new FakeFrames(),
    now: () => clock.now,
    locale: { locale: "en-US", timeZone: "UTC" },
  });
  const apply = (type: string, payload: unknown) => store.apply(envelope(type, payload));
  const fire = (target: Element | null | undefined, type: string) =>
    target?.dispatchEvent(new window.Event(type, { bubbles: true }) as unknown as Event);
  const panel = () => root.querySelector<HTMLDetailsElement>("details.panels") as HTMLDetailsElement;
  const openPanel = () => {
    panel().open = true;
    fire(panel(), "toggle");
  };
  const events = () => Array.from(root.querySelectorAll<HTMLButtonElement>(".events button"));
  const shown = () => JSON.parse(root.querySelector(".state")?.textContent ?? "null");
  const slot = (name: string) => root.querySelector<HTMLElement>(`.notch[data-display="built-in"] [data-slot="${name}"]`);
  const travel = () => root.querySelector<HTMLElement>(".travel") as HTMLElement;
  return { window, root, store, page, clock, sent, grants, edits, apply, fire, panel, openPanel, events, shown, slot, travel };
}

describe("Panels", () => {
  it("draws nothing while closed, then the state and the event log once opened", () => {
    const { apply, panel, openPanel, events, root, clock } = setup();
    expect(panel().querySelector("summary")?.textContent).toBe("State and events");
    apply("plugin.loaded", { plugin: A, version: "1.0.0" });
    clock.now += 1500;
    apply("state.frame", state(1, "idle", "built-in", { compact: A, page: null, pages: [] }));
    apply("clipboard.write", { text: "x" });
    expect(events()).toEqual([]);
    expect(root.querySelector(".state")?.textContent).toBe("");
    openPanel();
    expect(events().map((e) => e.textContent)).toEqual([
      `03:04:05.250 plugin.loaded ${A}`,
      "03:04:06.750 state.frame built-in",
      "03:04:06.750 clipboard.write",
    ]);
    apply("url.open", { url: "https://example.com/" });
    expect(events()).toHaveLength(4);
  });

  it("shows each display's state and each plugin's trees", () => {
    const { apply, openPanel, shown } = setup();
    openPanel();
    expect(shown()).toEqual({ notches: {}, plugins: {} });
    apply("state.frame", state(1, "peek", "built-in", { compact: A, page: null, pages: [] }));
    apply("render.frame", render(2, { compactLeading: text("hi") }, A));
    expect(shown()).toEqual({
      notches: {
        "built-in": {
          state: { type: "peek" },
          frame: { x: 662, y: 0, width: 188, height: 32 },
          visible: { compact: A, page: null, pages: [] },
        },
      },
      plugins: { [A]: { id: A, revision: 2, trees: { compactLeading: { type: "Text", props: { value: "hi" } } } } },
    });
  });

  it("travels back to before a plugin loaded, holds that picture while messages arrive, and returns to live", () => {
    const { window, apply, openPanel, events, shown, slot, travel, fire, root, sent } = setup();
    openPanel();
    apply("state.frame", state(1, "idle", "built-in", { compact: A, page: null, pages: [] }));
    apply("plugin.loaded", { plugin: A, version: "1.0.0" });
    apply("render.frame", render(2, { compactLeading: text("hi") }, A));
    expect(travel().hidden).toBe(true);
    expect(slot("compactLeading")?.textContent).toBe("hi");
    fire(events()[0], "click");
    expect(slot("compactLeading")?.textContent).toBe("");
    expect(shown().plugins).toEqual({});
    expect(travel().hidden).toBe(false);
    expect(travel().textContent).toBe("Showing 03:04:05.250 Live");
    expect(events()[0]?.getAttribute("aria-current")).toBe("true");
    const buttons = Array.from(root.querySelectorAll(".panels button"));
    expect(buttons.every((b) => b.getAttribute("type") === "button")).toBe(true);
    expect(events()[1]?.hasAttribute("aria-current")).toBe(false);
    expect(root.querySelector<HTMLElement>(".notch")?.hasAttribute("inert")).toBe(true);
    // A notch from the past takes no pointer: the core has moved on.
    const sentBefore = sent.length;
    const move = Object.assign(new window.Event("pointermove", { bubbles: true }), { clientX: 700, clientY: 16 });
    root.dispatchEvent(move as unknown as Event);
    expect(sent.slice(sentBefore)).toEqual([]);
    apply("render.frame", render(3, { compactLeading: text("later") }, A));
    expect(events()).toHaveLength(4);
    expect(slot("compactLeading")?.textContent).toBe("");
    fire(travel().querySelector("button"), "click");
    expect(travel().hidden).toBe(true);
    expect(slot("compactLeading")?.textContent).toBe("later");
    expect(root.querySelector<HTMLElement>(".notch")?.hasAttribute("inert")).toBe(false);
    expect(events().some((e) => e.hasAttribute("aria-current"))).toBe(false);
  });

  it("stops redrawing the panel once it is closed again", () => {
    const { apply, panel, openPanel, events, fire } = setup();
    openPanel();
    apply("clipboard.write", { text: "x" });
    panel().open = false;
    fire(panel(), "toggle");
    apply("clipboard.write", { text: "y" });
    expect(events()).toHaveLength(1);
  });
});

describe("Permission toggles", () => {
  const toggles = (root: HTMLElement) =>
    Array.from(root.querySelectorAll<HTMLInputElement>(".permissions input[type=checkbox]")).map((box) => [
      box.dataset.plugin,
      box.value,
      box.checked,
    ]);

  it("lists each running plugin's declared permissions, checked when granted, and a toggle asks the core", () => {
    const { root, apply, grants, fire } = setup();
    expect(root.querySelector(".permissions summary")?.textContent).toBe("Permissions");
    expect(root.querySelector(".permissions p")?.textContent).toBe("No plugin declares a permission.");
    apply("plugin.permissions", { plugin: A, declared: ["network", "storage"], granted: ["network"] });
    apply("plugin.permissions", { plugin: "b", declared: [], granted: [] });
    const legends = Array.from(root.querySelectorAll(".permissions legend"), (legend) => legend.textContent);
    expect(legends).toEqual([A]);
    expect(root.querySelector(".permissions label")?.textContent).toBe(" network");
    expect(toggles(root)).toEqual([
      [A, "network", true],
      [A, "storage", false],
    ]);
    const network = root.querySelector<HTMLInputElement>(".permissions input") as HTMLInputElement;
    network.checked = false;
    fire(network, "change");
    const storage = root.querySelectorAll<HTMLInputElement>(".permissions input")[1] as HTMLInputElement;
    storage.checked = true;
    fire(storage, "change");
    expect(grants).toEqual([
      [A, []],
      [A, ["storage"]],
    ]);
  });

  it("keeps a box being used while other messages arrive, and redraws when the grants change", () => {
    const { root, apply } = setup();
    apply("plugin.permissions", { plugin: A, declared: ["network"], granted: [] });
    const box = root.querySelector(".permissions input");
    apply("clipboard.write", { text: "x" });
    expect(root.querySelector(".permissions input")).toBe(box);
    apply("plugin.permissions", { plugin: A, declared: ["network"], granted: ["network"] });
    expect(toggles(root)).toEqual([[A, "network", true]]);
    apply("plugin.unloaded", { plugin: A });
    expect(toggles(root)).toEqual([]);
  });
});

describe("Network log", () => {
  it("lists each fetch with its plugin, request, outcome and time, newest last", () => {
    const { root, apply } = setup();
    const entries = () => Array.from(root.querySelectorAll(".network li"), (li) => li.textContent);
    expect(root.querySelector(".network summary")?.textContent).toBe("Network");
    expect(entries()).toEqual([]);
    apply("network.exchange", { plugin: A, method: "GET", url: "https://example.com/a", status: 200, ms: 12 });
    apply("network.exchange", { plugin: A, method: "POST", url: "http://example.com/", error: "not https:", ms: 0 });
    expect(entries()).toEqual([`${A} GET https://example.com/a 200 12 ms`, `${A} POST http://example.com/ not https: 0 ms`]);
    const failed = Array.from(root.querySelectorAll<HTMLElement>(".network li"), (li) => li.dataset.failed);
    expect(failed).toEqual([undefined, ""]);
    const first = root.querySelector(".network li");
    apply("clipboard.write", { text: "x" });
    expect(root.querySelector(".network li")).toBe(first);
  });
});

describe("Arbitration", () => {
  const rows = (root: HTMLElement) => Array.from(root.querySelectorAll(".arbitration li"), (li) => li.textContent);

  it("says for each plugin, by priority, whether it owns the compact slots and how its latest alert went", () => {
    const { root, apply } = setup();
    expect(root.querySelector(".arbitration summary")?.textContent).toBe("Arbitration");
    expect(rows(root)).toEqual([]);
    const reasons = [
      [{ type: "notLoaded" }, "it isn't loaded"],
      [{ type: "noPage" }, "it has no page"],
      [{ type: "tooSoon" }, "its last alert was under 30 s ago"],
      [{ type: "alreadyQueued" }, "another of its alerts is queued"],
      [{ type: "expired" }, "it waited 60 s"],
      [{ type: "revoked" }, "notch.alert was revoked"],
      [{ type: "belowOwner", value: "o" }, "it is below the compact owner, o"],
      [{ type: "notchBusy" }, "the panel is open, opening, collapsing or hidden"],
      [{ type: "userPointing" }, "the pointer is over the notch"],
      [{ type: "outRanked", value: "o" }, "o comes first"],
      [{ type: "firstFrame" }, "it hasn't sent its first frame"],
    ] as const;
    const plugins = [
      { plugin: "o", compact: { type: "owner" }, alert: { type: "shown" } },
      { plugin: "p", compact: { type: "outRanked", value: "o" } },
      { plugin: "q", compact: { type: "inactive" }, alert: { type: "waiting", value: { type: "notchBusy" } } },
      ...reasons.map(([value], n) => ({ plugin: `r${n}`, compact: { type: "inactive" }, alert: { type: "refused", value } })),
    ];
    apply("arbitration", { plugins });
    expect(rows(root)).toEqual([
      "o: owns the compact slots; its alert showed",
      "p: o owns the compact slots",
      "q: isn't active; its alert waits: the panel is open, opening, collapsing or hidden",
      ...reasons.map(([, why], n) => `r${n}: isn't active; its alert was refused: ${why}`),
    ]);
    const list = root.querySelector(".arbitration li");
    apply("clipboard.write", { text: "x" });
    expect(root.querySelector(".arbitration li")).toBe(list);
  });
});

describe("Storage editor", () => {
  const entries = (root: HTMLElement) =>
    Array.from(root.querySelectorAll<HTMLFormElement>(".storage form[data-key]")).map((form) => [
      form.dataset.key,
      form.querySelector("input")?.value,
    ]);

  it("lists each running plugin's stored values as JSON, and sets, adds and deletes keys", () => {
    const { window, root, apply, edits, fire } = setup();
    expect(root.querySelector(".storage summary")?.textContent).toBe("Storage");
    expect(root.querySelector(".storage p")?.textContent).toBe("No plugin declares storage.");
    apply("plugin.storage", { plugin: A, values: { count: 1, name: { first: "Ada" } } });
    expect(root.querySelector(".storage legend")?.textContent).toBe(A);
    expect(root.querySelector(".storage [role=alert]")).toBeNull();
    expect(entries(root)).toEqual([
      ["count", "1"],
      ["name", '{"first":"Ada"}'],
    ]);
    expect(root.querySelector(".storage form[data-key] label")?.textContent).toBe("count");
    const buttons = (form: string) =>
      Array.from(root.querySelectorAll<HTMLButtonElement>(`.storage ${form} button`), (b) => [b.textContent, b.type]);
    expect(buttons('form[data-key="count"]')).toEqual([
      ["Set", "submit"],
      ["Delete", "button"],
    ]);
    expect(buttons("form.add")).toEqual([["Add", "submit"]]);
    const fields = Array.from(root.querySelectorAll<HTMLInputElement>(".storage input"), (i) => [i.name, i.value, i.placeholder]);
    expect(fields).toEqual([
      ["value", "1", ""],
      ["value", '{"first":"Ada"}', ""],
      ["key", "", "key"],
      ["value", "", "JSON value"],
    ]);
    const count = root.querySelector<HTMLFormElement>('.storage form[data-key="count"]') as HTMLFormElement;
    (count.querySelector("input") as HTMLInputElement).value = "2";
    const submit = new window.Event("submit", { bubbles: true, cancelable: true }) as unknown as Event;
    count.dispatchEvent(submit);
    expect(submit.defaultPrevented).toBe(true);
    fire(root.querySelector('.storage form[data-key="name"] button.delete'), "click");
    const add = root.querySelector<HTMLFormElement>(".storage form.add") as HTMLFormElement;
    (add.querySelector("input[name=key]") as HTMLInputElement).value = "flag";
    (add.querySelector("input[name=value]") as HTMLInputElement).value = "true";
    fire(add, "submit");
    expect(edits).toEqual([
      [A, "count", "2"],
      [A, "name"],
      [A, "flag", "true"],
    ]);
  });

  it("shows why an edit was refused, with the old values", () => {
    const { root, apply } = setup();
    apply("plugin.storage", { plugin: A, values: { count: 1 }, refused: "not JSON: EOF" });
    expect(root.querySelector(".storage [role=alert]")?.textContent).toBe("not JSON: EOF");
    expect(entries(root)).toEqual([["count", "1"]]);
  });

  it("keeps a field being edited while other messages arrive, and redraws when the values change", () => {
    const { root, apply } = setup();
    apply("plugin.storage", { plugin: A, values: { count: 1 } });
    const input = root.querySelector(".storage input");
    apply("clipboard.write", { text: "x" });
    expect(root.querySelector(".storage input")).toBe(input);
    apply("plugin.storage", { plugin: A, values: { count: 2 } });
    expect(entries(root)).toEqual([["count", "2"]]);
    apply("plugin.unloaded", { plugin: A });
    expect(entries(root)).toEqual([]);
  });

  it("redraws only the plugin whose values changed: another's form and the field being edited in it stay", () => {
    const { root, apply } = setup();
    const B = "com.example.b";
    apply("plugin.storage", { plugin: A, values: { count: 1 } });
    apply("plugin.storage", { plugin: B, values: { name: "Ada" } });
    const [, b] = Array.from(root.querySelectorAll(".storage fieldset"));
    const typing = b?.querySelector<HTMLInputElement>("form.add input[name=key]") as HTMLInputElement;
    typing.focus();
    typing.value = "fla";
    // A real browser blurs a node that moves, even into its own place, so only A's new fieldset goes in.
    const body = b?.parentElement as HTMLElement;
    const inserted: Node[] = [];
    const insertBefore = body.insertBefore.bind(body);
    body.insertBefore = <T extends Node>(node: T, child: Node | null) => {
      inserted.push(node);
      return insertBefore(node, child);
    };
    apply("plugin.storage", { plugin: A, values: { count: 2 } });
    expect(inserted).toEqual([root.querySelector(".storage fieldset")]);
    expect(entries(root)).toEqual([
      ["count", "2"],
      ["name", '"Ada"'],
    ]);
    expect(root.querySelectorAll(".storage fieldset")[1]).toBe(b);
    expect(typing.value).toBe("fla");
    expect(root.ownerDocument.activeElement).toBe(typing);
    apply("plugin.unloaded", { plugin: A });
    expect(Array.from(root.querySelectorAll(".storage fieldset"))).toEqual([b]);
    expect(root.ownerDocument.activeElement).toBe(typing);
    apply("plugin.unloaded", { plugin: B });
    expect(root.querySelector(".storage p")?.textContent).toBe("No plugin declares storage.");
    apply("plugin.storage", { plugin: B, values: {} });
    expect(root.querySelector(".storage p")).toBeNull();
    expect(root.querySelector(".storage legend")?.textContent).toBe(B);
  });
});
