import type { Ports } from "../src/ports.ts";

/** In-memory Ports for tests: files and captured output. */
export function fakePorts(init: { cwd?: string; files?: Record<string, string>; version?: string } = {}) {
  const files = new Map(Object.entries(init.files ?? {}));
  const out: string[] = [];
  const err: string[] = [];
  const ports: Ports = {
    cwd: init.cwd ?? "/work/plugin",
    version: init.version ?? "1.2.3",
    exists: (path) => files.has(path),
    readText: (path) => files.get(path),
    out: (line) => void out.push(line),
    err: (line) => void err.push(line),
  };
  return { ports, files, out, err };
}
