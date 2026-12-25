import { type Child, type ComponentType, type Element, type FunctionComponent, jsx } from "./element.ts";
import type { HandlerId, Node } from "./protocol.ts";

/** Gives each event handler function the id the tree carries in its place (§10.3). */
export type HandlerIds = (handler: unknown) => HandlerId;

/** What a root's components share: the effects to run after this render, and a way to ask for another render. */
export interface Updates {
  readonly effects: (() => void)[];
  /** Marks the root dirty; outside a render it also asks for a render. */
  update(): void;
}

/** One mounted element: its hook state, and its children by identity (key, else position). */
export interface Instance {
  readonly type: Element["type"];
  readonly root: Updates;
  readonly hooks: { kind: string; value: unknown }[];
  /** Effects this render queued; they run after its children's. */
  readonly pending: (() => void)[];
  /** Run on unmount, e.g. effect cleanups. */
  readonly disposers: (() => void)[];
  children: Map<string, Instance>;
  mounted: boolean;
  rendered: boolean;
}

type Leaf = Element | string | number;

/** The component being rendered, and how many hooks it has called so far. */
let current: { instance: Instance; cursor: number } | undefined;

const nameOf = (type: Element["type"]) => (typeof type === "string" ? type : type.name);
const subject = (instance: Instance) => nameOf(instance.type) || "A component";
const NESTED_UPDATE_LIMIT = 50;

/** The components an error thrown while rendering has passed through so far, innermost first. */
const paths = new WeakMap<Error, string[]>();
/** Errors whose message already names their path, so one thrown again isn't named twice. */
const named = new WeakSet<Error>();

/** Notes that `error` passed through a render of `type` on its way out. */
function passed(error: unknown, type: Element["type"]): void {
  if (!(error instanceof Error)) return;
  paths.set(error, [...(paths.get(error) ?? []), `<${nameOf(type) || "Anonymous"}>`]);
}

/** Ends `error`'s message with the component path it was thrown in and the slot, for the error overlay (§16). */
function name(error: unknown, slot: string | undefined): void {
  if (!(error instanceof Error)) return;
  const path = paths.get(error);
  if (path === undefined || named.has(error) || Object.isFrozen(error)) return;
  named.add(error);
  error.message += ` (in ${[path.join(" < "), slot].filter(Boolean).join(", ")})`;
}

/** The state of hook `kind` at the next position of the component being rendered, created on first render (the base of every hook). */
export function hookSlot<T>(kind: string, create: (instance: Instance) => T): T {
  if (current === undefined) throw new Error(`${kind} can only be called inside a component while it renders.`);
  const { instance } = current;
  const position = current.cursor++;
  const hook = instance.hooks[position];
  if (hook === undefined) {
    if (instance.rendered) throw new Error(`${subject(instance)} called more hooks than in its last render. ${HOOK_RULE}`);
    const value = create(instance);
    instance.hooks.push({ kind, value });
    return value;
  }
  if (hook.kind !== kind)
    throw new Error(`${subject(instance)} called ${kind} where it called ${hook.kind} in its last render. ${HOOK_RULE}`);
  return hook.value as T;
}

const HOOK_RULE = "Call hooks in the same order every render, never inside a condition or loop.";

/** Each context's `Provider`, and the values open above the component being rendered: its default first, the nearest last. */
export const providing = new WeakMap<FunctionComponent<never>, unknown[]>();

/** Renders one slot's component into its §10.1 tree, keeping hook state between renders (§11.8). */
export class Root {
  readonly #component: FunctionComponent<never>;
  readonly #ids: HandlerIds;
  readonly #instance: Instance;
  readonly #slot: string | undefined;
  #dirty = false;
  #rendering = false;

