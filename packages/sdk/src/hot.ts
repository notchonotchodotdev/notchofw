// Hot reload's component state (spec §16, ADR 0029): before the old copy unloads, each mounted component's hooks are
// saved by its path in the tree and its signature; the next copy restores them where both still match.
import type { Element } from "./element.ts";
import type { Instance, Root } from "./reconciler.ts";

/** The key the state travels under, beside the keyed stores, from one copy's `onUnload` to the next one's load info. */
export const HOT_STATE = "$notcho.hot";
/** Where a development build's `$RefreshSig$` (React Fast Refresh, `bun build --react-fast-refresh`) leaves a component's signature. */
export const SIGNATURE = "__notchoSignature";
/** The global a development build's banner sets, so only a hot-reloaded build saves component state at unload. */
export const HOT_BUILD = "__notchoHot";

/**
 * What a development build puts before the bundle (`bun build --react-fast-refresh --banner`): the `$RefreshSig$` and
 * `$RefreshReg$` that Bun's Fast Refresh transform calls, which leave each component's signature on it for hot reload,
 * and the `HOT_BUILD` flag.
 */
export const REFRESH_BANNER = `globalThis.${HOT_BUILD} = true; var $RefreshReg$ = function () {}, $RefreshSig$ = function () { return function (type, key, forceReset, getCustomHooks) { if (typeof type === "function") type.${SIGNATURE} = { key: key, forceReset: forceReset === true, getCustomHooks: getCustomHooks }; return type; }; };`;

/** What the build's `$RefreshSig$` records: a hash of the component's hook calls, and the custom hooks it calls. */
interface Refresh {
  key: string;
  forceReset: boolean;
  getCustomHooks?: (() => unknown[]) | undefined;
}

/** One saved hook: its kind, and its value when it is one hot reload keeps and JSON can hold (`undefined` as a flag). */
type SavedHook = { kind: string; value?: unknown; undefined?: true };
/** A component's saved state: its signature then, and its hooks in call order. */
export interface Saved {
  signature: string | null;
  hooks: SavedHook[];
}
/** What `onUnload` hands the next copy under `HOT_STATE`. */
interface HotState {
  v: 1;
  components: Record<string, Saved>;
}

/** The hooks whose state hot reload keeps, and how to read it from each one's slot. */
const KEPT: Record<string, (slot: Record<string, unknown>) => unknown> = {
  useState: (slot) => slot.value,
  useReducer: (slot) => slot.value,
  useRef: (slot) => slot.current,
};

/** Deeper than any real chain of custom hooks; a deeper one is treated as unreadable. */
const MAX_HOOK_DEPTH = 32;

/**
 * A component's signature: the build's key plus its custom hooks' signatures, `""` without one (a production build, a
 * built-in component), or `null`, which never matches, when the build forces a reset or a custom hook can't be read.
 */
export function signatureOf(type: unknown, depth = 0): string | null {
  const refresh = typeof type === "function" ? ((type as unknown as Record<string, unknown>)[SIGNATURE] as Refresh | undefined) : undefined;
  if (refresh === undefined) return "";
  if (refresh.forceReset || depth === MAX_HOOK_DEPTH) return null;
  let hooks: unknown[];
  try {
    hooks = refresh.getCustomHooks?.() ?? [];
  } catch {
    return null;
  }
  const nested = hooks.map((hook) => signatureOf(hook, depth + 1));
  return nested.includes(null) ? null : [refresh.key, ...nested].join("|");
}

/** Whether `value` survives JSON unchanged: `null`, booleans, finite numbers, strings, and arrays and plain objects of them. */
function isPlain(value: unknown, seen: Set<object>): boolean {
  if (value === null || typeof value === "string" || typeof value === "boolean") return true;
  if (typeof value === "number") return Number.isFinite(value);
  if (typeof value !== "object" || seen.has(value)) return false;
  seen.add(value);
  const prototype = Object.getPrototypeOf(value);
  const plain = Array.isArray(value)
    ? Object.keys(value).length === value.length && value.every((item) => isPlain(item, seen))
    : (prototype === Object.prototype || prototype === null) && Object.values(value).every((item) => isPlain(item, seen));
  seen.delete(value);
  return plain;
}

/** A component's hooks as saved: the kept ones' values, a value JSON can't hold left out with a notice. */
function save(instance: Instance): SavedHook[] {
  return instance.hooks.map(({ kind, value: slot }, at) => {
    const read = KEPT[kind];
    if (read === undefined) return { kind };
    const value = read(slot as Record<string, unknown>);
    if (value === undefined) return { kind, undefined: true };
    if (isPlain(value, new Set())) return { kind, value };
    console.warn(
      `Hot reload: <${(instance.type as { name: string }).name || "Anonymous"}>'s ${kind} (hook ${at + 1}) holds a value JSON can't (a function, a class instance, a Map, a BigInt, a cycle…), so it starts from its initial value.`,
    );
    return { kind };
  });
}

/** The state of every mounted component with hooks in `roots`, or undefined when there is none or this isn't a hot build. */
export function snapshot(roots: Iterable<Root>): HotState | undefined {
  if ((globalThis as Record<string, unknown>)[HOT_BUILD] !== true) return undefined;
  const components: Record<string, Saved> = {};
  for (const root of roots) {
    for (const instance of root.instances()) {
      if (instance.hooks.some(({ kind }) => kind in KEPT))
        components[instance.path] = { signature: signatureOf(instance.type), hooks: save(instance) };
    }
  }
  return Object.keys(components).length === 0 ? undefined : { v: 1, components };
}

/** The saved components by path from what the last copy handed over, or undefined when it isn't this format. */
export function restoring(state: unknown): Map<string, Saved> | undefined {
  const { v, components } = (typeof state === "object" && state !== null ? state : {}) as Partial<HotState>;
  if (v !== 1 || typeof components !== "object" || components === null || Array.isArray(components)) return undefined;
  return new Map(Object.entries(components));
}

/** Whether `saved` still fits a component of `type`: the same signature, unless it can't be compared. */
export const fits = (saved: Saved, type: Element["type"]) => saved.signature !== null && saved.signature === signatureOf(type);

/** The value a hook of `kind` at `position` starts from, when `instance` was restored with one there. */
export function restoredHook(instance: Instance, position: number, kind: string): { value: unknown } | undefined {
  const saved = instance.seed?.[position];
  if (saved?.kind !== kind) return undefined;
  if (saved.undefined === true) return { value: undefined };
  return "value" in saved ? { value: saved.value } : undefined;
}
