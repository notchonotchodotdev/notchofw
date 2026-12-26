import { ArbitrationPanel } from "./arbitration.ts";
import type { TimerPort } from "./client.ts";
import { Controls, type ControlsView, type MotionQuery } from "./controls.ts";
import { NetworkLog } from "./network-log.ts";
import { Animator, type FramePort } from "./notch/animator.ts";
import { contains, pathOf, type Shape, shapeOf } from "./notch/shape.ts";
import { Panels } from "./panels.ts";
import { PermissionToggles } from "./permissions.ts";
import type { HostEvent, HostNotice, Permission, PermissionRequest, Platform, PointerKind, Slot, VisiblePlugins } from "./protocol.ts";
import type { Locale } from "./render/format.ts";
import { Renderer } from "./render/renderer.ts";
import { type Edit, StorageEditor } from "./storage.ts";
import type { Connection, Moment, SimulatorState, Store } from "./store.ts";

/** What the page needs from the browser. */
export interface PagePorts {
  send(event: HostEvent): void;
  /** Sets a user setting in the core (§15.6). */
  setting(key: string, value: unknown): void;
  /** Sets the OS plugins run as (the emulated OS), which reloads them. */
  platform(platform: Platform): void;
  /** Hot reload, or with `restart` hot restart, the running plugins. */
  reload(restart: boolean): void;
  /** The OS emulated until another is picked: the developer's own. */
  os: Platform;
  /** The browser's preferred languages, which plugins get until others are typed. */
  languages: readonly string[];
  /** The browser's `(prefers-reduced-motion: reduce)` query, which Reduce Motion starts from. */
  reducedMotion: MotionQuery;
  /** Grants a plugin exactly `granted` of what it declares (the permission toggles). */
  grant(plugin: string, granted: Permission[]): void;
  /** Stores a value (JSON text) in a plugin's storage, or deletes the key without one (the storage editor). */
  edit: Edit;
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
  incompatible: "This simulator and the devserver share no protocol version: update the notcho CLI.",
  unreachable: "Can't reach the devserver. Open the address `notcho dev` printed, with its token.",
};

/** One display's notch: its shape, animated, and a renderer per slot. */
interface NotchView {
  element: HTMLElement;
  animator: Animator;
  slots: Record<Slot, { element: HTMLElement; renderer: Renderer }>;
  /** The page dots under the open panel (§9.2). */
  dots: HTMLElement;
  /** The shape it is moving to, which takes the pointer (§9.1). */
  target: Shape;
}

/**
 * The simulator's picture (spec §16): a notch per display at the shape its state frame asks for, with the trees of
 * the plugins the frame says are visible (§9.5) in their slots. It redraws on every store change.
 */
export class Page {
  private readonly root: HTMLElement;
  private readonly ports: PagePorts;
  private readonly store: Store;
  private readonly status: HTMLElement;
  private readonly prompts: HTMLElement;
  private readonly notices: HTMLElement;
  private readonly errors: HTMLElement;
  private readonly screens: HTMLElement;
  private readonly controls: Controls;
  private screenOf = new Map<string, HTMLElement>();
  private readonly panels: Panels;
  private readonly toggles: PermissionToggles;
  private readonly storage: StorageEditor;
  private readonly network: NetworkLog;
  private readonly arbitration: ArbitrationPanel;
  /** The logged moment shown instead of the live picture, if any. */
  private travelling: Moment | undefined;
  private readonly views = new Map<string, NotchView>();
  /** Where the pointer last moved on the page, if it is on it. */
  private pointerAt: MouseEvent | undefined;
  private readonly unsubscribe: () => void;
  /** What the prompts and notices were last drawn from; redrawn only when it changes, so buttons keep focus. */
  private drawn: Pick<SimulatorState, "connection" | "prompts" | "notices" | "opened" | "errors"> | undefined;

