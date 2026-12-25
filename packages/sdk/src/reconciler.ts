import { type Child, type ComponentType, type Element, type FunctionComponent, jsx } from "./element.ts";
import { fits, restoredHook, type Saved, SIGNATURE } from "./hot.ts";
import type { HandlerId, Node } from "./protocol.ts";

/** Gives each event handler function the id the tree carries in its place (§10.3). */
export type HandlerIds = (handler: unknown) => HandlerId;

/** What a root's components share: the effects to run after this render, and a way to ask for another render. */
export interface Updates {
  readonly effects: (() => void)[];
  /** Marks the root dirty; outside a render it also asks for a render. */
  update(): void;
  /** What a hot reload restores, by component path, until the root's first render ends (§16). */
  seeds: Map<string, Saved> | undefined;
}

/** One mounted element: its hook state, and its children by identity (key, else position). */
export interface Instance {
  readonly type: Element["type"];
  readonly root: Updates;
  readonly parent: Instance | undefined;
  /** Where it is in its slot: the slot, then each ancestor's position (key, else index) and name. */
  readonly path: string;
  /** The hooks a hot reload restores it with. */
  readonly seed?: Saved["hooks"] | undefined;
  /** A hot reload found it changed, so it and its descendants start afresh. */
  readonly reset: boolean;
  readonly hooks: { kind: string; value: unknown }[];
  /** Effects this render queued; they run after its children's. */
  readonly pending: (() => void)[];
  /** Run on unmount, e.g. effect cleanups. */
  readonly disposers: (() => void)[];
  children: Map<string, Instance>;
  mounted: boolean;
  rendered: boolean;
  /** What it last rendered: the element, a component's output and the nodes, kept for a render to reuse (`memo`). */
  last?: { element: Element; output: Child; nodes: Node[] };
  /** Its own state changed since it last rendered. */
  dirty: boolean;
  /** A descendant's state changed since it last rendered. */
  dirtyBelow: boolean;
  /** A host node's handlers, given their ids again when its node is kept. */
  handlers: unknown[];
}

/** Marks `instance` as needing a render for its own state, and its ancestors as holding one. */
export function markDirty(instance: Instance): void {
  instance.dirty = true;
  for (let above = instance.parent; above !== undefined && !above.dirtyBelow; above = above.parent) above.dirtyBelow = true;
}

/** How each `memo` component compares its props. */
const memos = new WeakMap<FunctionComponent<never>, (before: never, after: never) => boolean>();

/** Whether `a` and `b` have the same keys with the same values (`Object.is`). */
const shallowEqual = (a: Readonly<Record<string, unknown>>, b: Readonly<Record<string, unknown>>) => {
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length && keys.every((key) => Object.hasOwn(b, key) && Object.is(a[key], b[key]));
};

/**
 * `component`, rendered again only when its props change (`areEqual`, by default each prop by `Object.is`), its own
 * state changes or a context value above it changes; otherwise it keeps its last nodes (§11.8). Its children render
 * again only if their own state changed.
 */
