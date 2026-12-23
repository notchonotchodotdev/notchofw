/** What a finished process reported. `code` 127 means the program wasn't found. */
export interface RunResult {
  code: number;
  stdout: string;
  stderr: string;
}

/** Everything the CLI needs from the outside world (spec §3.2: dependencies come through ports). */
export interface Ports {
  cwd: string;
  /** The CLI's own version, from its package.json. */
  version: string;
  exists(path: string): boolean;
  /** File contents, or undefined if the file does not exist. */
  readText(path: string): string | undefined;
  writeText(path: string, text: string): void;
  /** Runs a program (no shell, so arguments with spaces pass as they are) and captures its output. */
  run(command: string, args: readonly string[], cwd: string): Promise<RunResult>;
  /** Writes a line to standard output. */
  out(line: string): void;
  /** Writes a line to standard error. */
  err(line: string): void;
}