  constructor(root: HTMLElement, store: Store, ports: PagePorts) {
    this.root = root;
    this.ports = ports;
    this.store = store;
    const document = root.ownerDocument;
    this.status = document.createElement("p");
    this.status.className = "status";
    this.prompts = document.createElement("section");
    this.prompts.className = "prompts";
    this.notices = document.createElement("ul");
    this.notices.className = "notices";
    this.errors = document.createElement("section");
    this.errors.className = "errors";
    this.errors.setAttribute("role", "alert");
    this.screens = document.createElement("div");
    this.screens.className = "screens";
    this.screens.addEventListener("click", () => this.clickOutside());
    root.addEventListener("pointermove", (event) => this.moved(event));
    root.addEventListener("pointerleave", () => this.moved(undefined));
    const form = document.createElement("form");
    const { send, setting, platform, reload, os, reducedMotion } = ports;
    this.controls = new Controls(
      form,
      { send, setting, platform, reload, os, reducedMotion, locale: ports.locale.locale, languages: ports.languages },
      (view) => this.setUp(view),
    );
    root.append(this.screens, this.status, this.prompts, this.notices, form, this.errors);
    this.panels = new Panels(root, ports.locale, (moment) => {
      this.travelling = moment;
      this.draw(this.store.state);
    });
    this.toggles = new PermissionToggles(root, ports.grant);
    this.storage = new StorageEditor(root, ports.edit);
    this.network = new NetworkLog(root);
    this.arbitration = new ArbitrationPanel(root);
    this.setUp(this.controls.view);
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
    // A new connection may be to a restarted core, which knows nothing of the simulated setup.
    if (state.connection === "open" && this.drawn?.connection !== "open") this.controls.sync();
    const { prompts, notices, opened } = state;
    if (prompts !== this.drawn?.prompts) this.prompts.replaceChildren(...prompts.map((p) => this.prompt(p)));
    if (notices !== this.drawn?.notices || opened !== this.drawn?.opened) {
      const entries = [...notices.map((n) => this.notice(n)), ...opened.map((url) => this.openedUrl(url))];
      this.notices.replaceChildren(...entries);
    }
    if (state.errors !== this.drawn?.errors) this.drawErrors(state.errors);
    this.drawn = { connection: state.connection, prompts, notices, opened, errors: state.errors };
    const shown = this.travelling?.state ?? state;
    this.panels.draw(shown, this.store.moments, this.travelling);
    // The toggles and the storage editor act on the core now, so they show it live even while travelling.
    this.toggles.draw(state);
    this.storage.draw(state);
    this.network.draw(state.network);
    // Part of the picture, so it follows the moment shown.
    this.arbitration.draw(shown.arbitration);
    this.drawNotches(shown);
  }

