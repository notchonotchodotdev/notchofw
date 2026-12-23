import { relative, sep } from "node:path";
import type { EntryKind, Ports, RunResult } from "../src/ports.ts";

export type Run = { command: string; args: string[]; cwd: string };

/**
 * In-memory Ports for tests: files (text or bytes; folders are implied by the paths), scripted
 * programs and captured output. A path in `kinds` is listed as that kind instead of a file.
 */
export function fakePorts(
  init: {
    cwd?: string;
    files?: Record<string, string | Uint8Array>;
    kinds?: Record<string, EntryKind>;
    version?: string;
    run?: (call: Run) => Partial<RunResult> | undefined;
  } = {},
) {
  const files = new Map(Object.entries(init.files ?? {}));
  const out: string[] = [];
  const err: string[] = [];
  const runs: Run[] = [];
  const ports: Ports = {
    cwd: init.cwd ?? "/work/plugin",
    version: init.version ?? "1.2.3",
    exists: (path) => files.has(path),
    readText(path) {
      const data = files.get(path);
      return data instanceof Uint8Array ? new TextDecoder().decode(data) : data;
    },
    writeText: (path, text) => void files.set(path, text),
    readBytes(path) {
      const data = files.get(path);
      return typeof data === "string" ? new TextEncoder().encode(data) : data;
    },
    writeBytes: (path, data) => void files.set(path, data),
    list(dir) {
      const entries = new Map<string, EntryKind>();
      for (const path of [...files.keys(), ...Object.keys(init.kinds ?? {})]) {
        const [name, ...rest] = relative(dir, path).split(sep) as [string, ...string[]];
        if (name === ".." || name === "" || path === dir) continue;
        entries.set(name, rest.length > 0 ? "directory" : (init.kinds?.[path] ?? "file"));
      }
      return [...entries].map(([name, kind]) => ({ name, kind }));
    },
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
