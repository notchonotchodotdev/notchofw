import type { TimerPort } from "../client.ts";
import type { HostEvent, Node, UiValue } from "../protocol.ts";
import { type Context, common, components } from "./components.ts";
import type { Locale } from "./format.ts";
import { untilNextSecond } from "./format.ts";

/** What a renderer needs from outside: where UI events go, time, and the system locale. */
export interface RendererPorts {
  send(event: HostEvent): void;
  timers: TimerPort;
  /** Wall-clock time, epoch ms. */
  now(): number;
  locale: Locale;
}

/**
 * Draws one slot's tree into `root` with the component registry, patching the elements already there: an element
 * is kept while its node's type and key stay the same at its place, so controls keep focus and drags. `DateText`s
 * are redrawn on wall-clock second boundaries with no plugin render (§10.5).
 */
export class Renderer {
  private readonly root: HTMLElement;
  private readonly ports: RendererPorts;
  private readonly context: Context;
  /** The node each element last drew, for its handlers. */
  private readonly drawn = new WeakMap<HTMLElement, Node>();
  private cancelTick: (() => void) | undefined;

  constructor(root: HTMLElement, ports: RendererPorts) {
    this.root = root;
    this.ports = ports;
    this.context = {
      document: root.ownerDocument,
      revision: 0,
      images: {},
      locale: ports.locale,
      now: ports.now,
      timers: ports.timers,
      emit: (el, name, value) => this.emit(el, name, value),
    };
  }

  /** Draws `tree`; `images` maps its `Image` sources to the URLs of their pixels, where ready. */
  render(tree: Node | null, revision: number, images: Readonly<Record<string, string>> = {}) {
    this.context.revision = revision;
    this.context.images = images;
    this.patchChildren(this.root, tree ? [tree] : []);
    this.tick();
  }

  /** Mirrors rows and logical edges for a right-to-left locale (§10.6). */
  setRightToLeft(rightToLeft: boolean) {
    this.root.setAttribute("dir", rightToLeft ? "rtl" : "ltr");
  }

  dispose() {
    this.cancelTick?.();
  }

  private patch(el: HTMLElement | undefined, node: Node): HTMLElement {
    const entry = components[node.type];
    const kept = el?.dataset.type === node.type && el.dataset.key === (node.key ?? "") ? el : undefined;
    const target = kept ?? entry.create(this.context);
    target.dataset.type = node.type;
    target.dataset.key = node.key ?? "";
    this.drawn.set(target, node);
    // A container's children, none when the core sent none (an empty list is left out of the tree).
    const container = entry.container?.(target);
    if (container) this.patchChildren(container, node.children ?? []);
    common(target, node);
    entry.update(target, node, this.context);
    return target;
  }

  // shortcut: children are matched by position, so reordering keyed children redraws them; match by key if a
  // reordered control ever needs to keep its state.
  private patchChildren(parent: HTMLElement, nodes: readonly Node[]) {
    nodes.forEach((node, i) => {
      const existing = parent.children[i] as HTMLElement | undefined;
      const next = this.patch(existing, node);
      if (!existing) parent.append(next);
      else if (next !== existing) existing.replaceWith(next);
    });
    for (const extra of Array.from(parent.children).slice(nodes.length)) extra.remove();
  }

  private emit(el: HTMLElement, name: string, value: UiValue): boolean {
    const handler = (this.drawn.get(el) as Node).handlers?.[name];
    if (handler === undefined) return false;
    this.ports.send({ type: "uiEvent", value: { revision: this.context.revision, handler, value } });
    return true;
  }

  /** Redraws every `DateText` now and again at the next second, while any is drawn and still changing. */
  private tick() {
    this.cancelTick?.();
    this.cancelTick = undefined;
    const dates = Array.from(this.root.querySelectorAll<HTMLElement>('[data-type="DateText"]'));
    let changing = false;
    for (const el of dates) {
      const node = this.drawn.get(el) as Extract<Node, { type: "DateText" }>;
      components.DateText.update(el, node, this.context);
      const { style, date, countsDown } = node.props;
      const ended = style === "timer" && countsDown === true && (date ?? Number.POSITIVE_INFINITY) <= this.ports.now();
      changing ||= !ended;
    }
    if (changing) this.cancelTick = this.ports.timers.after(untilNextSecond(this.ports.now()), () => this.tick());
  }
}
