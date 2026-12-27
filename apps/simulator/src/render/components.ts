import type { TimerPort } from "../client.ts";
import type {
  AccessibilityRole,
  Color,
  Marquee,
  Node,
  OverlayAlign,
  PlainProps,
  StackProps,
  TextStyle,
  TextWeight,
  UiValue,
} from "../protocol.ts";
import { dateText, formatText, type Locale } from "./format.ts";
import { glyph } from "./icons.ts";
import { applyBox, applyLayout, attribute, color, px } from "./layout.ts";
import { menuPosition } from "./menu.ts";
import { levels, sparklinePaths, sparklineSummary } from "./sparkline.ts";

/** `Slider.onChange` is throttled to 30 a second, on the trailing edge (§10.5). */
export const THROTTLE_MS = 1000 / 30;

/** What a component entry needs from the renderer drawing it. */
export interface Context {
  document: Document;
  /** The revision of the tree being drawn, which events refer back to. */
  revision: number;
  /** The URL of each `Image` source's pixels that are ready. */
  images: Readonly<Record<string, string>>;
  locale: Locale;
  now(): number;
  timers: TimerPort;
  /** Fires handler `name` of the node last drawn in `el`; false when it has none. */
  emit(el: HTMLElement, name: string, value: UiValue): boolean;
}

/** One component's renderer entry (§10.4): makes its element, then brings it up to date with each node drawn in it. */
export interface Entry {
  create(ctx: Context): HTMLElement;
  /** A container's element its children are drawn into; none for a component that takes no children. */
  container?(el: HTMLElement): HTMLElement;
  /** Runs after the node's children are drawn. */
  update(el: HTMLElement, node: Node, ctx: Context): void;
}

type ComponentType = Node["type"];
type Props<T extends ComponentType> = Extract<Node, { type: T }>["props"];
const props = <T extends ComponentType>(node: Node) => node.props as Props<T>;

const element = (tag: string) => (ctx: Context) => ctx.document.createElement(tag);
const itself = (el: HTMLElement) => el;

const FLEX: Record<string, string> = {
  start: "flex-start",
  center: "center",
  end: "flex-end",
  stretch: "stretch",
  between: "space-between",
};

const OVERLAY: Record<OverlayAlign, [string, string]> = {
  topStart: ["start", "start"],
  top: ["start", "center"],
  topEnd: ["start", "end"],
  start: ["center", "start"],
  center: ["center", "center"],
  end: ["center", "end"],
  bottomStart: ["end", "start"],
  bottom: ["end", "center"],
  bottomEnd: ["end", "end"],
};

const WEIGHT = { regular: "400", medium: "500", semibold: "600", bold: "700" };

/** The revision of the tree each control's last local event came from (§10.5). */
const lastEvent = new WeakMap<HTMLElement, number>();
/** Sliders being dragged and text fields composing: the user owns their value meanwhile. */
const held = new WeakSet<HTMLElement>();

/** The values each control sent and the plugin hasn't drawn back yet, oldest first, none twice in a row. */
const unanswered = new WeakMap<HTMLElement, UiValue[]>();
/**
 * How many unanswered values a control keeps: a plugin that never draws a field back would otherwise grow the
 * list with every keystroke. The oldest go first; a late answer to one of them then shows as the plugin's value,
 * until the answers to the newer ones arrive.
 */
const UNANSWERED = 64;

/**
 * Applies the plugin's `value` to a control unless the user's own newer value must stay (§10.5): the tree
 * isn't newer than the last event, or `value` is the plugin's late answer to an earlier value than the last
 * one sent (the first match, so a value sent twice waits for its later answer).
 */
function control(el: HTMLElement, ctx: Context, value: UiValue, apply: () => void) {
  const last = lastEvent.get(el);
  if (held.has(el) || (last !== undefined && ctx.revision <= last)) return;
  const values = unanswered.get(el) ?? [];
  const at = values.indexOf(value);
  if (at !== -1 && at < values.length - 1) {
    values.splice(0, at + 1);
    return;
  }
  unanswered.delete(el);
  apply();
}

