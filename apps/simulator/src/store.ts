import type {
  Arbitration,
  ClipboardWrite,
  HostNotice,
  ImageReady,
  LogLevel,
  NetworkExchange,
  Node,
  PermissionDismiss,
  PermissionRequest,
  PluginError,
  PluginLoaded,
  PluginLog,
  PluginPermissions,
  PluginStorage,
  PluginUnloaded,
  RenderFrame,
  Severity,
  Slot,
  StateFrame,
  UrlOpen,
} from "./protocol.ts";

/**
 * Where the link to the devserver stands. `incompatible` (the two sides share no protocol version) and `unreachable`
 * (no token, or no devserver answering at this address) are final.
 */
export type Connection = "connecting" | "open" | "closed" | "incompatible" | "unreachable";

/** A plugin as drawn: its trees by slot, folded from its render frames (a slot left out is kept, null empties it). */
export interface PluginView {
  id: string;
  version?: string;
  revision: number;
  trees: Partial<Record<Slot, Node | null>>;
  /** The URL of each `Image` source's pixels, once the core has them (`image.ready`). */
  images?: Record<string, string>;
  /** What it declares and is granted (`plugin.permissions`), for the permission toggles. */
  permissions?: Pick<PluginPermissions, "declared" | "granted">;
  /** What it stores, and why the latest edit was refused (`plugin.storage`), for the storage editor. */
  storage?: Omit<PluginStorage, "plugin">;
}

export interface SimulatorState {
  connection: Connection;
  /** The latest state frame of each display. */
  notches: Record<string, StateFrame>;
  plugins: Record<string, PluginView>;
  /** The simulated system clipboard: what plugins copied, kept across re-syncs. */
  clipboard: string | null;
  /** Permission prompts neither answered nor dismissed. */
  prompts: PermissionRequest[];
  /** The console: the latest notices and plugins' loads, logs and errors, at most `KEPT`. */
  notices: HostNotice[];
  /** The latest URLs plugins opened, at most `KEPT`. */
  opened: string[];
  /** Each plugin's latest error not yet dismissed: its message, a source-mapped stack on the lines after the first. */
  errors: Record<string, string>;
  /** The network log: the latest fetches plugins made, at most `KEPT`, oldest first. */
  network: NetworkExchange[];
  /** Who owns the compact slots and how each plugin's latest alert went, once the core says. */
  arbitration: Arbitration | null;
}

/** A §14.2 envelope as the simulator reads it. */
export interface Envelope {
  type: string;
  payload: unknown;
}

/** A message that changed the picture, for the event log and time travel (spec §16). */
export interface Moment {
  /** When it arrived, epoch ms. */
  at: number;
  type: string;
  /** The plugin or display it is about, if any. */
  subject?: string | undefined;
  /** The picture right after it. */
  state: SimulatorState;
}

/** How many notices and opened URLs the page keeps, so a plugin sending them for hours can't grow it without bound. */
const KEPT = 200;
const latest = <T>(list: T[], item: T) => [...list.slice(1 - KEPT), item];
/** How a plugin's console level shows among the notices. */
const SEVERITY: Record<LogLevel, Severity> = { debug: "info", info: "info", warn: "warning", error: "error" };
/** How many moments the event log keeps. */
export const MOMENTS = KEPT;

const empty = (connection: Connection, clipboard: string | null = null): SimulatorState => ({
  connection,
  notches: {},
  plugins: {},
  clipboard,
  prompts: [],
  notices: [],
  opened: [],
  errors: {},
  network: [],
  arbitration: null,
});

/**
 * What the simulator shows, built from what the core sends. Frames older than the last applied one of their stream
 * (state frames per display, render frames per plugin, spec §5.1 rule 4) are dropped, so out-of-order frames never
 * undo newer ones. Every change makes a new state object.
 */
export class Store {
  state: SimulatorState = empty("connecting");
  /** The latest messages that changed the picture, oldest first; kept across a re-sync. */
  moments: Moment[] = [];
  private readonly now: () => number;
  private readonly listeners = new Set<(state: SimulatorState) => void>();
  /** The last applied render frame's seq per plugin; kept apart from the view, which a reload empties. */
  private renderSeqs = new Map<string, number>();

  /** `now` is wall-clock time, epoch ms, to stamp each moment. */
  constructor(now: () => number) {
    this.now = now;
  }

