import type { HandlerId, Node, NotchState, RenderFrame, Slot, UiEvent, UiValue, VisiblePlugins } from "./protocol.ts";

/** A plugin's current trees: what its frames add up to (§10.1). */
export interface View {
  plugin: string;
  revision: number;
  slots: RenderFrame["slots"];
}

/** A node a query found, with where it is. */
export interface Element {
  plugin: string;
  slot: Slot;
  /** The revision of the frame it was found in, which its events refer back to (§10.3). */
  revision: number;
  node: Node;
  /** Like `expanded > Stack[0] > Button[2]` (§10.2). */
  path: string;
}

/** Each plugin's current trees, in the order plugins first rendered: a slot left out is kept, `null` empties it. */
export function latest(frames: readonly RenderFrame[]): View[] {
  const views = new Map<string, View>();
  for (const { plugin, revision, slots } of frames) {
    const before = views.get(plugin)?.slots;
    views.set(plugin, { plugin, revision, slots: { ...before, ...slots } });
  }
  return [...views.values()];
}

const props = (node: Node) => node.props as Record<string, unknown>;

/** The text a node shows: a `Text`'s value or a `Button`'s label. */
export function textOf(node: Node): unknown {
  return node.type === "Text" ? props(node).value : node.type === "Button" ? props(node).label : undefined;
}

/** What assistive tech calls a node: its accessibility label, else a control's label or placeholder. */
function labelOf(node: Node): unknown {
  const { accessibilityLabel, label, placeholder } = props(node);
  return accessibilityLabel ?? label ?? placeholder;
}

/** The root element of each slot that has a tree. */
export function roots(views: readonly View[]): Element[] {
  return views.flatMap(({ plugin, revision, slots }) =>
    (Object.entries(slots) as [Slot, Node | null][]).flatMap(([slot, node]) =>
      node ? [{ plugin, slot, revision, node, path: `${slot} > ${node.type}[0]` }] : [],
    ),
  );
}

const children = (element: Element): Element[] =>
  (element.node.children ?? []).map((node, i) => ({ ...element, node, path: `${element.path} > ${node.type}[${i}]` }));

/** Each element and everything under it, depth first. */
export function within(elements: readonly Element[]): Element[] {
  return elements.flatMap((element) => [element, ...within(children(element))]);
}

/** Like `within`, without `accessibilityHidden` subtrees: what VoiceOver sees (§19). */
const voiced = (elements: readonly Element[]): Element[] =>
  elements.filter(({ node }) => !props(node).accessibilityHidden).flatMap((element) => [element, ...voiced(children(element))]);

const elements = (views: readonly View[]) => within(roots(views));

const matches = (value: unknown, wanted: string | RegExp) =>
  typeof value === "string" && (typeof wanted === "string" ? value === wanted : wanted.test(value));

export const byText = (views: readonly View[], text: string | RegExp) => elements(views).filter((e) => matches(textOf(e.node), text));

export const byLabel = (views: readonly View[], label: string | RegExp) => elements(views).filter((e) => matches(labelOf(e.node), label));

/** The one element found; otherwise an error that lists what is there, or every match. */
export function single(found: Element[], what: string, views: readonly View[]): Element {
  const [first, ...more] = found;
  if (first && more.length === 0) return first;
  if (first) {
    const paths = found.map((e) => `${e.path} (${e.plugin})`).join(", ");
    throw new Error(`${found.length} elements with ${what}: ${paths}. Narrow the query.`);
  }
  const texts = elements(views).flatMap((e) => {
    const text = textOf(e.node);
    return typeof text === "string" ? [`"${text}" (${e.plugin}, ${e.slot})`] : [];
  });
  const there = texts.length === 0 ? "Nothing with text is rendered." : `Text rendered: ${texts.join(", ")}.`;
  throw new Error(`No element with ${what}. ${there}`);
}

/** The slots shown in each state (§9.5). */
const VISIBLE: Record<NotchState["type"], readonly Slot[]> = {
  hidden: [],
  idle: ["compactLeading", "compactTrailing"],
  peek: ["compactLeading", "compactTrailing"],
  expanding: ["expanded"],
  expanded: ["expanded"],
  collapsing: ["expanded"],
};

export const describe = (node: Node) => {
  const name = textOf(node) ?? labelOf(node);
  return typeof name === "string" ? `${node.type} "${name}"` : node.type;
};

/** What the notch shows: its state, and whose compact slots and page (§9.5), from its last state frame. */
export interface Shown {
  state: NotchState["type"];
  visible: VisiblePlugins;
}

/** The event that fires `handler` on `element`; refuses an element the notch isn't showing, that lacks the handler or is disabled. */
export function uiEvent(element: Element, handler: string, value: UiValue, { state, visible }: Shown): UiEvent {
  const where = `${describe(element.node)} is in`;
  if (!VISIBLE[state].includes(element.slot)) {
    const hint = element.slot === "expanded" ? "Call expand() first." : "Call collapse() first.";
    throw new Error(`${where} the ${element.slot} slot, which is not visible while the notch is ${state}. ${hint}`);
  }
  const page = element.slot === "expanded";
  const owner = page ? visible.page : visible.compact;
  if (owner !== element.plugin) {
    const shows = !page
      ? `the notch shows ${owner ?? "no plugin"}'s compact slots`
      : owner === null
        ? "no page is open"
        : `the open page is ${owner}'s`;
    throw new Error(`${where} ${element.plugin}'s ${element.slot} slot, but ${shows}.`);
  }
  const id: HandlerId | undefined = element.node.handlers?.[handler];
  if (id === undefined) throw new Error(`${describe(element.node)} has no ${handler} handler, so it is disabled.`);
  if (props(element.node).disabled === true) throw new Error(`${describe(element.node)} is disabled.`);
  return { revision: element.revision, handler: id, value };
}

/** Controls that need a name for VoiceOver: their own label, a placeholder, an `accessibilityLabel`, or a `Pressable`'s text inside. */
const NAMED = new Set(["Button", "Toggle", "Slider", "TextField", "Pressable", "Menu"]);

/** Whether VoiceOver has a name to read for a node (§19): its label, its text, or one under it, outside a hidden subtree. */
const readable = (node: Node): boolean =>
  !props(node).accessibilityHidden &&
  (Boolean(labelOf(node)) || node.type === "Text" || node.type === "DateText" || (node.children ?? []).some(readable));

/** A warning for each control in the trees with no name VoiceOver can read, unless it or an ancestor is hidden from it (§19). */
export function accessibilityWarnings(views: readonly View[]): string[] {
  return (
    voiced(roots(views))
      // A Menu's items aren't its name: only its own label is.
      .filter(({ node }) => NAMED.has(node.type) && !(node.type === "Menu" ? labelOf(node) : readable(node)))
      .map((e) => `${e.path} (${e.plugin}): a ${e.node.type} with no label needs an accessibilityLabel for VoiceOver to read.`)
  );
}
