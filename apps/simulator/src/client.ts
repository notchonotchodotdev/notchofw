import type { ClipboardRead, DevReload, HostEvent, Permission, PermissionSet, Platform, PlatformSet, StorageSet } from "./protocol.ts";
import type { Envelope, Store } from "./store.ts";

/** What a socket tells its owner. */
export interface SocketHandlers {
  open(): void;
  message(text: string): void;
  /** The connection ended, or never opened. */
  close(): void;
}

export interface Socket {
  send(text: string): void;
  close(): void;
}

/** Opens WebSockets (the browser's `WebSocket` in the real adapter). */
export interface SocketPort {
  connect(url: string, handlers: SocketHandlers): Socket;
}

/** Runs `run` after `ms`; the returned function cancels it. */
export interface TimerPort {
  after(ms: number, run: () => void): () => void;
}

/** Protocol versions the simulator speaks (spec §14.2). */
export const VERSIONS = [1];
/** Waits before each reconnect attempt in a row; the last repeats. */
export const RECONNECT_MS: readonly number[] = [250, 500, 1000, 2000, 5000];
/**
 * Attempts in a row without a hello before giving up, about 40 s. A browser can't tell a refused socket (a wrong
 * token, or a devserver restarted with a new one) from one nobody listens on, so both end here.
 */
export const GIVE_UP_AFTER = 10;

/**
 * The simulator's end of the devserver socket (spec §14.2): says hello, feeds what the core sends into the store,
 * and sends host events. When the devserver goes away (it restarted, say) it reconnects with back-off and re-syncs:
 * the store is emptied as the new connection opens, since a restarted core numbers its frames from 1 again. A
 * version mismatch is final, and so is a devserver that stays unreachable.
 */
export class Client {
  private socket: Socket | undefined;
  /** The socket once its hello succeeded: host events go there. */
  private live: Socket | undefined;
  private attempts = 0;
  private cancelRetry: (() => void) | undefined;
  private stopped = false;
  private readonly url: string;
  private readonly ports: { sockets: SocketPort; timers: TimerPort };
  private readonly store: Store;

  constructor(url: string, ports: { sockets: SocketPort; timers: TimerPort }, store: Store) {
    this.url = url;
    this.ports = ports;
    this.store = store;
  }

  start() {
    this.store.setConnection("connecting");
    const socket: Socket = this.ports.sockets.connect(this.url, {
      open: () => this.current(socket) && this.opened(socket),
      message: (text) => this.current(socket) && this.receive(socket, text),
      close: () => this.current(socket) && this.closed(),
    });
    this.socket = socket;
  }

  /** Sends a host event; false when not connected, and the event is dropped. */
  send(event: HostEvent): boolean {
    this.live?.send(JSON.stringify({ v: 1, type: "host.event", payload: event }));
    return this.live !== undefined;
  }

  /** Sets a user setting in the core (§15.6); dropped when not connected, and the next hello's sync sends it. */
  setting(key: string, value: unknown) {
    this.live?.send(JSON.stringify({ v: 1, type: "settings.set", payload: { key, value } }));
  }

  /** Grants a plugin exactly `granted` of what it declares (§16's permission toggles); dropped when not connected. */
  grant(plugin: string, granted: Permission[]) {
    const payload: PermissionSet = { plugin, granted };
    this.live?.send(JSON.stringify({ v: 1, type: "permission.set", payload }));
  }

  /** Stores `value` (JSON text) under `key` in a plugin's storage, or deletes the key (§16's storage editor). */
  edit(plugin: string, key: string, value?: string) {
    const payload: StorageSet = value === undefined ? { plugin, key } : { plugin, key, value };
    this.live?.send(JSON.stringify({ v: 1, type: "storage.set", payload }));
  }

  /** Sets the OS plugins run as, which reloads them (§16); dropped when not connected, and the next hello's sync sends it. */
  platform(platform: Platform) {
    const payload: PlatformSet = { platform };
    this.live?.send(JSON.stringify({ v: 1, type: "platform.set", payload }));
  }

  /** Hot reload, or with `restart` hot restart, every running plugin with its latest code (§16); dropped when not connected. */
  reload(restart: boolean) {
    const payload: DevReload = { restart };
    this.live?.send(JSON.stringify({ v: 1, type: "dev.reload", payload }));
  }

  stop() {
    this.stopped = true;
    this.live = undefined;
    this.cancelRetry?.();
    this.socket?.close();
    this.store.setConnection("closed");
  }

  private current(socket: Socket) {
    return socket === this.socket;
  }

  private opened(socket: Socket) {
    this.store.reset();
    socket.send(JSON.stringify({ v: 1, type: "hello", payload: { versions: VERSIONS } }));
  }

  private receive(socket: Socket, text: string) {
    const message = parse(text);
    if (message?.type === "hello") {
      const versions = (message.payload as { versions?: unknown } | null)?.versions;
      if (Array.isArray(versions) && versions.some((v) => VERSIONS.includes(v))) {
        this.attempts = 0;
        this.live = socket;
        this.store.setConnection("open");
      } else {
        this.incompatible(socket);
      }
    } else if (message?.type === "error" && (message.payload as { code?: unknown } | null)?.code === "no-common-version") {
      this.incompatible(socket);
    } else if (message?.type === "clipboard.read") {
      const { requestId } = message.payload as ClipboardRead;
      this.send({ type: "clipboardText", value: { requestId, text: this.store.state.clipboard } });
    } else if (message) {
      this.store.apply(message);
    }
  }

  private incompatible(socket: Socket) {
    this.stopped = true;
    this.store.setConnection("incompatible");
    socket.close();
  }

  private closed() {
    this.live = undefined;
    if (this.stopped) return;
    if (this.attempts + 1 >= GIVE_UP_AFTER) {
      this.store.setConnection("unreachable");
      return;
    }
    this.store.setConnection("connecting");
    const wait = RECONNECT_MS[Math.min(this.attempts, RECONNECT_MS.length - 1)] as number;
    this.attempts++;
    this.cancelRetry = this.ports.timers.after(wait, () => this.start());
  }
}

/** The envelope in `text`, or undefined when it isn't one of a version the simulator speaks. */
function parse(text: string): Envelope | undefined {
  try {
    const value = JSON.parse(text) as (Partial<Envelope> & { v?: unknown }) | null;
    return typeof value?.type === "string" && VERSIONS.includes(value.v as number) ? (value as Envelope) : undefined;
  } catch {
    return undefined;
  }
}