  subscribe(listener: (state: SimulatorState) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  setConnection(connection: Connection) {
    if (connection !== this.state.connection) this.set({ ...this.state, connection });
  }

  /** Forgets everything the core sent, for a re-sync with a core that may have restarted. */
  reset() {
    this.renderSeqs = new Map();
    this.set(empty(this.state.connection, this.state.clipboard));
  }

  /** Hides the errors shown; the next one shows again. */
  dismissErrors() {
    this.set({ ...this.state, errors: {} });
  }

  apply(message: Envelope) {
    const next = this.next(message);
    if (!next) return;
    const { plugin, display } = message.payload as { plugin?: string; display?: string };
    const moment = { at: this.now(), type: message.type, subject: plugin ?? display, state: next };
    this.moments = latest(this.moments, moment);
    this.set(next);
  }

  private next({ type, payload }: Envelope): SimulatorState | undefined {
    const state = this.state;
    switch (type) {
      case "state.frame": {
        const frame = payload as StateFrame;
        const last = state.notches[frame.display];
        if (last && frame.seq <= last.seq) return undefined;
        return { ...state, notches: { ...state.notches, [frame.display]: frame } };
      }
      case "render.frame": {
        const frame = payload as RenderFrame;
        if (frame.seq <= (this.renderSeqs.get(frame.plugin) ?? 0)) return undefined;
        this.renderSeqs.set(frame.plugin, frame.seq);
        const before = state.plugins[frame.plugin] ?? { id: frame.plugin, revision: 0, trees: {} };
        const plugin = { ...before, revision: frame.revision, trees: { ...before.trees, ...frame.slots } };
        return { ...state, plugins: { ...state.plugins, [frame.plugin]: plugin } };
      }
      case "plugin.loaded": {
        const { plugin, version } = payload as PluginLoaded;
        const plugins = { ...state.plugins, [plugin]: { id: plugin, version, revision: 0, trees: {} } };
        // A copy that loads replaces the one that failed, so its error card goes; the others keep their object, so they aren't redrawn.
        const { [plugin]: fixed, ...rest } = state.errors;
        const errors = fixed === undefined ? state.errors : rest;
        return { ...state, plugins, errors, notices: latest(state.notices, { severity: "info", plugin, message: `loaded ${version}` }) };
      }
      case "plugin.unloaded": {
        const { [(payload as PluginUnloaded).plugin]: _gone, ...plugins } = state.plugins;
        return { ...state, plugins };
      }
      case "clipboard.write":
        return { ...state, clipboard: (payload as ClipboardWrite).text };
      case "permission.prompt": {
        const prompt = payload as PermissionRequest;
        return { ...state, prompts: [...state.prompts.filter((p) => p.id !== prompt.id), prompt] };
      }
      case "permission.dismiss": {
        const { requestId } = payload as PermissionDismiss;
        return { ...state, prompts: state.prompts.filter((p) => p.id !== requestId) };
      }
      case "host.notice": {
        const notice = payload as HostNotice;
        const notices = latest(state.notices, notice);
        // A plugin's failures and crashes reach the host as error notices about it.
        if (notice.severity !== "error" || notice.plugin === undefined) return { ...state, notices };
        return { ...state, notices, errors: { ...state.errors, [notice.plugin]: notice.message } };
      }
      case "plugin.error": {
        const { plugin, message } = payload as PluginError;
        const notices = latest(state.notices, { severity: "error", plugin, message });
        return { ...state, notices, errors: { ...state.errors, [plugin]: message } };
      }
      case "plugin.log": {
        const { plugin, level, message } = payload as PluginLog;
        return { ...state, notices: latest(state.notices, { severity: SEVERITY[level], plugin, message }) };
      }
      case "image.ready": {
        const { plugin: id, src, url } = payload as ImageReady;
        const before = state.plugins[id] ?? { id, revision: 0, trees: {} };
        const plugin = { ...before, images: { ...before.images, [src]: url } };
        return { ...state, plugins: { ...state.plugins, [id]: plugin } };
      }
      case "plugin.permissions": {
        const { plugin: id, declared, granted } = payload as PluginPermissions;
        const before = state.plugins[id] ?? { id, revision: 0, trees: {} };
        const plugin = { ...before, permissions: { declared, granted } };
        return { ...state, plugins: { ...state.plugins, [id]: plugin } };
      }
      case "plugin.storage": {
        const { plugin: id, ...storage } = payload as PluginStorage;
        const before = state.plugins[id] ?? { id, revision: 0, trees: {} };
        const plugin = { ...before, storage };
        return { ...state, plugins: { ...state.plugins, [id]: plugin } };
      }
      case "network.exchange":
        return { ...state, network: latest(state.network, payload as NetworkExchange) };
      case "arbitration":
        return { ...state, arbitration: payload as Arbitration };
      case "url.open":
        return { ...state, opened: latest(state.opened, (payload as UrlOpen).url) };
    }
    return undefined;
  }

  private set(state: SimulatorState) {
    this.state = state;
    for (const listener of this.listeners) listener(state);
  }
}
