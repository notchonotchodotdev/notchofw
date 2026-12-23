/** What a finished process reported. `code` 127 means the program wasn't found. */
export interface RunResult {
  code: number;
  stdout: string;
  stderr: string;
}

/** What a folder entry is. Symlinks are reported as such, not followed. */
export type EntryKind = "file" | "directory" | "symlink" | "other";

/** Everything the CLI needs from the outside world (spec §3.2: dependencies come through ports). */
export interface Ports {
  cwd: string;
  /** The CLI's own version, from its package.json. */
  version: string;
  exists(path: string): boolean;
  /** File contents, or undefined if the file does not exist. */
  readText(path: string): string | undefined;
  writeText(path: string, text: string): void;
  /** File contents as bytes, or undefined if the file does not exist. */
  readBytes(path: string): Uint8Array | undefined;
  writeBytes(path: string, data: Uint8Array): void;
  /** A folder's entries (names only), or none if the folder does not exist. */
  list(dir: string): { name: string; kind: EntryKind }[];
  /** Runs a program (no shell, so arguments with spaces pass as they are) and captures its output. */
  run(command: string, args: readonly string[], cwd: string): Promise<RunResult>;
  /** Writes a line to standard output. */
  out(line: string): void;
  /** Writes a line to standard error. */
  err(line: string): void;
}
