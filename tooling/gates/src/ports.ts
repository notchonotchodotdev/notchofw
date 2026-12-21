/** Everything the gates need from the outside world (spec §3.2: dependencies come through ports). */
export interface ExecOptions {
  cwd: string;
  /** Capture stdout instead of streaming it to the terminal. */
  capture?: boolean;
}

export interface ExecResult {
  code: number;
  stdout: string;
}

export interface Ports {
  cwd: string;
  platform: string;
  /** Command prefix that runs Vitest, e.g. [node, .../vitest.mjs]. */
  vitest: readonly string[];
  /** Command prefix that runs the TypeScript compiler. */
  tsc: readonly string[];
  /** Command prefix that runs Biome. */
  biome: readonly string[];
  exec(command: string, args: readonly string[], options: ExecOptions): ExecResult;
  /** File contents, or undefined if the file does not exist. */
  readText(path: string): string | undefined;
  exists(path: string): boolean;
  /** Files under root as forward-slash paths relative to root, skipping ignored folders. */
  listFiles(root: string): string[];
  /** Entry names in a directory, or [] if it does not exist. */
  listDir(path: string): string[];
  remove(path: string): void;
  mkdir(path: string): void;
  log(message: string): void;
}
