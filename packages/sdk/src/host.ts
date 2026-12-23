import { fromHost } from "./errors.ts";
import type { Host } from "./plugin.ts";
import type { HostApi } from "./protocol.ts";

let bound: Host | undefined;

/** Gives the host APIs the plugin's host; the runtime does this when the plugin loads. */
export function bindHost(host: Host): void {
  bound = host;
}

/** The plugin's host; `what` names the API for the error when the plugin hasn't loaded yet. */
export function loaded(what: string): Host {
  if (bound === undefined) throw new Error(`${what} was used before the plugin loaded. Use it in a component, a handler or onLoad.`);
  return bound;
}

const unsendable = (value: unknown) => {
  if (typeof value === "function") return "a function";
  if (typeof value === "symbol") return "a symbol";
  if (typeof value === "number" && !Number.isFinite(value)) return String(value);
  return undefined;
};

/**
 * `value` as JSON text. Throws a TypeError for what JSON would drop or turn into null without a word: `undefined`
 * at the top, functions, symbols, NaN and infinities. JSON itself throws for cycles and BigInts.
 */
export function toJson(value: unknown, what: string): string {
  const refuse = (kind: string) => new TypeError(`${what}: ${kind} can't be sent to the host as JSON.`);
  const json = JSON.stringify(value, (_key, item: unknown) => {
    const kind = unsendable(item);
    if (kind !== undefined) throw refuse(kind);
    return item;
  });
  if (json === undefined) throw refuse("undefined");
  return json;
}

/** Calls host API `api` with `args`. Its errors, at once or from the core's reply, come as the SDK's classes. */
export function call(api: HostApi, args: unknown): Promise<unknown> {
  const host = loaded(api);
  toJson(args, api);
  let reply: Promise<unknown>;
  try {
    reply = host.call(api, args);
  } catch (error) {
    throw fromHost(error);
  }
  return reply.catch((error: unknown) => {
    throw fromHost(error);
  });
}
