import { IGNORED_DIRS } from "../src/node-ports.ts";
import type { ExecResult, Ports } from "../src/ports.ts";

export type Call = { command: string; args: string[]; cwd: string; capture: boolean; env?: Record<string, string> };
type Responder = (call: Call) => ExecResult | undefined;

/** In-memory Ports for tests: files, directories and scripted command results. */
export function fakePorts(
  init: {
    files?: Record<string, string>;
    /** Binary files, read only by readBytes. */
    bytes?: Record<string, Uint8Array>;
    dirs?: Record<string, string[]>;
    links?: Record<string, string>;
    platform?: string;
    cwd?: string;
  } = {},
) {
  const files = new Map(Object.entries(init.files ?? {}));
  const dirs = new Map(Object.entries(init.dirs ?? {}));
  const calls: Call[] = [];
  const logs: string[] = [];
  const removed: string[] = [];
  const made: string[] = [];
  const responders: Responder[] = [];

  const ports: Ports = {
    cwd: init.cwd ?? "/",
    platform: init.platform ?? "darwin",
    vitest: ["node", "/nm/vitest.mjs"],
    tsc: ["node", "/nm/tsc"],
    biome: ["/nm/biome"],
    stryker: ["node", "/nm/stryker.js"],
    exec(command, args, options) {
      const call = {
        command,
        args: [...args],
        cwd: options.cwd,
        capture: options.capture ?? false,
        ...(options.env && { env: options.env }),
      };
      calls.push(call);
      for (const respond of responders) {
        const result = respond(call);
        if (result) return result;
      }
      return { code: 0, stdout: "" };
    },
    readText: (path) => files.get(path),
    readBytes: (path) => {
      const text = files.get(path);
      return init.bytes?.[path] ?? (text === undefined ? undefined : new TextEncoder().encode(text));
    },
    exists: (path) => files.has(path) || dirs.has(path),
    realPath: (path) => {
      for (const [link, target] of Object.entries(init.links ?? {})) {
        if (path === link || path.startsWith(`${link}/`)) return target + path.slice(link.length);
      }
      return path;
    },
    listFiles: (root) =>
      [...files.keys()]
        .filter((p) => p.startsWith(`${root}/`))
        .map((p) => p.slice(root.length + 1))
        .filter((p) => !p.split("/").some((part) => IGNORED_DIRS.includes(part))),
    listDir: (path) => dirs.get(path) ?? [],
    writeText: (path, content) => {
      files.set(path, content);
    },
    remove: (path) => {
      removed.push(path);
      for (const key of [...files.keys()]) if (key === path || key.startsWith(`${path}/`)) files.delete(key);
    },
    mkdir: (path) => {
      made.push(path);
    },
    log: (message) => {
      logs.push(message);
    },
  };

  return {
    ports,
    calls,
    logs,
    removed,
    made,
    files,
    /** Answer matching commands; the first responder returning a result wins. */
    on(match: (call: Call) => boolean, result: ExecResult | ((call: Call) => ExecResult)) {
      responders.push((call) => (match(call) ? (typeof result === "function" ? result(call) : result) : undefined));
    },
    commandLines: () => calls.map((c) => [c.command, ...c.args].join(" ")),
  };
}
