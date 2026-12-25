import { basename, dirname, join } from "node:path";
import type { HostProcess, Ports, RunResult } from "../src/ports.ts";

/** A test host played by the test: it records what it is sent and answers through `reply`. */
export class FakeProcess implements HostProcess {
  readonly sent: Record<string, unknown>[] = [];
  closed = false;
  private onLine: (line: string) => void = () => {};
  private onExit: (code: number, stderr: string) => void = () => {};

  /** Called with each message sent; by default answers every request at once. */
  private readonly respond: (message: Record<string, unknown>, host: FakeProcess) => void;

  constructor(respond: (message: Record<string, unknown>, host: FakeProcess) => void = answerAll) {
    this.respond = respond;
  }

  send(line: string): void {
    const message = JSON.parse(line) as Record<string, unknown>;
    this.sent.push(message);
    this.respond(message, this);
  }

  listen(onLine: (line: string) => void, onExit: (code: number, stderr: string) => void): void {
    this.onLine = onLine;
    this.onExit = onExit;
  }

  close(): void {
    this.closed = true;
    this.exit(0, "");
  }

  /** Writes a message to the test, as the host does. */
  write(message: unknown): void {
    this.onLine(typeof message === "string" ? message : JSON.stringify(message));
  }

  exit(code: number, stderr: string): void {
    this.onExit(code, stderr);
  }
}

/** Answers every request with an envelope of its own type and id. */
export function answerAll(message: Record<string, unknown>, host: FakeProcess): void {
  if (message.id !== undefined) host.write({ v: 1, id: message.id, type: message.type, payload: null });
}

/** Ports over in-memory files, a scripted `run` and a fake host process. */
/** Where `fakePorts` finds @notcho/cli, with a `notcho` command at `src/bin.ts` unless `files` say otherwise. */
export const CLI = "/work/my plugin/node_modules/@notcho/cli";

export function fakePorts(files: Record<string, string>, host: FakeProcess, run?: Ports["run"]) {
  const runs: { command: string; args: readonly string[]; cwd: string }[] = [];
  const spawned: { command: string; args: readonly string[] }[] = [];
  const ports: Ports = {
    env: {},
    runtime: "/opt/bun dir/bun",
    resolvePackage: (name) => (name === "@notcho/cli" ? CLI : undefined),
    readText: (path) =>
      files[path] ?? (path === join(CLI, "package.json") ? JSON.stringify({ bin: { notcho: "./src/bin.ts" } }) : undefined),
    exists: (path) => path in files,
    list: (dir) => Object.keys(files).flatMap((path) => (dirname(path) === dir ? [basename(path)] : [])),
    run: (command, args, cwd) => {
      runs.push({ command, args, cwd });
      return run ? run(command, args, cwd) : Promise.resolve<RunResult>({ code: 0, stdout: `// bundle of ${args[1]}`, stderr: "" });
    },
    spawn: (command, args) => {
      spawned.push({ command, args });
      return host;
    },
  };
  return { ports, runs, spawned };
}