  /** Draws `state`'s notches; while travelling they take no input, since the core has moved on. */
  private drawNotches(state: SimulatorState) {
    for (const [display, view] of this.views) {
      if (state.notches[display]) continue;
      dispose(view);
      view.element.remove();
      this.views.delete(display);
    }
    for (const [display, frame] of Object.entries(state.notches)) {
      const target = shapeOf(frame);
      const view = this.views.get(display) ?? this.create(display, target);
      view.element.dataset.state = frame.state.type;
      view.element.toggleAttribute("inert", this.travelling !== undefined);
      // The same frame again is the same target, so the animator carries on unchanged.
      view.target = target;
      view.animator.show(target, frame.animation);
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
        renderer.render(plugin?.trees[slot] ?? null, plugin?.revision ?? 0, plugin?.images);
      }
      this.drawDots(view.dots, frame.visible);
    }
    this.hover();
  }

  /**
   * A dot per page while a page shows, the visible one current; none for a single page (§9.2). A click names its page
   * to the core. Redrawn only when the pages change, so a focused dot keeps focus.
   */
  private drawDots(dots: HTMLElement, { page, pages }: VisiblePlugins) {
    const shown = pages.length > 1 ? pages : [];
    const key = String([page, ...shown]);
    if (dots.dataset.pages === key) return;
    dots.dataset.pages = key;
    dots.hidden = shown.length === 0;
    const document = this.root.ownerDocument;
    dots.replaceChildren(
      ...shown.map((plugin, i) => {
        const dot = document.createElement("button");
        dot.setAttribute("type", "button");
        dot.setAttribute("aria-label", `Page ${i + 1} of ${shown.length}`);
        if (plugin === page) dot.setAttribute("aria-current", "page");
        dot.addEventListener("click", () => this.ports.send({ type: "selectPage", value: { plugin } }));
        return dot;
      }),
    );
  }

  /** The error overlay (§16): each plugin's latest error, its first line over its source-mapped stack. */
  private drawErrors(errors: SimulatorState["errors"]) {
    const document = this.root.ownerDocument;
    const cards = Object.entries(errors).map(([plugin, message]) => {
      const card = document.createElement("article");
      const name = document.createElement("h2");
      name.textContent = plugin;
      const [first, ...stack] = message.split("\n");
      const summary = document.createElement("p");
      summary.textContent = first as string;
      const trace = document.createElement("pre");
      trace.textContent = stack.join("\n");
      card.append(name, summary, trace);
      return card;
    });
    const dismiss = document.createElement("button");
    dismiss.setAttribute("type", "button");
    dismiss.setAttribute("name", "dismiss");
    dismiss.textContent = "Dismiss";
    dismiss.addEventListener("click", () => this.store.dismissErrors());
    this.errors.replaceChildren(...cards, dismiss);
    this.errors.hidden = cards.length === 0;
  }

  /** Draws the simulated displays, marks the page for the stylesheet's Reduce Motion rules, and applies the settings only the page uses to every notch. */
  private setUp({ displays, wallpaper, reduceMotion }: ControlsView) {
    this.root.dataset.wallpaper = wallpaper;
    this.root.toggleAttribute("data-reduce-motion", reduceMotion);
    const document = this.root.ownerDocument;
    this.screenOf = new Map(
      displays.map(({ id, bounds }) => {
        const screen = document.createElement("div");
        screen.className = "screen";
        screen.dataset.display = id;
        Object.assign(screen.style, {
          left: `${bounds.x}px`,
          top: `${bounds.y}px`,
          width: `${bounds.width}px`,
          height: `${bounds.height}px`,
        });
        return [id, screen];
      }),
    );
    this.screens.replaceChildren(...this.screenOf.values());
    for (const view of this.views.values()) this.configure(view);
  }

  private configure(view: NotchView) {
    const { rightToLeft, slowMotion } = this.controls.view;
    view.animator.setSlowMotion(slowMotion);
    for (const { renderer } of Object.values(view.slots)) renderer.setRightToLeft(rightToLeft);
  }

  /** A press off every notch: each notch drawn hears it (§15.2). */
  private clickOutside() {
    for (const display of Object.keys(this.store.state.notches)) this.pointer(display, { type: "clickOutside" });
  }

  private pointer(display: string, kind: PointerKind) {
    this.ports.send({ type: "pointer", value: { display, kind } });
  }

  /** `event` in `display`'s own points (§6.1). */
  private local(display: string, element: HTMLElement, event: MouseEvent) {
    const { left, top } = (this.screenOf.get(display) ?? element).getBoundingClientRect();
    return { x: event.clientX - left, y: event.clientY - top };
  }

  /** The pointer moved on the page, or left it: hover follows the shapes, then each notch under it hears the move. */
  private moved(event: MouseEvent | undefined) {
    this.pointerAt = event;
    for (const [display, value] of this.hover()) this.pointer(display, { type: "move", value });
  }

  /**
   * Decides again which notches the pointer is over, by the shape each is moving to, as the host's click-through does
   * (§9.1); a notch takes the pointer only while over it, and hears it come and go. Returns the notches it is over,
   * each with the pointer in its display's points.
   */
  private hover(): [string, { x: number; y: number }][] {
    const over: [string, { x: number; y: number }][] = [];
    // A notch from the past takes no pointer: the core has moved on.
    const at = this.travelling === undefined ? this.pointerAt : undefined;
    for (const [display, { element, target }] of this.views) {
      const point = at && this.local(display, element, at);
      const now = point !== undefined && contains(target, point);
      if (now) over.push([display, point]);
      if (now === element.hasAttribute("data-over")) continue;
      element.toggleAttribute("data-over", now);
      this.pointer(display, { type: now ? "enter" : "exit" });
    }
    return over;
  }

  /** Asks the user for a plugin's permissions (§12.3): Allow grants them all, Deny declines the install; either closes the prompt. */
  private prompt(request: PermissionRequest): HTMLElement {
    const document = this.root.ownerDocument;
    const dialog = document.createElement("div");
    dialog.className = "prompt";
    const question = document.createElement("p");
    question.textContent = `${request.name} wants ${request.permissions.join(", ")}`;
    dialog.append(question);
    for (const [answer, label, event] of [
      ["allow", "Allow", { type: "permissionDecision", value: { requestId: request.id, granted: request.permissions } }],
      // Deny declines the install, as Cancel does in the Mac prompt (§12.3).
      ["deny", "Deny", { type: "permissionCancelled", value: { requestId: request.id } }],
    ] satisfies [string, string, HostEvent][]) {
      const button = document.createElement("button");
      button.dataset.answer = answer;
      button.textContent = label;
      button.addEventListener("click", () => {
        this.ports.send(event);
        this.store.apply({ type: "permission.dismiss", payload: { requestId: request.id } });
      });
      dialog.append(button);
    }
    return dialog;
  }

  private notice({ severity, plugin, message }: HostNotice): HTMLElement {
    const entry = this.root.ownerDocument.createElement("li");
    entry.dataset.severity = severity;
    entry.textContent = plugin === undefined ? message : `${plugin}: ${message}`;
    return entry;
  }

  /** A link rather than a new tab: a browser blocks windows opened without a click. */
  private openedUrl(url: string): HTMLElement {
    const document = this.root.ownerDocument;
    const entry = document.createElement("li");
    entry.dataset.severity = "info";
    const link = document.createElement("a");
    link.href = url;
    link.target = "_blank";
    link.rel = "noopener noreferrer";
    link.textContent = url;
    entry.append("Opened ", link);
    return entry;
  }

  private create(display: string, target: Shape): NotchView {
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
    const dots = document.createElement("nav");
    dots.className = "page-dots";
    dots.setAttribute("aria-label", "Pages");
    element.append(dots);
    const animator = new Animator(this.ports.frames, (shape, fadeMs) => place(element, svg, path, shape, fadeMs));
    this.root.append(element);
    element.addEventListener("click", (event) => this.pointer(display, { type: "click", value: this.local(display, element, event) }));
    const view = { element, animator, slots, dots, target };
    this.configure(view);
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
