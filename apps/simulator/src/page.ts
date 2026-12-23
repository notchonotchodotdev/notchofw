import type { TimerPort } from "./client.ts";
import { Animator, type FramePort } from "./notch/animator.ts";
import { pathOf, type Shape, shapeOf } from "./notch/shape.ts";
import type { HostEvent, Slot } from "./protocol.ts";
import type { Locale } from "./render/format.ts";
import { Renderer } from "./render/renderer.ts";
import type { Connection, SimulatorState, Store } from "./store.ts";

/** What the page needs from the browser. */
export interface PagePorts {
  send(event: HostEvent): void;
  timers: TimerPort;
  frames: FramePort;
  /** Wall-clock time, epoch ms. */
  now(): number;
  locale: Locale;
}

const SLOTS: readonly Slot[] = ["compactLeading", "compactTrailing", "expanded"];
const SVG = "http://www.w3.org/2000/svg";

const STATUS: Record<Connection, string> = {
  connecting: "Connecting to the devserver…",
  open: "",
  closed: "The connection is closed.",
  incompatible: "This simulator and the devserver share no protocol version: update the Notcho CLI.",
  unreachable: "Can't reach the devserver. Open the address `notcho dev` printed, with its token.",
};

/** One display's notch: its shape, animated, and a renderer per slot. */
interface NotchView {
  element: HTMLElement;
  animator: Animator;
  slots: Record<Slot, { element: HTMLElement; renderer: Renderer }>;
}

/**
 * The simulator's picture (spec §16): a notch per display at the shape its state frame asks for, with the trees of
 * the plugins the frame says are visible (§9.5) in their slots. It redraws on every store change.
 */
export class Page {
  private readonly root: HTMLElement;
  private readonly ports: PagePorts;
  private readonly status: HTMLElement;
  private readonly views = new Map<string, NotchView>();
  private readonly unsubscribe: () => void;

  constructor(root: HTMLElement, store: Store, ports: PagePorts) {
    this.root = root;
    this.ports = ports;
    this.status = root.ownerDocument.createElement("p");
    this.status.className = "status";
    root.append(this.status);
    this.unsubscribe = store.subscribe((state) => this.draw(state));
    this.draw(store.state);
  }

  dispose() {
    this.unsubscribe();
    for (const view of this.views.values()) dispose(view);
  }

  private draw(state: SimulatorState) {
    this.status.dataset.connection = state.connection;
    this.status.textContent = STATUS[state.connection];
    for (const [display, view] of this.views) {
      if (state.notches[display]) continue;
      dispose(view);
      view.element.remove();
      this.views.delete(display);
    }
    for (const [display, frame] of Object.entries(state.notches)) {
      const view = this.views.get(display) ?? this.create(display);
      view.element.dataset.state = frame.state.type;
      // The same frame again is the same target, so the animator carries on unchanged.
      view.animator.show(shapeOf(frame), frame.animation);
      for (const slot of SLOTS) {
        const id = slot === "expanded" ? frame.visible.page : frame.visible.compact;
        const { element, renderer } = view.slots[slot];
        if (id === null) {
          delete element.dataset.plugin;
          renderer.render(null, 0);
          continue;
        }
        const plugin = state.plugins[id];
        element.dataset.plugin = id;
        renderer.render(plugin?.trees[slot] ?? null, plugin?.revision ?? 0);
      }
    }
  }

  private create(display: string): NotchView {
    const document = this.root.ownerDocument;
    const element = document.createElement("div");
    element.className = "notch";
    element.dataset.display = display;
    const svg = document.createElementNS(SVG, "svg");
    const path = document.createElementNS(SVG, "path");
    svg.append(path);
    element.append(svg);
    const slots = {} as NotchView["slots"];
    for (const slot of SLOTS) {
      const root = document.createElement("div");
      root.dataset.slot = slot;
      element.append(root);
      slots[slot] = { element: root, renderer: new Renderer(root, this.ports) };
    }
    const animator = new Animator(this.ports.frames, (shape, fadeMs) => place(element, svg, path, shape, fadeMs));
    this.root.append(element);
    const view = { element, animator, slots };
    this.views.set(display, view);
    return view;
  }
}

/**
 * Puts the notch at `shape`: the element at its frame in page coordinates, the path in the element's own, its
 * concave top corners overflowing the frame.
 */
function place(element: HTMLElement, svg: SVGElement, path: SVGPathElement, shape: Shape, fadeMs: number) {
  const { x, y, width, height } = shape;
  Object.assign(element.style, {
    left: `${x}px`,
    top: `${y}px`,
    width: `${width}px`,
    height: `${height}px`,
    transition: fadeMs > 0 ? `opacity ${fadeMs}ms` : "",
  });
  svg.setAttribute("width", String(width));
  svg.setAttribute("height", String(height));
  path.setAttribute("d", pathOf({ ...shape, x: 0, y: 0 }));
}

function dispose(view: NotchView) {
  view.animator.dispose();
  for (const { renderer } of Object.values(view.slots)) renderer.dispose();
}
