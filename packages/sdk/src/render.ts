import type { Child, ComponentType, Element } from "./element.ts";
import type { HandlerId, Node } from "./protocol.ts";

/** Gives each event handler function the id the tree carries in its place (§10.3). */
export type HandlerIds = (handler: unknown) => HandlerId;

type Leaf = Element | string | number;

/** Render what a slot's component returned into the slot's §10.1 tree: one root node, or null for an empty slot. */
export function renderSlot(child: Child, ids: HandlerIds): Node | null {
  const nodes = toNodes(child, "slot", ids);
  if (nodes.length > 1) throw new Error(`A slot renders one root element, but got ${nodes.length}. Wrap them in a <Stack>.`);
  return nodes[0] ?? null;
}

function flatten(child: Child): Leaf[] {
  if (child === null || child === undefined || typeof child === "boolean") return [];
  return Array.isArray(child) ? child.flatMap(flatten) : [child as Leaf];
}

function toNodes(child: Child, parent: string, ids: HandlerIds): Node[] {
  return flatten(child).flatMap((leaf) => {
    if (typeof leaf !== "object") {
      throw new Error(`The text ${JSON.stringify(leaf)} in <${parent}> must be inside <Text>, e.g. <Text>${leaf}</Text>.`);
    }
    if (typeof leaf.type === "string") return [hostNode(leaf.type, leaf, ids)];
    const render = leaf.type as (props: unknown) => Child;
    return toNodes(render(leaf.props), render.name || "component", ids);
  });
}

function hostNode(type: ComponentType, element: Element, ids: HandlerIds): Node {
  const { children, ...rest } = element.props;
  const props: Record<string, unknown> = {};
  const handlers: Record<string, HandlerId> = {};
  for (const [name, value] of Object.entries(rest)) {
    if (typeof value === "function") handlers[name] = ids(value);
    else if (value !== undefined) props[name] = value;
  }
  const kids = type === "Text" ? textChild(children as Child, props) : toNodes(children as Child, type, ids);
  return {
    type,
    props,
    ...(element.key !== undefined && { key: element.key }),
    ...(Object.keys(handlers).length > 0 && { handlers }),
    ...(kids.length > 0 && { children: kids }),
  } as Node;
}

/** Text's string children become its `value`; it has no child nodes. */
function textChild(children: Child, props: Record<string, unknown>): Node[] {
  const leaves = flatten(children);
  for (const leaf of leaves) {
    if (typeof leaf === "number") throw new Error(`<Text> got the number ${leaf} as a child. Write {String(${leaf})}, or format it first.`);
    if (typeof leaf === "object") {
      const name = typeof leaf.type === "string" ? leaf.type : leaf.type.name;
      throw new Error(`<Text> takes only text, but got <${name}>. Put them side by side in a <Stack>.`);
    }
  }
  if (leaves.length > 0) {
    if ("value" in props) throw new Error("<Text> takes its text as value or as children, not both.");
    props.value = leaves.join("");
  }
  return [];
}
