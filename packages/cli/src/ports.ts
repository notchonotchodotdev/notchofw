/** What a finished process reported. `code` 127 means the program wasn't found. */
export interface RunResult {
  code: number;
  stdout: string;
  stderr: string;
}

/** What a folder entry is. Symlinks are reported as such, not followed. */
export type EntryKind = "file" | "directory" | "symlink" | "other";

/** A program running alongside the CLI, talked to over stdio. Its stderr goes to the CLI's. */
export interface Process {
  /** Writes one line to its stdin. */
  send(line: string): void;
  /** Registers for each line it writes to stdout and, once, its exit code (127 when it couldn't start). */
  listen(onLine: (line: string) => void, onExit: (code: number) => void): void;
  /** Closes its stdin, which asks it to finish. */
  close(): void;
}

/** A WebSocket client connection carrying text messages. */
export interface Socket {
  send(text: string): void;
  /** Registers for each message and, once, its close with the reason the other side gave (empty when it just dropped). */
  listen(onMessage: (text: string) => void, onClose: (reason: string) => void): void;
  close(): void;
}

/** Everything the CLI needs from the outside world (spec §3.2: dependencies come through ports). */
export interface Ports {
  cwd: string;
  /** The CLI's own version, from its package.json. */
  version: string;
  env: Readonly<Record<string, string | undefined>>;
  platform: NodeJS.Platform;
  arch: NodeJS.Architecture;
  /** The folder of an installed package, resolved from the CLI's own location (so bunx and local installs agree); undefined when it isn't installed. */
  resolvePackage(name: string): string | undefined;
  exists(path: string): boolean;
  /** File contents, or undefined if the file does not exist. */
  readText(path: string): string | undefined;
  writeText(path: string, text: string): void;
  /** File contents as bytes, or undefined if the file does not exist. */
  readBytes(path: string): Uint8Array | undefined;
  writeBytes(path: string, data: Uint8Array): void;
  /** Makes a new, empty folder in the OS's temporary folder, named `prefix` and something unique; returns its path. */
  makeTempDir(prefix: string): string;
  /** Deletes a file or a folder with everything in it; nothing happens if it isn't there. */
  remove(path: string): void;
  /** A folder's entries (names only), or none if the folder does not exist. */
  list(dir: string): { name: string; kind: EntryKind }[];
  /** Runs a program (no shell, so arguments with spaces pass as they are) and captures its output. */
  run(command: string, args: readonly string[], cwd: string): Promise<RunResult>;
  /** Runs a program on the CLI's own stdin, stdout and stderr, and resolves with its exit code (127 when it wasn't found). */
  exec(command: string, args: readonly string[], cwd: string): Promise<number>;
  /** Starts a program to talk to over stdio, with `env` added to the CLI's environment. */
  spawn(command: string, args: readonly string[], cwd: string, env?: Record<string, string>): Process;
  /** Calls `onChange` with the changed path (relative to `dir`, `/`-separated) for every change under `dir`; returns a function that stops watching. */
  watch(dir: string, onChange: (path: string) => void): () => void;
  /** Whether something on this machine accepts a TCP connection on `127.0.0.1:port` (the connection is closed at once). */
  listening(port: number): Promise<boolean>;
  /** Opens a WebSocket to `url` (no `Origin` header); undefined when it couldn't, whether refused or rejected. */
  connect(url: string): Promise<Socket | undefined>;
  /** The HTTP status a WebSocket upgrade request to `url` is answered with (101 when it would open; the socket is closed at once), which `connect` hides; undefined when nothing answers HTTP within 2 s. */
  upgradeStatus(url: string): Promise<number | undefined>;
  /** Calls `fire` once after `ms` milliseconds; returns a function that cancels it. */
  after(ms: number, fire: () => void): () => void;
  /** Reads the lib files (`lib.es5.d.ts`, …) of the TypeScript installed for `project`; undefined when there is none. */
  typescriptLib(project: string): Promise<((file: string) => string) | undefined>;
  /** Resolves when the user interrupts the CLI (Ctrl-C). */
  interrupted(): Promise<void>;
  /** Writes a line to standard output. */
  out(line: string): void;
  /** Writes a line to standard error. */
  err(line: string): void;
}