function sent(el: HTMLElement, ctx: Context, name: string, value: UiValue) {
  if (!ctx.emit(el, name, value)) return;
  lastEvent.set(el, ctx.revision);
  const values = unanswered.get(el) ?? [];
  if (values.at(-1) !== value) unanswered.set(el, [...values, value].slice(-UNANSWERED));
}

/** The text props `Text` and `DateText` share (§10.5). */
function textStyle(
  el: HTMLElement,
  style: TextStyle | undefined,
  weight: TextWeight | undefined,
  tint: Color | undefined,
  tabular: boolean,
) {
  el.className = `text-${style ?? "body"}`;
  el.style.fontWeight = WEIGHT[weight ?? "regular"];
  el.style.color = color(tint);
  el.style.fontVariantNumeric = tabular ? "tabular-nums" : "";
}

/** The space between a marquee's text and the copy that follows it, in px. */
export const MARQUEE_GAP = 24;

/**
 * A marquee `Text` (§10.5): its text then a copy for VoiceOver to skip, in a track the stylesheet moves while it
 * overflows (`measureMarquee`, `data-marquee` `scrolling`), at `speed` px a second after `delay` seconds. The track is kept while the text stays, so
 * a new render doesn't restart it.
 */
function marqueeText(el: HTMLElement, text: string, marquee: Marquee | true, ctx: Context) {
  // `true` has none of the options, so it takes both defaults.
  const { speed = 30, delay = 1.5 } = marquee as Marquee;
  if (el.querySelector(":scope > .marquee > span")?.textContent !== text) {
    const track = ctx.document.createElement("span");
    track.className = "marquee";
    const copy = Object.assign(ctx.document.createElement("span"), { textContent: text });
    copy.setAttribute("aria-hidden", "true");
    track.append(Object.assign(ctx.document.createElement("span"), { textContent: text }), copy);
    el.replaceChildren(track);
  }
  el.style.setProperty("--marquee-speed", String(speed));
  el.style.setProperty("--marquee-delay", `${delay}s`);
  measureMarquee(el);
}

/**
 * Scrolls a marquee whose text overflows its box, by the text and the gap each loop; stills one that fits.
 * shortcut: measured as it is drawn, so a box that later grows or shrinks (a font loading, the notch resizing) keeps the
 * last answer until the next render; measure on a ResizeObserver if that shows.
 */
function measureMarquee(el: HTMLElement) {
  const text = el.querySelector(".marquee > span") as HTMLElement;
  el.dataset.marquee = text.offsetWidth > el.clientWidth ? "scrolling" : "still";
  el.style.setProperty("--marquee-distance", String(text.offsetWidth + MARQUEE_GAP));
}

function icon(ctx: Context, name: string) {
  const span = ctx.document.createElement("span");
  span.dataset.icon = name;
  span.append(...glyph(ctx.document, name));
  return span;
}

