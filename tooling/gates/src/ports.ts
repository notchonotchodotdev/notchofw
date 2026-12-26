/** Everything the gates need from the outside world (spec §3.2: dependencies come through ports). */
export interface ExecOptions {
  cwd: string;
  /** Capture stdout instead of streaming it to the terminal. */
  capture?: boolean;
  /** Variables added to the inherited environment. */
  env?: Record<string, string>;
}

export interface ExecResult {
  code: number;
  stdout: string;
}

/** A program and its arguments; never empty. */
export type CommandLine = readonly [string, ...string[]];

export interface Ports {
  cwd: string;
  platform: string;
  /** Command prefix that runs Vitest, e.g. [node, .../vitest.mjs]. */
  vitest: CommandLine;
  /** Command prefix that runs the TypeScript compiler. */
  tsc: CommandLine;
  /** Command prefix that runs Biome. */
  biome: CommandLine;
  /** Command prefix that runs Stryker (TypeScript mutation testing). */
  stryker: CommandLine;
  exec(command: string, args: readonly string[], options: ExecOptions): ExecResult;
  /** File contents, or undefined if the file does not exist. */
  readText(path: string): string | undefined;
  /** File contents as bytes, or undefined if the file does not exist. */
  readBytes(path: string): Uint8Array | undefined;
  exists(path: string): boolean;
  /** The path with symlinks resolved (Bun links installed packages into node_modules). */
  realPath(path: string): string;
  /** Files under root as forward-slash paths relative to root, skipping ignored folders; [] if root is missing. */
  listFiles(root: string): string[];
  /** Entry names in a directory, or [] if it does not exist. */
  listDir(path: string): string[];
  writeText(path: string, content: string): void;
  remove(path: string): void;
  mkdir(path: string): void;
  log(message: string): void;
}
