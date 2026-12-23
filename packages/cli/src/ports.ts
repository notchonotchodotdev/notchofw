/** Everything the CLI needs from the outside world (spec §3.2: dependencies come through ports). */
export interface Ports {
  cwd: string;
  /** The CLI's own version, from its package.json. */
  version: string;
  exists(path: string): boolean;
  /** File contents, or undefined if the file does not exist. */
  readText(path: string): string | undefined;
  /** Writes a line to standard output. */
  out(line: string): void;
  /** Writes a line to standard error. */
  err(line: string): void;
}