/** Every component's entry (§10.5): adding a component adds one entry here. */
export const components: Record<ComponentType, Entry> = {
  Stack: {
    create: element("div"),
    container: itself,
    update(el, node) {
      const { direction, spacing, align, justify } = props<"Stack">(node);
      el.style.display = "flex";
      el.style.flexDirection = direction ?? "column";
      el.style.gap = px(spacing ?? 0);
      el.style.alignItems = FLEX[align ?? "start"] as string;
      el.style.justifyContent = FLEX[justify ?? "start"] as string;
      applyBox(el, props<"Stack">(node));
      fillChildren(el, node);
    },
  },
  Overlay: {
    create: element("div"),
    container: itself,
    update(el, node) {
      const [vertical, horizontal] = OVERLAY[props<"Overlay">(node).align ?? "center"];
      el.style.display = "grid";
      el.style.alignItems = vertical;
      el.style.justifyItems = horizontal;
      for (const child of Array.from(el.children) as HTMLElement[]) {
        child.style.gridArea = "1 / 1";
        // A filling child takes the overlay's size, as SwiftUI's ZStack offers it (docs/parity.md).
        child.style.justifySelf = fillsAxis(child, "width") ? "stretch" : "";
        child.style.alignSelf = fillsAxis(child, "height") ? "stretch" : "";
      }
      applyBox(el, props<"Overlay">(node));
    },
  },
  Spacer: {
    create: element("div"),
    update(el, node) {
      el.style.flexGrow = "1";
      // Never shorter than its `minLength`, as SwiftUI's.
      el.style.flexShrink = "0";
      el.style.flexBasis = px(props<"Spacer">(node).minLength ?? 0);
    },
  },
  Divider: { create: element("hr"), update() {} },
  List: {
    create(ctx) {
      const list = ctx.document.createElement("div");
      list.setAttribute("role", "list");
      list.style.display = "flex";
      list.style.flexDirection = "column";
      return list;
    },
    container: itself,
    update(el, node) {
      fillChildren(el, node);
    },
  },
  Text: {
    create: element("span"),
    update(el, node, ctx) {
      const { value, format, style, weight, lines, tabularDigits, marquee } = props<"Text">(node);
      const text = format ? formatText(format, ctx.locale) : (value ?? "");
      if (marquee) marqueeText(el, text, marquee, ctx);
      else {
        el.textContent = text;
        attribute(el, "data-marquee", undefined);
      }
      textStyle(el, style, weight, props<"Text">(node).color, tabularDigits ?? false);
      // The stylesheet clamps `[data-lines]` to `--lines` lines.
      // A marquee draws one line whatever its `lines`.
      const limit = marquee ? undefined : lines;
      attribute(el, "data-lines", limit === undefined ? undefined : "");
      el.style.setProperty("--lines", limit === undefined ? "" : String(limit));
    },
  },
  DateText: {
    create: element("span"),
    update(el, node, ctx) {
      const date = props<"DateText">(node);
      el.textContent = dateText(date, ctx.now(), ctx.locale);
      textStyle(el, date.textStyle, date.weight, date.color, date.tabularDigits ?? true);
    },
  },
  Icon: {
    create: element("span"),
    update(el, node, ctx) {
      const { name, size } = props<"Icon">(node);
      if (el.dataset.icon !== name) el.replaceChildren(...glyph(ctx.document, name));
      el.dataset.icon = name;
      el.style.width = el.style.height = px(size ?? 16);
      el.style.color = color(props<"Icon">(node).color);
    },
  },
  Image: {
    // The pixels the core decoded, re-encoded by the devserver; without them the box is a placeholder (ADR 0011).
    // An empty `alt` keeps an unlabelled image from being read out by its URL; a label comes as `aria-label`.
    create: (ctx) => Object.assign(ctx.document.createElement("img"), { alt: "" }),
    update(el, node, ctx) {
      const { src, fit, radius } = props<"Image">(node);
      el.dataset.src = src;
      attribute(el, "src", ctx.images[src]);
      el.style.objectFit = fit ?? "contain";
      el.style.borderRadius = px(radius ?? 0);
    },
  },
  Button: {
    create(ctx) {
      const button = ctx.document.createElement("button");
      button.addEventListener("click", () => ctx.emit(button, "onPress", null));
      return button;
    },
    update(el, node, ctx) {
      const { label, variant } = props<"Button">(node);
      const name = props<"Button">(node).icon;
      el.replaceChildren(...(name ? [icon(ctx, name)] : []), label ?? "");
      el.className = `button-${variant ?? "secondary"}`;
      // The tint fills a primary button and colours another's label, as SwiftUI's `tint` does.
      const tint = color(props<"Button">(node).color);
      el.style.backgroundColor = variant === "primary" ? tint : "";
      el.style.color = variant === "primary" ? "" : tint;
      (el as HTMLButtonElement).disabled = !node.handlers?.onPress;
    },
  },
  Pressable: {
    // A container that presses (§10.5): the innermost control under the pointer, or the one focused, takes the press.
    create(ctx) {
      const el = ctx.document.createElement("div");
      el.setAttribute("role", "button");
      // Its children are laid out as in a `Stack` with the defaults: a column, at the start.
      Object.assign(el.style, { display: "flex", flexDirection: "column", alignItems: "flex-start" });
      const press = () => el.hasAttribute("aria-disabled") || ctx.emit(el, "onPress", null);
      el.addEventListener("click", (event) => {
        if ((event.target as Element).closest('button, input, label, [data-type="Pressable"]') === el) press();
      });
      el.addEventListener("keydown", (event) => {
        if (event.target !== el || (event.key !== " " && event.key !== "Enter")) return;
        event.preventDefault();
        press();
      });
      return el;
    },
    container: itself,
    update(el, node) {
      const enabled = node.handlers?.onPress !== undefined && !props<"Pressable">(node).disabled;
      attribute(el, "aria-disabled", enabled ? undefined : "true");
      attribute(el, "tabindex", enabled ? "0" : undefined);
      fillChildren(el, node);
    },
  },
  Toggle: {
    create(ctx) {
      const label = ctx.document.createElement("label");
      const box = ctx.document.createElement("input");
      box.type = "checkbox";
      box.setAttribute("role", "switch");
      box.addEventListener("change", () => sent(label, ctx, "onChange", box.checked));
      label.append(box, ctx.document.createElement("span"));
      return label;
    },
    update(el, node, ctx) {
      const { value, label } = props<"Toggle">(node);
      const [box, text] = Array.from(el.children) as [HTMLInputElement, HTMLElement];
      text.textContent = label;
      box.disabled = !node.handlers?.onChange;
      control(el, ctx, value, () => {
        box.checked = value;
      });
    },
  },
  Slider: {
    create(ctx) {
      const range = ctx.document.createElement("input");
      range.type = "range";
      let cancel: (() => void) | undefined;
      const flush = () => {
        cancel = undefined;
        sent(range, ctx, "onChange", Number(range.value));
      };
      range.addEventListener("pointerdown", () => held.add(range));
      range.addEventListener("input", () => {
        cancel ??= ctx.timers.after(THROTTLE_MS, flush);
      });
      range.addEventListener("change", () => {
        held.delete(range);
        if (cancel) {
          cancel();
          flush();
        }
        sent(range, ctx, "onCommit", Number(range.value));
      });
      return range;
    },
    update(el, node, ctx) {
      const { value, min, max, step } = props<"Slider">(node);
      const range = el as HTMLInputElement;
      range.min = String(min);
      range.max = String(max);
      range.step = step === undefined ? "any" : String(step);
      range.disabled = !node.handlers?.onChange && !node.handlers?.onCommit;
      range.style.accentColor = color(props<"Slider">(node).color);
      control(el, ctx, value, () => {
        range.value = String(value);
      });
    },
  },
  ProgressBar: {
    create(ctx) {
      const bar = ctx.document.createElement("progress");
      bar.max = 1;
      return bar;
    },
    update(el, node) {
      const { value } = props<"ProgressBar">(node);
      attribute(el, "value", value === undefined ? undefined : String(value));
      el.style.accentColor = el.style.color = color(props<"ProgressBar">(node).color);
    },
  },
  ProgressRing: {
    create(ctx) {
      const ring = ctx.document.createElement("div");
      ring.setAttribute("role", "progressbar");
      const svg = ctx.document.createElementNS(SVG, "svg");
      svg.setAttribute("viewBox", "0 0 1 1");
      for (const _ of [0, 1]) {
        const circle = ctx.document.createElementNS(SVG, "circle");
        circle.setAttribute("cx", "0.5");
        circle.setAttribute("cy", "0.5");
        circle.setAttribute("fill", "none");
        circle.setAttribute("pathLength", "1");
        svg.append(circle);
      }
      ring.append(svg);
      return ring;
    },
    update(el, node) {
      const { value, size = 20, lineWidth = 3 } = props<"ProgressRing">(node);
      el.style.width = el.style.height = px(size);
      el.style.color = color(props<"ProgressRing">(node).color);
      // An indeterminate ring shows a quarter arc, which the stylesheet spins.
      el.classList.toggle("indeterminate", value === undefined);
      attribute(el, "aria-valuenow", value === undefined ? undefined : String(value));
      for (const circle of Array.from(el.querySelectorAll("circle"))) {
        circle.setAttribute("r", String((size - lineWidth) / 2 / size));
        circle.setAttribute("stroke-width", String(lineWidth));
      }
      (el.querySelector("circle:last-child") as SVGCircleElement).setAttribute("stroke-dasharray", `${value ?? 0.25} 1`);
    },
  },
  Sparkline: {
    // Drawn left to right in every language, as a chart of time (§10.5); the box stretches to the layout's size and the
    // line keeps its width.
    create(ctx) {
      const el = ctx.document.createElement("div");
      el.setAttribute("role", "img");
      const svg = ctx.document.createElementNS(SVG, "svg");
      svg.setAttribute("viewBox", "0 0 1 1");
      svg.setAttribute("preserveAspectRatio", "none");
      const area = ctx.document.createElementNS(SVG, "path");
      area.setAttribute("fill", "currentColor");
      const line = ctx.document.createElementNS(SVG, "path");
      const stroke = { fill: "none", stroke: "currentColor", "stroke-linecap": "round", "stroke-linejoin": "round" };
      for (const [name, value] of Object.entries(stroke)) line.setAttribute(name, value);
      line.setAttribute("vector-effect", "non-scaling-stroke");
      svg.append(area, line);
      el.append(svg);
      return el;
    },
    update(el, node, ctx) {
      const { values, kind, lineWidth = 1.5, fill = false, min, max, width, height, accessibilityValue } = props<"Sparkline">(node);
      // 64 × 20 pt unless the layout sizes it.
      el.style.width = px(width ?? 64);
      el.style.height = px(height ?? 20);
      el.style.color = color(props<"Sparkline">(node).color ?? "accent");
      const bar = kind === "bar";
      const paths = sparklinePaths(levels(values, min, max), bar, fill);
      const [area, line] = Array.from(el.querySelectorAll("path")) as [SVGPathElement, SVGPathElement];
      area.setAttribute("d", paths.area);
      area.setAttribute("fill-opacity", bar ? "1" : "0.25");
      line.setAttribute("d", paths.line);
      line.setAttribute("stroke-width", String(lineWidth));
      if (accessibilityValue === undefined) attribute(el, "aria-valuetext", sparklineSummary(values, ctx.locale.locale));
    },
  },
  Menu: {
    // A secondary button that opens its items in a popup over the panel, placed by `menuPosition`; the arrow keys,
    // Home and End move through the items that can be chosen, Return or Space chooses, Escape or leaving closes.
    create(ctx) {
      const el = ctx.document.createElement("div");
      const trigger = ctx.document.createElement("button");
      trigger.className = "button-secondary";
      trigger.setAttribute("aria-haspopup", "menu");
      trigger.setAttribute("aria-expanded", "false");
      const list = ctx.document.createElement("div");
      list.setAttribute("role", "menu");
      list.className = "menu";
      list.hidden = true;
      trigger.addEventListener("click", () => (list.hidden ? openMenu(el, ctx) : closeMenu(el, true)));
      list.addEventListener("click", (event) => {
        const chosen = (event.target as Element).closest<HTMLElement>('[data-type="MenuItem"]');
        if (chosen) choose(el, chosen, ctx);
      });
      list.addEventListener("keydown", (event) => menuKey(el, event, ctx));
      el.addEventListener("focusout", (event) => el.contains(event.relatedTarget as Element | null) || closeMenu(el, false));
      el.append(trigger, list);
      return el;
    },
    container: (el) => el.lastElementChild as HTMLElement,
    update(el, node, ctx) {
      const { label } = props<"Menu">(node);
      const name = props<"Menu">(node).icon;
      const trigger = el.firstElementChild as HTMLButtonElement;
      trigger.replaceChildren(...(name ? [icon(ctx, name)] : []), label ?? "");
      // `common` labelled the box; the trigger is what is read.
      attribute(trigger, "aria-label", el.getAttribute("aria-label") ?? undefined);
      el.removeAttribute("aria-label");
      // With nothing left to choose (none sent, or the plugin removed the last while open) it is dimmed and closed.
      trigger.disabled = choices(el).length === 0;
      if (trigger.disabled) closeMenu(el, false);
    },
  },
  MenuItem: {
    create(ctx) {
      const el = ctx.document.createElement("div");
      el.setAttribute("role", "menuitem");
      return el;
    },
    update(el, node, ctx) {
      const { label, destructive } = props<"MenuItem">(node);
      const name = props<"MenuItem">(node).icon;
      el.replaceChildren(...(name ? [icon(ctx, name)] : []), label);
      el.classList.toggle("destructive", destructive === true);
      const enabled = node.handlers?.onSelect !== undefined && !props<"MenuItem">(node).disabled;
      attribute(el, "aria-disabled", enabled ? undefined : "true");
      attribute(el, "tabindex", enabled ? "-1" : undefined);
    },
  },
  TextField: {
    create(ctx) {
      const input = ctx.document.createElement("input");
      input.type = "text";
      input.addEventListener("compositionstart", () => held.add(input));
      input.addEventListener("compositionend", () => {
        held.delete(input);
        sent(input, ctx, "onChange", input.value);
      });
      input.addEventListener("input", () => held.has(input) || sent(input, ctx, "onChange", input.value));
      input.addEventListener("keydown", (event) => {
        if (event.key === "Enter" && !event.isComposing && !held.has(input)) sent(input, ctx, "onSubmit", input.value);
      });
      return input;
    },
    update(el, node, ctx) {
      const { value, placeholder } = props<"TextField">(node);
      const input = el as HTMLInputElement;
      input.placeholder = placeholder ?? "";
      input.disabled = !node.handlers?.onChange && !node.handlers?.onSubmit;
      // The browser puts the caret at the end of a new value and keeps it for the same one.
      control(el, ctx, value, () => {
        input.value = value;
      });
    },
  },
};

