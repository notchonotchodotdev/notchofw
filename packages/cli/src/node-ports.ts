import { existsSync } from "node:fs";
import type { Ports } from "./ports.ts";

/** Real Ports backed by the process and Node's fs (Bun implements both). */
export function createNodePorts(version: string): Ports {
  return {
    cwd: process.cwd(),
    version,
    exists: existsSync,
    out: (line) => void process.stdout.write(`${line}\n`),
    err: (line) => void process.stderr.write(`${line}\n`),
  };
}
