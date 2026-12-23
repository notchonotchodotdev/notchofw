import { type Child, type ComponentType, type Element, type FunctionComponent, jsx } from "./element.ts";
import type { HandlerId, Node } from "./protocol.ts";

/** Gives each event handler function the id the tree carries in its place (§10.3). */
export type HandlerIds = (handler: unknown) => HandlerId;

/** One mounted element: its hook state, and its children by identity (key, else position). */
export interface Instance {
  readonly type: Element["type"];
  readonly hooks: unknown[];
  children: Map<string, Instance>;
  mounted: boolean;
}

type Leaf = Element | string | number;

let current: { instance: Instance; cursor: number } | undefined;

/** The hook state at the next position of the component being rendered, created on first render (the base of every hook). */
export function hookSlot<T>(create: (instance: Instance) => T): T {
  const frame = current as { instance: Instance; cursor: number };
  const { hooks } = frame.instance;
  if (frame.cursor === hooks.length) hooks.push(create(frame.instance));
  return hooks[frame.cursor++] as T;
}

/** Renders one slot's component into its §10.1 tree, keeping hook state between renders (§11.8). */
export class Root {
  readonly #component: FunctionComponent<never>;
  readonly #ids: HandlerIds;
  #instance: Instance;

  constructor(component: FunctionComponent<never>, ids: HandlerIds) {
    this.#component = component;
    this.#ids = ids;
    this.#instance = mount(component);
  }

  /** The slot's tree now: one root node, or null for an empty slot. */
  render(): Node | null {
    const nodes = renderElement(this.#instance, jsx(this.#component, {}), this.#ids);
    if (nodes.length > 1) throw new Error(`A slot renders one root element, but got ${nodes.length}. Wrap them in a <Stack>.`);
    return nodes[0] ?? null;
  }

  /** Unmounts every component in the slot. */
  unmount(): void {
    unmount(this.#instance);
  }
}

const mount = (type: Element["type"]): Instance => ({ type, hooks: [], children: new Map(), mounted: true });

function unmount(instance: Instance): void {
  instance.mounted = false;
  for (const child of instance.children.values()) unmount(child);
}

/** Flattens children, keeping each one's position (holes included) so unkeyed siblings keep their identity. */
function flatten(child: Child, at = ""): [string, Leaf][] {
  if (child === null || child === undefined || typeof child === "boolean") return [];
  return Array.isArray(child) ? child.flatMap((c: Child, i) => flatten(c, `${at}${i}.`)) : [[at, child as Leaf]];
}

/** Renders `child` as the children of `parent`, matching them to its previous children by key, else position. */
function reconcile(parent: Instance, child: Child, where: string, ids: HandlerIds): Node[] {
  const next = new Map<string, Instance>();
  const nodes = flatten(child).flatMap(([at, leaf]) => {
    if (typeof leaf !== "object") {
      throw new Error(`The text ${JSON.stringify(leaf)} in <${where}> must be inside <Text>, e.g. <Text>${leaf}</Text>.`);
    }
    let id = leaf.key === undefined ? `#${at}` : `.${leaf.key}`;
    if (next.has(id)) id = `#${at}`; // a duplicate key (which the core reports, §10.2) falls back to the position
    const old = parent.children.get(id);
    const instance = old?.type === leaf.type ? old : mount(leaf.type);
    next.set(id, instance);
    return renderElement(instance, leaf, ids);
  });
  for (const [id, old] of parent.children) if (next.get(id) !== old) unmount(old);
  parent.children = next;
  return nodes;
}

function renderElement(instance: Instance, element: Element, ids: HandlerIds): Node[] {
  if (typeof element.type === "string") return [hostNode(instance, element.type, element, ids)];
  const render = element.type as (props: unknown) => Child;
  current = { instance, cursor: 0 };
  let output: Child;
  try {
    output = render(element.props);
  } finally {
    current = undefined; // components never render inside one another: children render after their parent returns
  }
  return reconcile(instance, output, render.name || "component", ids);
}

function hostNode(instance: Instance, type: ComponentType, element: Element, ids: HandlerIds): Node {
  const { children, ...rest } = element.props;
  const props: Record<string, unknown> = {};
  const handlers: Record<string, HandlerId> = {};
  for (const [name, value] of Object.entries(rest)) {
    if (typeof value === "function") handlers[name] = ids(value);
    else if (value !== undefined) props[name] = value;
  }
  const kids = type === "Text" ? textChild(children as Child, props) : reconcile(instance, children as Child, type, ids);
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
  const leaves = flatten(children).map(([, leaf]) => leaf);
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