const SVG = "http://www.w3.org/2000/svg";

/** The items of the menu `el` that can be chosen: with `onSelect`, not disabled. */
const choices = (el: HTMLElement) => Array.from(el.querySelectorAll<HTMLElement>('[data-type="MenuItem"][tabindex]'));

function openMenu(el: HTMLElement, ctx: Context) {
  const [trigger, list] = Array.from(el.children) as [HTMLElement, HTMLElement];
  list.hidden = false;
  trigger.setAttribute("aria-expanded", "true");
  const view = ctx.document.defaultView as Window;
  const rect = trigger.getBoundingClientRect();
  const size = { width: list.offsetWidth, height: list.offsetHeight };
  const at = menuPosition(rect, size, { width: view.innerWidth, height: view.innerHeight }, el.closest('[dir="rtl"]') !== null);
  list.style.left = px(at.left);
  list.style.top = px(at.top);
  (choices(el)[0] as HTMLElement).focus();
}

/** Closes the menu `el`, giving the focus back to its trigger when `refocus`. */
function closeMenu(el: HTMLElement, refocus: boolean) {
  const [trigger, list] = Array.from(el.children) as [HTMLElement, HTMLElement];
  list.hidden = true;
  trigger.setAttribute("aria-expanded", "false");
  if (refocus) trigger.focus();
}