  /**
   * `onUpdate` is called when state changes outside a render, e.g. in an event handler, so the owner can schedule one.
   * An error a component throws while rendering ends with its component path and `slot` (§16).
   */
  constructor(component: FunctionComponent<never>, ids: HandlerIds, onUpdate: () => void = () => {}, slot?: string) {
    this.#component = component;
    this.#ids = ids;
    this.#slot = slot;
    const updates: Updates = {
      effects: [],
      update: () => {
        if (current !== undefined) {
          throw new Error(`${subject(current.instance)} set state while it rendered. Set state in an event handler or an effect instead.`);
        }
        this.#dirty = true;
        if (!this.#rendering) onUpdate();
      },
    };
    this.#instance = mount(component, updates);
  }

  /** The slot's tree now: one root node, or null for an empty slot. Runs effects, and re-renders while they set state. */
  render(): Node | null {
    const { effects } = this.#instance.root;
    this.#rendering = true;
    try {
      for (let updates = 0; ; updates++) {
        this.#dirty = false;
        effects.length = 0;
        const nodes = renderElement(this.#instance, jsx(this.#component, {}), this.#ids);
        if (nodes.length > 1) throw new Error(`A slot renders one root element, but got ${nodes.length}. Wrap them in a <Stack>.`);
        for (const effect of effects) effect();
        if (!this.#dirty) return nodes[0] ?? null;
        if (updates === NESTED_UPDATE_LIMIT) {
          throw new Error(
            `${subject(this.#instance)} updated its state more than ${NESTED_UPDATE_LIMIT} times in a row. An effect that sets state needs deps that stop changing.`,
          );
        }
      }
    } catch (error) {
      name(error, this.#slot);
      throw error;
    } finally {
      this.#rendering = false;
    }
  }

  /** Unmounts every component in the slot, running effect cleanups. */
  unmount(): void {
    unmount(this.#instance);
  }
}

const mount = (type: Element["type"], root: Updates): Instance => ({
  type,
  root,
  hooks: [],
  pending: [],
  disposers: [],
  children: new Map(),
  mounted: true,
  rendered: false,
});

function unmount(instance: Instance): void {
  instance.mounted = false;
  for (const dispose of instance.disposers) dispose();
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
  const nodes: Node[] = [];
  // A loop, not flatMap: each level of the tree costs stack, and the sandbox's holds about 500 frames (§13.2).
  try {
    for (const [at, leaf] of flatten(child)) {
      if (typeof leaf !== "object") {
        throw new Error(`The text ${JSON.stringify(leaf)} in <${where}> must be inside <Text>, e.g. <Text>${leaf}</Text>.`);
      }
      let id = leaf.key === undefined ? `#${at}` : `.${leaf.key}`;
      if (next.has(id)) id = `#${at}`; // a duplicate key (which the core reports, §10.2) falls back to the position
      const old = parent.children.get(id);
      const instance = old?.type === leaf.type ? old : mount(leaf.type, parent.root);
      next.set(id, instance);
      nodes.push(...renderElement(instance, leaf, ids));
    }
  } catch (error) {
    // The old children stay; the ones mounted for this failed pass would be out of reach of unmount, leaking their subscriptions.
    for (const [id, instance] of next) if (parent.children.get(id) !== instance) unmount(instance);
    throw error;
  }
  for (const [id, old] of parent.children) if (next.get(id) !== old) unmount(old);
  parent.children = next;
  return nodes;
}

function renderElement(instance: Instance, element: Element, ids: HandlerIds): Node[] {
  if (typeof element.type === "string") return [hostNode(instance, element.type, element, ids)];
  const render = element.type as (props: unknown) => Child;
  current = { instance, cursor: 0 };
  instance.pending.length = 0; // effects a failed render queued; this render queues them again
  let output: Child;
  try {
    output = render(element.props);
    if (instance.rendered && current.cursor < instance.hooks.length) {
      throw new Error(`${subject(instance)} called fewer hooks than in its last render. ${HOOK_RULE}`);
    }
  } catch (error) {
    passed(error, element.type);
    throw error;
  } finally {
    current = undefined; // components never render inside one another: children render after their parent returns
  }
  instance.rendered = true;
  const values = providing.get(element.type);
  values?.push(element.props.value);
  let nodes: Node[];
  try {
    nodes = reconcile(instance, output, render.name || "component", ids);
  } catch (error) {
    // Rendering a child failed: this component is the next one out on the path.
    passed(error, element.type);
    throw error;
  } finally {
    values?.pop();
  }
  instance.root.effects.push(...instance.pending.splice(0));
  return nodes;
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
    if (typeof leaf === "number")
      throw new Error(`<Text> got the number ${leaf} as a child. Write {String(${leaf})}, or use format={format.number(${leaf})}.`);
    if (typeof leaf === "object") {
      throw new Error(`<Text> takes only text, but got <${nameOf(leaf.type)}>. Put them side by side in a <Stack>.`);
    }
  }
  if (leaves.length > 0) {
    if ("value" in props || "format" in props) throw new Error("<Text> takes its text as value, children or format: only one.");
    props.value = leaves.join("");
  }
  return [];
}
