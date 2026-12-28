import { join, relative, sep } from "node:path";
import type { EntryKind, HttpResponse, Ports, Process, RunResult, Socket } from "../src/ports.ts";

export type Run = { command: string; args: string[]; cwd: string; env?: Record<string, string> };
/** An HTTP request the CLI sent. */
export type HttpCall = { url: string; method: string; headers: Record<string, string>; body?: string | Uint8Array };

/** A scripted program started with `spawn`: what it was sent, and hooks to make it write or exit. */
export class FakeProcess implements Process {
  readonly sent: string[] = [];
  closed = false;
  private onLine: (line: string) => void = () => {};
  private onExit: (code: number) => void = () => {};
  readonly call: Run;
  constructor(call: Run) {
    this.call = call;
  }
  send(line: string) {
    this.sent.push(line);
  }
  listen(onLine: (line: string) => void, onExit: (code: number) => void) {
    this.onLine = onLine;
    this.onExit = onExit;
  }
  close() {
    this.closed = true;
  }
  /** Writes a line to its stdout. */
  write(line: string) {
    this.onLine(line);
  }
  exit(code: number) {
    this.onExit(code);
  }
  /** What it was sent, parsed. */
  messages(): { id?: string; type: string; payload: Record<string, unknown> }[] {
    return this.sent.map((line) => JSON.parse(line));
  }
}

/** A scripted WebSocket opened with `connect`: what it was sent, and hooks to make the other side write or close. */
export class FakeSocket implements Socket {
  readonly sent: string[] = [];
  closed = false;
  private onMessage: (text: string) => void = () => {};
  private onClose: (reason: string) => void = () => {};
  readonly url: string;
  constructor(url: string) {
    this.url = url;
  }
  send(text: string) {
    this.sent.push(text);
  }
  listen(onMessage: (text: string) => void, onClose: (reason: string) => void) {
    this.onMessage = onMessage;
    this.onClose = onClose;
  }
  close() {
    this.closed = true;
  }
  /** The other side sends a message. */
  write(text: string) {
    this.onMessage(text);
  }
  /** The other side closes the socket, with a reason (empty when it just dropped). */
  end(reason = "") {
    this.onClose(reason);
  }
  /** What it was sent, parsed. */
  messages(): { v: number; id?: string; type: string; payload: Record<string, unknown> }[] {
    return this.sent.map((line) => JSON.parse(line));
  }
}

/** The fake temporary folder `makeTempDir` makes folders in; it has a space, as Windows user folders may. */
export const TEMP = join("/", "var", "my temp");

/**
 * In-memory Ports for tests: files (text or bytes; folders are implied by the paths), scripted
 * programs and captured output. A path in `kinds` is listed as that kind instead of a file.
 */
