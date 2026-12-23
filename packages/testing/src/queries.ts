import type { HandlerId, Node, NotchState, RenderFrame, Slot, UiEvent, UiValue } from "./protocol.ts";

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
function textOf(node: Node): unknown {
  return node.type === "Text" ? props(node).value : node.type === "Button" ? props(node).label : undefined;
}

/** What assistive tech calls a node: its accessibility label, else a control's label or placeholder. */
function labelOf(node: Node): unknown {
  const { accessibilityLabel, label, placeholder } = props(node);
  return accessibilityLabel ?? label ?? placeholder;
}

function elements(views: readonly View[]): Element[] {
  const found: Element[] = [];
  const walk = (view: View, slot: Slot, node: Node, path: string) => {
    found.push({ plugin: view.plugin, slot, revision: view.revision, node, path });
    node.children?.forEach((child, i) => void walk(view, slot, child, `${path} > ${child.type}[${i}]`));
  };
  for (const view of views)
    for (const [slot, root] of Object.entries(view.slots) as [Slot, Node | null][])
      if (root) walk(view, slot, root, `${slot} > ${root.type}[0]`);
  return found;
}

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

const describe = (node: Node) => {
  const name = textOf(node) ?? labelOf(node);
  return typeof name === "string" ? `${node.type} "${name}"` : node.type;
};

/** The event that fires `handler` on `element`; refuses an element that isn't visible in `state`, or lacks the handler. */
export function uiEvent(element: Element, handler: string, value: UiValue, state: NotchState["type"]): UiEvent {
  if (!VISIBLE[state].includes(element.slot)) {
    const hint = element.slot === "expanded" ? "Call expand() first." : "Call collapse() first.";
    throw new Error(`${describe(element.node)} is in the ${element.slot} slot, which is not visible while the notch is ${state}. ${hint}`);
  }
  const id: HandlerId | undefined = element.node.handlers?.[handler];
  if (id === undefined) throw new Error(`${describe(element.node)} has no ${handler} handler, so it is disabled.`);
  return { revision: element.revision, handler: id, value };
}
