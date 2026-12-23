import type {
  ClipboardWrite,
  HostNotice,
  ImageReady,
  Node,
  PermissionDismiss,
  PermissionRequest,
  PluginError,
  PluginLoaded,
  PluginLog,
  PluginUnloaded,
  RenderFrame,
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
}

export interface SimulatorState {
  connection: Connection;
  /** The latest state frame of each display. */
  notches: Record<string, StateFrame>;
  plugins: Record<string, PluginView>;
  errors: PluginError[];
  logs: PluginLog[];
  /** The simulated system clipboard: what plugins copied, kept across re-syncs. */
  clipboard: string | null;
  /** Permission prompts neither answered nor dismissed. */
  prompts: PermissionRequest[];
  notices: HostNotice[];
  /** URLs plugins opened. */
  opened: string[];
}

/** A §14.2 envelope as the simulator reads it. */
export interface Envelope {
  type: string;
  payload: unknown;
}

const empty = (connection: Connection, clipboard: string | null = null): SimulatorState => ({
  connection,
  notches: {},
  plugins: {},
  errors: [],
  logs: [],
  clipboard,
  prompts: [],
  notices: [],
  opened: [],
});

/**
 * What the simulator shows, built from what the core sends. Frames older than the last applied one of their stream
 * (state frames per display, render frames per plugin, spec §5.1 rule 4) are dropped, so out-of-order frames never
 * undo newer ones. Every change makes a new state object.
 */
export class Store {
  state: SimulatorState = empty("connecting");
  private readonly listeners = new Set<(state: SimulatorState) => void>();
  /** The last applied render frame's seq per plugin; kept apart from the view, which a reload empties. */
  private renderSeqs = new Map<string, number>();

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

  apply(message: Envelope) {
    const next = this.next(message);
    if (next) this.set(next);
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
        return { ...state, plugins: { ...state.plugins, [plugin]: { id: plugin, version, revision: 0, trees: {} } } };
      }
      case "plugin.unloaded": {
        const { [(payload as PluginUnloaded).plugin]: _gone, ...plugins } = state.plugins;
        return { ...state, plugins };
      }
      case "plugin.error":
        return { ...state, errors: [...state.errors, payload as PluginError] };
      case "plugin.log":
        return { ...state, logs: [...state.logs, payload as PluginLog] };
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
      case "host.notice":
        return { ...state, notices: [...state.notices, payload as HostNotice] };
      case "image.ready": {
        const { plugin: id, src, url } = payload as ImageReady;
        const before = state.plugins[id] ?? { id, revision: 0, trees: {} };
        const plugin = { ...before, images: { ...before.images, [src]: url } };
        return { ...state, plugins: { ...state.plugins, [id]: plugin } };
      }
      case "url.open":
        return { ...state, opened: [...state.opened, (payload as UrlOpen).url] };
    }
    return undefined;
  }

  private set(state: SimulatorState) {
    this.state = state;
    for (const listener of this.listeners) listener(state);
  }
}
