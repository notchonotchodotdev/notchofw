import { Window } from "happy-dom";
import type { HostEvent, Node } from "../src/protocol.ts";
import { Renderer } from "../src/render/renderer.ts";
import { FakeTimers } from "./fakes.ts";

/** A renderer drawing into a fresh document, with fake time and the events it sent. */
export function setup(now = Date.UTC(2026, 0, 2, 3, 4, 5, 250)) {
  const window = new Window();
  const document = window.document as unknown as Document;
  const root = document.createElement("div");
  document.body.appendChild(root);
  const sent: HostEvent[] = [];
  const timers = new FakeTimers();
  const clock = { now };
  const renderer = new Renderer(root, {
    send: (event) => sent.push(event),
    timers,
    now: () => clock.now,
    locale: { locale: "en-US", timeZone: "UTC" },
  });
  const fire = (target: Element, type: string, init: Record<string, unknown> = {}) =>
    target.dispatchEvent(Object.assign(new window.Event(type, { bubbles: true }), init) as unknown as Event);
  const draw = (tree: Node | null, revision = 1) => renderer.render(tree, revision);
  const one = <E extends Element = HTMLElement>(selector: string) => {
    const found = root.querySelector(selector);
    if (!found) throw new Error(`nothing matches ${selector}: ${root.innerHTML}`);
    return found as unknown as E;
  };
  /** The UI events sent, as `[handler, value, revision]`. */
  const events = () =>
    sent.map((e) => {
      if (e.type !== "uiEvent") throw new Error(`not a UI event: ${e.type}`);
      return [e.value.handler, e.value.value, e.value.revision];
    });
  return { window, document, root, renderer, timers, clock, fire, draw, one, events };
}
