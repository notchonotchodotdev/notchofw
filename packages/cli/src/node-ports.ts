import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import * as fs from "node:fs";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, watch, writeFileSync } from "node:fs";
import * as module from "node:module";
import { createRequire } from "node:module";
import { createConnection } from "node:net";
import { tmpdir } from "node:os";
import * as nodePath from "node:path";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import * as url from "node:url";
import { pathToFileURL } from "node:url";
import type { EntryKind, Ports, Process, RunResult } from "./ports.ts";

/** How long `upgradeStatus` waits for an answer, so a program that never answers doesn't hang the CLI. */
const UPGRADE_STATUS_MS = 2000;
/** How long `request` waits for a whole answer to an API call. */
const REQUEST_MS = 30_000;
/** The slowest upload `request` waits for, in bytes a second: an app build is up to 200 MB. */
const UPLOAD_BYTES_PER_S = 64 * 1024;

/** How long `download` waits: a package is at most 20 MB, at `request`'s slowest rate. */
const DOWNLOAD_MS = REQUEST_MS + ((20 * 1024 * 1024) / UPLOAD_BYTES_PER_S) * 1000;

/** How long `request` waits for an answer to `body`: 30 s, and a bytes body (an upload) a second more for each 64 KB. */
export function requestTimeout(body: string | Uint8Array | undefined): number {
  return body instanceof Uint8Array ? REQUEST_MS + Math.floor(body.length / UPLOAD_BYTES_PER_S) * 1000 : REQUEST_MS;
}

