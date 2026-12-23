import { spawn } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import type { Ports, RunResult } from "./ports.ts";

/** Real Ports backed by the process, Node's fs and child_process (Bun implements all three). */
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
    writeText: (path, text) => writeFileSync(path, text),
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
