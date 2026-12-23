import type { HandlerId, Slot, UiEvent, UiValue } from "./protocol.ts";
import type { HandlerIds } from "./reconciler.ts";

type Handler = (value?: UiValue) => unknown;

interface Entry {
  readonly id: HandlerId;
  readonly handler: Handler;
  /** The last revision whose tree held this handler. */
  live: number;
}

/** How many revisions a handler outlives the last tree that held it (§10.3). */
const GRACE = 2;

/**
 * A plugin's event handlers by id (§10.3). Functions get monotonic ids that are never reused; a handler stays callable
 * for two revisions after the last tree that held it, so events from a tree the user still saw find it.
 */
export class HandlerTable {
  readonly #generation: number;
  readonly #byHandler = new Map<Handler, Entry>();
  readonly #byId = new Map<HandlerId, Entry>();
  /** The entries each slot's latest render used, and the slots rendered since the last commit. */
  readonly #slots = new Map<Slot, Set<Entry>>();
  readonly #ids = new Map<Slot, HandlerIds>();
  #count = 0;
  #revision = 0;

  /** `generation` must differ per plugin load (e.g. the hot-reload count) so ids stay unique across reloads. */
  constructor(generation = 0) {
    this.#generation = generation;
  }

  /** Starts a render of `slot` for the next revision, and returns its handler ids (the same function every time). */
  slot(slot: Slot): HandlerIds {
    const used = new Set<Entry>();
    this.#slots.set(slot, used);
    let ids = this.#ids.get(slot);
    if (ids === undefined) {
      ids = (handler) => {
        const entries = this.#slots.get(slot) as Set<Entry>;
        let entry = this.#byHandler.get(handler as Handler);
        if (entry === undefined) {
          entry = { id: `${this.#generation}.${++this.#count}`, handler: handler as Handler, live: 0 };
          this.#byHandler.set(entry.handler, entry);
          this.#byId.set(entry.id, entry);
        }
        entries.add(entry);
        return entry.id;
      };
      this.#ids.set(slot, ids);
    }
    return ids;
  }

  /** Ends the revision: returns its number, for the frame and the events it causes, and drops expired handlers. */
  commit(): number {
    const revision = ++this.#revision;
    for (const entries of this.#slots.values()) for (const entry of entries) entry.live = revision;
    for (const entry of this.#byId.values()) {
      if (entry.live < revision - GRACE) {
        this.#byId.delete(entry.id);
        this.#byHandler.delete(entry.handler);
      }
    }
    return revision;
  }

  /** Runs the event's handler with its value (none for `null`). Returns false for an unknown or expired id, which is ignored. */
  dispatch(event: UiEvent): boolean {
    const entry = this.#byId.get(event.handler);
    if (entry === undefined) return false;
    if (event.value === null) entry.handler();
    else entry.handler(event.value);
    return true;
  }
}
