import type { Ports, RunResult } from "../src/ports.ts";

export type Run = { command: string; args: string[]; cwd: string };

/** In-memory Ports for tests: files, scripted programs and captured output. */
export function fakePorts(
  init: { cwd?: string; files?: Record<string, string>; version?: string; run?: (call: Run) => Partial<RunResult> | undefined } = {},
) {
  const files = new Map(Object.entries(init.files ?? {}));
  const out: string[] = [];
  const err: string[] = [];
  const runs: Run[] = [];
  const ports: Ports = {
    cwd: init.cwd ?? "/work/plugin",
    version: init.version ?? "1.2.3",
    exists: (path) => files.has(path),
    readText: (path) => files.get(path),
    writeText: (path, text) => void files.set(path, text),
    async run(command, args, cwd) {
      const call = { command, args: [...args], cwd };
      runs.push(call);
      return { code: 0, stdout: "", stderr: "", ...init.run?.(call) };
    },
    out: (line) => void out.push(line),
    err: (line) => void err.push(line),
  };
  return { ports, files, out, err, runs };
}