export function fakePorts(
  init: {
    cwd?: string;
    files?: Record<string, string | Uint8Array>;
    kinds?: Record<string, EntryKind>;
    version?: string;
    env?: Record<string, string | undefined>;
    platform?: NodeJS.Platform;
    arch?: NodeJS.Architecture;
    /** Installed packages and their folders. */
    packages?: Record<string, string>;
    run?: (call: Run) => Partial<RunResult> | undefined;
    exec?: (call: Run) => number;
    spawn?: (process: FakeProcess) => void;
    /** Whether a WebSocket to `url` opens; the default opens every one. */
    connect?: (url: string) => boolean;
    /** The status an upgrade to `url` is answered with; the default answers none. */
    upgradeStatus?: (url: string) => number | undefined;
    /** Whether standard input is a terminal, whose keys `press` sends. */
    tty?: boolean;
    /** The answer to an HTTP request; the default is none, as when offline. */
    request?: (call: HttpCall) => HttpResponse | undefined;
    /** The answer to a download of `url`; the default is none, as when offline. */
    download?: (url: string) => { status: number; bytes: Uint8Array } | undefined;
  } = {},
) {
  const execs: Run[] = [];
  const processes: FakeProcess[] = [];
  const sockets: FakeSocket[] = [];
  const watchers = new Map<string, (path: string) => void>();
  const timers = new Set<{ ms: number; fire: () => void }>();
  let interrupt = () => {};
  let onKey: ((key: string) => void) | undefined;
  /** What `now` reads; a test moves it. */
  const clock = { now: 0 };
  const interrupted = new Promise<void>((resolve) => (interrupt = resolve));
  const files = new Map(Object.entries(init.files ?? {}));
  const out: string[] = [];
  const err: string[] = [];
  const runs: Run[] = [];
  const requests: HttpCall[] = [];
  const downloads: string[] = [];
  const temps: string[] = [];
  const removed: string[] = [];
  /** The symlinks made, as `[target, path]`. */
  const links: [string, string][] = [];
  const ports: Ports = {
    cwd: init.cwd ?? "/work/plugin",
    version: init.version ?? "1.2.3",
    // A folder exists when something is in it.
    exists: (path) => files.has(path) || [...files.keys()].some((file) => file.startsWith(`${path}${sep}`)),
    readText(path) {
      const data = files.get(path);
      return data instanceof Uint8Array ? new TextDecoder().decode(data) : data;
    },
    writeText: (path, text) => void files.set(path, text),
    readBytes(path) {
      const data = files.get(path);
      return typeof data === "string" ? new TextEncoder().encode(data) : data;
    },
    writeBytes: (path, data) => void files.set(path, data),
    copy(from, to) {
      const file = files.get(from);
      if (file !== undefined) files.set(to, file);
      for (const [path, data] of [...files]) if (path.startsWith(`${from}${sep}`)) files.set(`${to}${path.slice(from.length)}`, data);
    },
    link: (target, path) => void links.push([target, path]),
    makeTempDir(prefix) {
      const dir = join(TEMP, `${prefix}${temps.length + 1}`);
      temps.push(dir);
      return dir;
    },
    remove(path) {
      removed.push(path);
      for (const file of [...files.keys()]) if (file === path || file.startsWith(`${path}${sep}`)) files.delete(file);
    },
    list(dir) {
      const entries = new Map<string, EntryKind>();
      for (const path of [...files.keys(), ...Object.keys(init.kinds ?? {})]) {
        const [name, ...rest] = relative(dir, path).split(sep) as [string, ...string[]];
        if (name === ".." || name === "" || path === dir) continue;
        entries.set(name, rest.length > 0 ? "directory" : (init.kinds?.[path] ?? "file"));
      }
      return [...entries].map(([name, kind]) => ({ name, kind }));
    },
    async run(command, args, cwd) {
      const call = { command, args: [...args], cwd };
      runs.push(call);
      return { code: 0, stdout: "", stderr: "", ...init.run?.(call) };
    },
    async exec(command, args, cwd, env) {
      const call = { command, args: [...args], cwd, ...(env && Object.keys(env).length > 0 && { env }) };
      execs.push(call);
      return init.exec?.(call) ?? 0;
    },
    spawn(command, args, cwd, env) {
      const child = new FakeProcess({ command, args: [...args], cwd, ...(env && { env }) });
      processes.push(child);
      init.spawn?.(child);
      return child;
    },
    watch(dir, onChange) {
      watchers.set(dir, onChange);
      return () => void watchers.delete(dir);
    },
    upgradeStatus: async (url) => init.upgradeStatus?.(url),
    async request(url, { method, headers, body }) {
      const call = { url, method, headers, ...(body !== undefined && { body }) };
      requests.push(call);
      return init.request?.(call);
    },
    async download(url) {
      downloads.push(url);
      return init.download?.(url);
    },
    async connect(url) {
      if (init.connect?.(url) === false) return undefined;
      const socket = new FakeSocket(url);
      sockets.push(socket);
      return socket;
    },
    after(ms, fire) {
      const timer = { ms, fire };
      timers.add(timer);
      return () => void timers.delete(timer);
    },
    interrupted: () => interrupted,
    keys(handler) {
      if (!init.tty) return undefined;
      onKey = handler;
      return () => {
        onKey = undefined;
      };
    },
    now: () => clock.now,
    typescriptLib: async () => undefined,
    env: init.env ?? {},
    platform: init.platform ?? "darwin",
    arch: init.arch ?? "arm64",
    resolvePackage: (name) => init.packages?.[name],
    out: (line) => void out.push(line),
    err: (line) => void err.push(line),
  };
  /** Fires every pending timer, as if their time had come. */
  const tick = () => {
    for (const timer of [...timers]) {
      timers.delete(timer);
      timer.fire();
    }
  };
  /** Types `keys` on the terminal, one key at a time; nothing reads them unless the CLI is listening. */
  const press = (keys: string) => {
    for (const key of keys) onKey?.(key);
  };
  const listening = () => onKey !== undefined;
  return {
    ports,
    files,
    out,
    err,
    runs,
    requests,
    downloads,
    execs,
    processes,
    sockets,
    watchers,
    timers,
    tick,
    interrupt,
    temps,
    removed,
    links,
    press,
    listening,
    clock,
  };
}