export function memo<P extends object>(component: (props: P) => Child, areEqual?: (before: P, after: P) => boolean): (props: P) => Child {
  const memoized = (props: P) => component(props);
  Object.defineProperty(memoized, "name", { value: component.name });
  // Hot reload compares the component's own signature, which the build may give it after this runs (ADR 0029).
  let signed: unknown;
  Object.defineProperty(memoized, SIGNATURE, {
    get: () => signed ?? (component as unknown as Record<string, unknown>)[SIGNATURE],
    set: (value) => {
      signed = value;
    },
  });
  memos.set(memoized as FunctionComponent<never>, (areEqual ?? shallowEqual) as (before: never, after: never) => boolean);
  return memoized;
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

/**
 * The state of hook `kind` at the next position of the component being rendered, created on first render (the base of
 * every hook), from the value a hot reload restored there, if any.
 */
export function hookSlot<T>(kind: string, create: (instance: Instance, restored?: { value: unknown }) => T): T {
  if (current === undefined) throw new Error(`${kind} can only be called inside a component while it renders.`);
  const { instance } = current;
  const position = current.cursor++;
  const hook = instance.hooks[position];
  if (hook === undefined) {
    if (instance.rendered) throw new Error(`${subject(instance)} called more hooks than in its last render. ${HOOK_RULE}`);
    const value = create(instance, restoredHook(instance, position, kind));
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
  readonly #updates: Updates;
  #dirty = false;
  #forced = false;
  #rendering = false;

  /**
   * `onUpdate` is called when state changes outside a render, e.g. in an event handler, so the owner can schedule one.
   * An error a component throws while rendering ends with its component path and `slot` (§16). `seeds` is what a hot
   * reload restores in its first render.
   */
  constructor(
    component: FunctionComponent<never>,
    ids: HandlerIds,
    onUpdate: () => void = () => {},
    slot?: string,
    seeds?: Map<string, Saved>,
  ) {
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
      seeds,
    };
    this.#updates = updates;
    this.#instance = mount(component, updates, `${slot ?? ""}/${nameOf(component) || "Anonymous"}`);
  }

  /** Every element mounted in the slot, parents before their children. */
  instances(): Instance[] {
    const all: Instance[] = [];
    // A loop, not recursion, as in reconcile.
    for (const pending = [this.#instance]; pending.length > 0; ) {
      const instance = pending.shift() as Instance;
      all.push(instance);
      pending.unshift(...instance.children.values());
    }
    return all;
  }

  /** The slot's tree now: one root node, or null for an empty slot. Runs effects, and re-renders while they set state. */
  render(): Node | null {
    const { effects } = this.#instance.root;
    this.#rendering = true;
    try {
      for (let updates = 0; ; updates++) {
        this.#dirty = false;
        effects.length = 0;
        const mode = this.#forced ? "force" : "render";
        this.#forced = false;
        const nodes = renderElement(this.#instance, jsx(this.#component, {}), this.#ids, mode);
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
      // A component mounted later is new, not the one the last copy had there.
      this.#updates.seeds = undefined;
    }
  }

  /** Makes the next render skip no component, `memo` ones included: for what every component reads, such as the languages. */
  invalidate(): void {
    this.#forced = true;
  }

  /** Unmounts every component in the slot, running effect cleanups. */
  unmount(): void {
    unmount(this.#instance);
  }
}

/** A new instance at `path`, restored from what a hot reload saved there if it still fits and `parent` wasn't reset. */
function mount(type: Element["type"], root: Updates, path: string, parent?: Instance): Instance {
  const saved = root.seeds?.get(path);
  const restore = saved !== undefined && parent?.reset !== true && fits(saved, type);
  return {
    type,
    root,
    parent,
    path,
    seed: restore ? saved.hooks : undefined,
    reset: parent?.reset === true || (saved !== undefined && !restore),
    hooks: [],
    pending: [],
    disposers: [],
    children: new Map(),
    mounted: true,
    rendered: false,
    dirty: false,
    dirtyBelow: false,
    handlers: [],
  };
}

/** Gives the handlers of `instance`'s kept subtree their ids again, so the slot's tree still holds them (§11.8). */
function keep(instance: Instance, ids: HandlerIds): void {
  for (const handler of instance.handlers) ids(handler);
  for (const child of instance.children.values()) keep(child, ids);
}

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
function reconcile(parent: Instance, child: Child, where: string, ids: HandlerIds, mode: Mode): Node[] {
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
      const instance =
        old?.type === leaf.type ? old : mount(leaf.type, parent.root, `${parent.path}/${nameOf(leaf.type) || "Anonymous"}${id}`, parent);
      next.set(id, instance);
      nodes.push(...renderElement(instance, leaf, ids, mode));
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

/**
 * How a render treats elements it rendered before: `render` keeps only a `memo` component whose props are equal;
 * `kept`, under a kept component re-rendering its last output for a descendant's state, also keeps any element that is
 * the same object as last time; `force`, under a context value that changed, keeps none, so each consumer reads it.
 */
type Mode = "render" | "kept" | "force";

/**
 * Renders `element` into `instance`. One kept (see `Mode`) with no state change of its own keeps its nodes, or with a
 * descendant's state changed renders its last output again instead of calling its component.
 */
function renderElement(instance: Instance, element: Element, ids: HandlerIds, mode: Mode): Node[] {
  const { last } = instance;
  const areEqual = memos.get(element.type as FunctionComponent<never>);
  const equal =
    last?.element === element
      ? mode === "kept" || areEqual !== undefined
      : areEqual !== undefined && last !== undefined && areEqual(last.element.props as never, element.props as never);
  const same = equal && mode !== "force" && !instance.dirty && last !== undefined;
  if (same && !instance.dirtyBelow) {
    keep(instance, ids);
    return last.nodes;
  }
  const below: Mode = same ? "kept" : mode === "force" ? "force" : "render";
  let nodes: Node[];
  if (typeof element.type === "string") nodes = [hostNode(instance, element.type, element, ids, below)];
  else {
    const output = same ? last.output : renderComponent(instance, element);
    const values = providing.get(element.type);
    // A provider whose value changed renders everything under it, so each consumer reads the new value.
    const changed = values !== undefined && last !== undefined && !Object.is(last.element.props.value, element.props.value);
    values?.push(element.props.value);
    try {
      nodes = reconcile(instance, output, element.type.name || "component", ids, changed ? "force" : below);
    } catch (error) {
      // Rendering a child failed: this component is the next one out on the path.
      passed(error, element.type);
      throw error;
    } finally {
      values?.pop();
    }
    instance.root.effects.push(...instance.pending.splice(0));
    instance.last = { element, output, nodes };
  }
  instance.dirty = instance.dirtyBelow = false;
  return nodes;
}

/** Calls `element`'s component with its props in `instance`, checking its hooks. */
function renderComponent(instance: Instance, element: Element): Child {
  const render = element.type as (props: unknown) => Child;
  current = { instance, cursor: 0 };
  instance.pending.length = 0; // effects a failed render queued; this render queues them again
  try {
    const output = render(element.props);
    if (instance.rendered && current.cursor < instance.hooks.length) {
      throw new Error(`${subject(instance)} called fewer hooks than in its last render. ${HOOK_RULE}`);
    }
    instance.rendered = true;
    return output;
  } catch (error) {
    passed(error, element.type);
    throw error;
  } finally {
    current = undefined; // components never render inside one another: children render after their parent returns
  }
}

function hostNode(instance: Instance, type: ComponentType, element: Element, ids: HandlerIds, mode: Mode): Node {
  const { children, ...rest } = element.props;
  const props: Record<string, unknown> = {};
  const handlers: Record<string, HandlerId> = {};
  instance.handlers = [];
  for (const [name, value] of Object.entries(rest)) {
    if (typeof value === "function") {
      handlers[name] = ids(value);
      instance.handlers.push(value);
    } else if (value !== undefined) props[name] = value;
  }
  const kids = type === "Text" ? textChild(children as Child, props) : reconcile(instance, children as Child, type, ids, mode);
  const node = {
    type,
    props,
    ...(element.key !== undefined && { key: element.key }),
    ...(Object.keys(handlers).length > 0 && { handlers }),
    ...(kids.length > 0 && { children: kids }),
  } as Node;
  instance.last = { element, output: undefined, nodes: [node] };
  return node;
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
