import { spawn } from "node:child_process";
import { existsSync, readdirSync, readFileSync, watch, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";
import type { EntryKind, Ports, Process, RunResult } from "./ports.ts";

/** Real Ports backed by the process, Node's fs and child_process (Bun implements all three). */
export function createNodePorts(version: string): Ports {
  return {
    cwd: process.cwd(),
    version,
    env: process.env,
    platform: process.platform,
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
    exec: (command, args, cwd) =>
      new Promise<number>((resolve) => {
        const child = spawn(command, args, { cwd, stdio: "inherit" });
        child.on("error", () => resolve(127));
        child.on("close", (code) => resolve(exitStatus(code)));
      }),
    spawn(command, args, cwd): Process {
      const child = spawn(command, args, { cwd, stdio: ["pipe", "pipe", "inherit"] });
      // A program that failed to start or has exited takes no more input; its exit says why.
      child.stdin.on("error", () => {});
      return {
        send: (line) => void child.stdin.write(`${line}\n`),
        listen(onLine, onExit) {
          createInterface({ input: child.stdout, crlfDelay: Number.POSITIVE_INFINITY }).on("line", onLine);
          child.on("error", () => onExit(127));
          child.on("close", (code) => onExit(exitStatus(code)));
        },
        close: () => void child.stdin.end(),
      };
    },
    watch(dir, onChange) {
      const watcher = watch(dir, { recursive: true }, (_event, filename) => onChange(changedPath(filename)));
      return () => watcher.close();
    },
    after(ms, fire) {
      const timer = setTimeout(fire, ms);
      return () => clearTimeout(timer);
    },
    interrupted: () => new Promise<void>((resolve) => void process.once("SIGINT", () => resolve())),
    out: (line) => void process.stdout.write(`${line}\n`),
    err: (line) => void process.stderr.write(`${line}\n`),
  };
}

/** A watcher's file name as a `/`-separated path; empty when the platform doesn't name the file. */
export function changedPath(filename: string | null): string {
  return (filename ?? "").replaceAll("\\", "/");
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
