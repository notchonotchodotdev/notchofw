import { existsSync, readFileSync } from "node:fs";
import type { Ports } from "./ports.ts";

/** Real Ports backed by the process and Node's fs (Bun implements both). */
export function createNodePorts(version: string): Ports {
  return {
    cwd: process.cwd(),
    version,
    exists: existsSync,
    readText(path) {
      try {
        return readFileSync(path, "utf8");
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
        throw error;
      }
    },
    out: (line) => void process.stdout.write(`${line}\n`),
    err: (line) => void process.stderr.write(`${line}\n`),
  };
}