/** Real Ports backed by the process, Node's fs and child_process (Bun implements all three). */
export function createNodePorts(version: string): Ports {
  return {
    cwd: process.cwd(),
    version,
    env: process.env,
    platform: process.platform,
    arch: process.arch,
    resolvePackage: (name) => {
      try {
        return dirname(createRequire(import.meta.url).resolve(`${name}/package.json`));
      } catch {
        return undefined;
      }
    },
    exists: existsSync,
    readText: (path) => unlessMissing(() => readFileSync(path, "utf8")),
    writeText: (file, text) => {
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, text);
    },
    readBytes: (path) => unlessMissing(() => new Uint8Array(readFileSync(path))),
    writeBytes: (path, data) => {
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, data);
    },
    copy: (from, to) => cpSync(from, to, { recursive: true, verbatimSymlinks: true }),
    link: (target, path) => {
      mkdirSync(dirname(path), { recursive: true });
      symlinkSync(target, path);
    },
    makeTempDir: (prefix) => mkdtempSync(join(tmpdir(), prefix)),
    remove: (path) => rmSync(path, { recursive: true, force: true }),
    list: (dir) => unlessMissing(() => readdirSync(dir, { withFileTypes: true }).map((e) => ({ name: e.name, kind: entryKind(e) }))) ?? [],
    upgradeStatus: (url) =>
      new Promise((resolve) => {
        const { hostname, port, pathname, search } = new URL(url);
        const socket = createConnection({ host: hostname, port: Number(port) });
        socket.setTimeout(UPGRADE_STATUS_MS, () => socket.destroy());
        socket.once("connect", () =>
          socket.write(
            `GET ${pathname}${search} HTTP/1.1\r\nHost: ${hostname}:${port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n` +
              `Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: ${randomBytes(16).toString("base64")}\r\n\r\n`,
          ),
        );
        // The status line comes first; whatever follows isn't needed.
        socket.once("data", (chunk) => {
          const status = /^HTTP\/1\.[01] (\d{3}) /.exec(chunk.toString("latin1"))?.[1];
          resolve(status === undefined ? undefined : Number(status));
          socket.destroy();
        });
        socket.on("error", () => {});
        socket.once("close", () => resolve(undefined));
      }),
    request: async (url, { method, headers, body }) => {
      try {
        const response = await fetch(url, {
          method,
          headers,
          body: (body ?? null) as BodyInit | null,
          signal: AbortSignal.timeout(requestTimeout(body)),
        });
        return { status: response.status, body: await response.text() };
      } catch {
        return undefined;
      }
    },
    download: async (url) => {
      try {
        const response = await fetch(url, { signal: AbortSignal.timeout(DOWNLOAD_MS) });
        return { status: response.status, bytes: new Uint8Array(await response.arrayBuffer()) };
      } catch {
        return undefined;
      }
    },
    connect: (url) =>
      new Promise((resolve) => {
        const socket = new WebSocket(url);
        socket.onopen = () =>
          resolve({
            send: (text) => socket.send(text),
            listen(onMessage, onClose) {
              socket.onmessage = (event) => onMessage(String(event.data));
              socket.onclose = (event) => onClose(event.reason);
            },
            close: () => socket.close(),
          });
        // Before it opens, a close is a refusal: nothing listens, or the server turned the request down.
        socket.onclose = () => resolve(undefined);
      }),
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
    keys: (onKey) => readKeys(process.stdin, onKey),
    now: () => performance.now(),
    exec: (command, args, cwd, env) =>
      new Promise<number>((resolve) => {
        const child = spawn(command, args, { cwd, env: { ...process.env, ...env }, stdio: "inherit" });
        child.on("error", () => resolve(127));
        child.on("close", (code) => resolve(exitStatus(code)));
      }),
    spawn(command, args, cwd, env): Process {
      const child = spawn(command, args, { cwd, env: { ...process.env, ...env }, stdio: ["pipe", "pipe", "inherit"] });
      child.stdin.on("error", ignoreClosedInput);
      return {
        send: (line) => void child.stdin.write(`${line}\n`),
        listen(onLine, onExit) {
          createInterface({ input: child.stdout, crlfDelay: Number.POSITIVE_INFINITY }).on("line", onLine);
          // A program that can't start emits `error`, then `close` too; its exit is reported once (T-1215 F7).
          let exited = false;
          const exit = (code: number) => {
            if (!exited) onExit(code);
            exited = true;
          };
          child.on("error", () => exit(127));
          child.on("close", (code) => exit(exitStatus(code)));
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
    typescriptLib: async (project) => {
      const lib = await typescriptLibDir(project);
      return lib === undefined ? undefined : (file) => readFileSync(join(lib, file), "utf8");
    },
    interrupted: () => new Promise<void>((resolve) => void process.once("SIGINT", () => resolve())),
    out: (line) => void process.stdout.write(`${line}\n`),
    err: (line) => void process.stderr.write(`${line}\n`),
  };
}

/** Where the TypeScript installed for `project` keeps its lib files, if one is. */
export async function typescriptLibDir(project: string): Promise<string | undefined> {
  let typescript: string;
  try {
    typescript = dirname(createRequire(join(project, "package.json")).resolve("typescript/package.json"));
  } catch {
    return undefined;
  }
  const bundled = join(typescript, "lib");
  if (existsSync(join(bundled, "lib.es5.d.ts"))) return bundled;
  // TypeScript 7 keeps them beside its native compiler, in a per-platform package it knows how to find.
  const { default: getExePath } = (await import(pathToFileURL(join(typescript, "lib", "getExePath.js")).href)) as {
    default: (modules: { fs: typeof fs; module: typeof module; path: typeof nodePath; url: typeof url }) => string;
  };
  return dirname(getExePath({ fs, module, path: nodePath, url }));
}

/** A watcher's file name as a `/`-separated path; empty when the platform doesn't name the file. */
export function changedPath(filename: string | null): string {
  return (filename ?? "").replaceAll("\\", "/");
}

/** A program that failed to start or has exited takes no more input; its exit says why, so the write error is dropped. */
export function ignoreClosedInput(): void {}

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

/** What `readKeys` uses of a terminal's input: Node's `process.stdin` when it is a TTY. */
export interface KeyInput {
  isTTY?: boolean;
  setRawMode(raw: boolean): unknown;
  setEncoding(encoding: "utf8"): unknown;
  on(event: "data", listener: (chunk: string) => void): unknown;
  off(event: "data", listener: (chunk: string) => void): unknown;
  resume(): unknown;
  pause(): unknown;
}

/** `Ports.keys` on `input`: each key typed, read in raw mode, until the returned function restores the terminal. */
export function readKeys(input: KeyInput, onKey: (key: string) => void): (() => void) | undefined {
  if (!input.isTTY) return undefined;
  const read = (chunk: string) => {
    for (const key of chunk) onKey(key);
  };
  input.setRawMode(true);
  input.setEncoding("utf8");
  input.on("data", read);
  input.resume();
  return () => {
    input.off("data", read);
    input.setRawMode(false);
    input.pause();
  };
}
