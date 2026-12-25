import { createRequire } from "node:module";
import { pathToFileURL } from "node:url";
import type { Child } from "@notcho/sdk";
import type * as Errors from "../../sdk/src/errors.ts";
import type * as HostModule from "../../sdk/src/host.ts";
import type { Node } from "../../sdk/src/protocol.ts";
import type * as Reconciler from "../../sdk/src/reconciler.ts";
import { accessibilityWarnings } from "../../testing/src/queries.ts";

// The SDK copy this package resolves `@notcho/sdk` to, so hooks, the host and the renderer share its state
// (under Stryker the package's sandbox and the SDK it resolves are different folders).
const sdkEntry = pathToFileURL(createRequire(import.meta.url).resolve("@notcho/sdk"));
const sdk = (file: string) => import(new URL(file, sdkEntry).href);
const { Root } = (await sdk("reconciler.ts")) as typeof Reconciler;
export const { bindHost } = (await sdk("host.ts")) as typeof HostModule;
export const { PermissionNotDeclaredError } = (await sdk("errors.ts")) as typeof Errors;

/** Renders `ui` in one slot, as the runtime does, with a way to fire its handlers and count the renders state asks for. */
export function render(ui: () => Child) {
  const handlers = new Map<string, (value?: unknown) => unknown>();
  const ids = new Map<unknown, string>();
  let updates = 0;
  const root = new Root(
    ui as never,
    (handler) => {
      const id = ids.get(handler) ?? `h${ids.size}`;
      ids.set(handler, id);
      handlers.set(id, handler as (value?: unknown) => unknown);
      return id;
    },
    () => updates++,
  );
  let tree = root.render();
  return {
    get tree() {
      return tree;
    },
    /** How many times state asked for a render since the first. */
    get updates() {
      return updates;
    },
    rerender: () => (tree = root.render()),
    unmount: () => root.unmount(),
    /** Calls `node`'s `onPress`, as a click does. */
    press: (node: Node | undefined) => (handlers.get(node?.handlers?.onPress as string) as () => unknown)(),
    /** Calls `node`'s `handler` with `value`, as the host does for an event. */
    fire: (node: Node, handler: string, value?: unknown) =>
      (handlers.get(node.handlers?.[handler] as string) as (v?: unknown) => unknown)(value),
  };
}

/** Each node of the tree, depth first. */
export const nodes = (node: Node | null): Node[] => (node === null ? [] : [node, ...(node.children ?? []).flatMap(nodes)]);

/** The tree's depth; the root is depth 1 (§10.2). */
export const depth = (node: Node): number => 1 + Math.max(0, ...(node.children ?? []).map(depth));

/** The first node of `type`, depth first. */
export const find = (node: Node | null, type: string): Node | undefined => nodes(node).find((n) => n.type === type);

/** The `Text` values in the tree, in order. */
export const texts = (node: Node | null): unknown[] => nodes(node).flatMap((n) => (n.type === "Text" ? [n.props.value] : []));

/** What `@notcho/test` would warn about the tree in the expanded slot (§19). */
export const warnings = (node: Node | null) => accessibilityWarnings([{ plugin: "p", revision: 1, slots: { expanded: node } }]);
