import { mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import type { Ports } from "./ports.ts";

/** Real ports on the process and Node's fs (Bun implements both). */
export function createNodePorts(version: string): Ports {
  return {
    cwd: process.cwd(),
    version,
    entries(dir) {
      try {
        return readdirSync(dir);
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
        throw error;
      }
    },
    mkdir: (dir) => void mkdirSync(dir, { recursive: true }),
    writeText(path, text) {
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, text);
    },
    out: (line) => void process.stdout.write(`${line}\n`),
    err: (line) => void process.stderr.write(`${line}\n`),
  };
}