/** Sends `item`'s `onSelect`, unless it can't be chosen, and closes its menu. */
function choose(el: HTMLElement, item: HTMLElement, ctx: Context) {
  if (!item.hasAttribute("tabindex")) return;
  ctx.emit(item, "onSelect", null);
  closeMenu(el, true);
}

function menuKey(el: HTMLElement, event: KeyboardEvent, ctx: Context) {
  const items = choices(el);
  const at = items.indexOf(event.target as HTMLElement);
  const next: Record<string, number> = {
    ArrowDown: (at + 1) % items.length,
    ArrowUp: at <= 0 ? items.length - 1 : at - 1,
    Home: 0,
    End: items.length - 1,
  };
  const to = next[event.key];
  if (to !== undefined) (items[to] as HTMLElement).focus();
  else if (event.key === "Enter" || event.key === " ") choose(el, event.target as HTMLElement, ctx);
  else if (event.key === "Escape") closeMenu(el, true);
  else return;
  // Handled here: Space doesn't scroll the panel, and Escape doesn't reach it.
  event.preventDefault();
  event.stopPropagation();
}

/** The ARIA role of each accessibility role (§19). */
const ARIA_ROLES: Record<AccessibilityRole, string> = {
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

/** The components that take input: their own disabled state is the one read (§19). A `Pressable` sets its own as it updates. */
const CONTROLS = new Set<Node["type"]>(["Button", "Toggle", "Slider", "TextField", "Menu", "MenuItem"]);

/** Controls with no width of their own in SwiftUI, which take what they are offered (docs/parity.md). */
const FILLING = new Set<Node["type"]>(["TextField", "Slider", "ProgressBar"]);

/** The axes along and across a stack's `direction`; a List and a Pressable lay out as a column. */
const axes = (direction: string | undefined) => (direction === "row" ? ["width", "height"] : ["height", "width"]) as [string, string];

/** Whether `el` fills `axis` (its `data-fills`). */
const fillsAxis = (el: HTMLElement, axis: string) => el.dataset.fills?.includes(axis) ?? false;

/**
 * What a node fills when offered more than it needs, as SwiftUI lays it out, as `width`, `height` or both: a text
 * field, slider or progress bar its width; any node what its children fill; a stack, list or pressable (laid out as
 * a default stack) with a growing child, or spreading its children `between`, its length along it, and with a divider
 * or under `align: stretch` its breadth across it. A set size doesn't. Its children are drawn first, so theirs are set.
 */
function fills(el: HTMLElement, node: Node): string | undefined {
  const { width, height, direction, justify, align } = node.props as PlainProps & Partial<StackProps>;
  const filling = new Set<string>();
  if (FILLING.has(node.type)) filling.add("width");
  for (const child of Array.from(el.children) as HTMLElement[]) {
    for (const axis of ["width", "height"]) if (fillsAxis(child, axis)) filling.add(axis);
  }
  const children = node.children ?? [];
  if (node.type !== "Overlay") {
    const [along, across] = axes(direction);
    const grows = children.some((child) => child.type === "Spacer" || ((child.props as PlainProps).grow ?? 0) > 0);
    if (grows || (justify === "between" && children.length > 1)) filling.add(along);
    // A divider runs along its stack and fills it across (shortcut: not in an Overlay, which draws it as in a column).
    if (align === "stretch" || children.some((child) => child.type === "Divider")) filling.add(across);
  }
  const free = [width === undefined && filling.has("width") && "width", height === undefined && filling.has("height") && "height"];
  return free.filter(Boolean).join(" ") || undefined;
}

/**
 * Each filling child of a flex box laid out along `direction` takes the box's whole length as its own size along it,
 * unless it grows, and stretches across it, as SwiftUI offers it the box's size (docs/parity.md); a Spacer keeps its
 * own basis.
 */
function fillChildren(el: HTMLElement, node: Node) {
  const [along, across] = axes((node.props as Partial<StackProps>).direction);
  (node.children ?? []).forEach((child, i) => {
    const item = el.children[i] as HTMLElement;
    if (child.type === "Spacer") return;
    item.style.flexBasis = fillsAxis(item, along) && !((child.props as PlainProps).grow ?? 0) ? "100%" : "";
    item.style.alignSelf = fillsAxis(item, across) || child.type === "Divider" ? "stretch" : "";
  });
}

/** The role each element was created with, given back when a plugin drops its own. */
const ownRoles = new WeakMap<Element, string | null>();

/** Props every component shares: layout and accessibility. `accessibilityHidden` wins over the role, state and value. */
export function common(el: HTMLElement, node: Node) {
  applyLayout(el, node.props);
  attribute(el, "data-fills", fills(el, node));
  const { accessibilityLabel, accessibilityHidden, accessibilityRole, accessibilityState, accessibilityValue } =
    node.props as PlainProps & {
      accessibilityLabel?: string;
    };
  attribute(el, "aria-label", accessibilityLabel);
  if (!ownRoles.has(el)) ownRoles.set(el, el.getAttribute("role"));
  const role = accessibilityHidden ? undefined : accessibilityRole;
  const state = (!accessibilityHidden && accessibilityState) || {};
  attribute(el, "role", role ? ARIA_ROLES[role] : (ownRoles.get(el) ?? undefined));
  attribute(el, "aria-selected", state.selected?.toString());
  attribute(el, "aria-checked", role === "checkbox" || role === "radio" ? state.checked?.toString() : undefined);
  if (!CONTROLS.has(node.type)) attribute(el, "aria-disabled", state.disabled ? "true" : undefined);
  attribute(el, "aria-valuetext", accessibilityHidden ? undefined : accessibilityValue);
  // The host-drawn animation a Stack or an Icon asks for (§10.5); the stylesheet draws it.
  const { animation } = node.props as { animation?: string };
  attribute(el, "data-animation", animation === "none" ? undefined : animation);
}
