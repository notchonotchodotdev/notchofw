/** What a finished program reported. `code` 127 means it wasn't found. */
export interface RunResult {
  code: number;
  stdout: string;
  stderr: string;
}

/** A running test host: lines in, lines out, then how it exited. */
export interface HostProcess {
  /** Writes one line to its input. */
  send(line: string): void;
  /** Registers for each line it writes and, once, its exit code (127 when it couldn't start) and what it printed on stderr. */
  listen(onLine: (line: string) => void, onExit: (code: number, stderr: string) => void): void;
  /** Closes its input, which ends the session. */
  close(): void;
}

/** Everything `@notcho/test` needs from the outside world (spec §3.2). */
export interface Ports {
  env: Record<string, string | undefined>;
  /** The program running the tests (Bun under `bun test`), which runs the `notcho` command. */
  runtime: string;
  /** The folder of package `name` as `from` would import it, if installed. */
  resolvePackage(name: string, from: string): string | undefined;
  exists(path: string): boolean;
  /** File contents, or undefined when the file doesn't exist. */
  readText(path: string): string | undefined;
  /** The names in a folder, or none when it doesn't exist. */
  list(dir: string): string[];
  /** Runs a program (no shell, so arguments with spaces pass as they are) and captures its output. */
  run(command: string, args: readonly string[], cwd: string): Promise<RunResult>;
  /** Starts a program to talk to over stdio. */
  spawn(command: string, args: readonly string[]): HostProcess;
}
