import { spawn } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import type { EntryKind, Ports, RunResult } from "./ports.ts";

/** Real Ports backed by the process, Node's fs and child_process (Bun implements all three). */
export function createNodePorts(version: string): Ports {
  return {
    cwd: process.cwd(),
    version,
    exists: existsSync,
    readText: (path) => unlessMissing(() => readFileSync(path, "utf8")),
    writeText: (path, text) => writeFileSync(path, text),
    readBytes: (path) => unlessMissing(() => new Uint8Array(readFileSync(path))),
    writeBytes: (path, data) => writeFileSync(path, data),
    list: (dir) => unlessMissing(() => readdirSync(dir, { withFileTypes: true }).map((e) => ({ name: e.name, kind: entryKind(e) }))) ?? [],
    run: (command, args, cwd) =>
      new Promise<RunResult>((resolve) => {
        const child = spawn(command, args, { cwd, stdio: ["ignore", "pipe", "pipe"] });
        let stdout = "";
        let stderr = "";
        child.stdout.on("data", (chunk) => (stdout += chunk));
        child.stderr.on("data", (chunk) => (stderr += chunk));
        child.on("error", () => resolve({ code: 127, stdout: "", stderr: "" }));
        child.on("close", (code) => resolve({ code: exitStatus(code), stdout, stderr }));
      }),
    out: (line) => void process.stdout.write(`${line}\n`),
    err: (line) => void process.stderr.write(`${line}\n`),
  };
}

/** A process killed by a signal has no exit status; count it as a failure. */
export function exitStatus(code: number | null): number {
  return code ?? 1;
}

/** What a directory entry is; `readdir` reports a symlink as one, without following it. */
export function entryKind(entry: { isSymbolicLink(): boolean; isDirectory(): boolean; isFile(): boolean }): EntryKind {
  if (entry.isSymbolicLink()) return "symlink";
  if (entry.isDirectory()) return "directory";
  return entry.isFile() ? "file" : "other";
}

/** `read()`'s result, or undefined if the path does not exist. */
function unlessMissing<T>(read: () => T): T | undefined {
  try {
    return read();
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    throw error;
  }
}
