import { spawn } from "node:child_process";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import type { HostProcess, Ports, RunResult } from "./ports.ts";

/** Ports on Node's fs and child_process, which Bun implements too. */
export function nodePorts(): Ports {
  return {
    env: process.env,
    runtime: process.execPath,
    resolvePackage: (name, from) => {
      try {
        return dirname(createRequire(join(from, "package.json")).resolve(`${name}/package.json`));
      } catch {
        return undefined;
      }
    },
    exists: existsSync,
    readText(path) {
      try {
        return readFileSync(path, "utf8");
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
        throw error;
      }
    },
    list(dir) {
      try {
        return readdirSync(dir);
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code === "ENOENT") return [];
        throw error;
      }
    },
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
    spawn(command, args): HostProcess {
      const child = spawn(command, args, { stdio: ["pipe", "pipe", "pipe"] });
      child.stdin.on("error", ignoreClosedInput);
      let stderr = "";
      child.stderr.on("data", (chunk) => (stderr += chunk));
      return {
        send: (line) => void child.stdin.write(`${line}\n`),
        listen(onLine, onExit) {
          createInterface({ input: child.stdout, crlfDelay: Number.POSITIVE_INFINITY }).on("line", onLine);
          child.on("error", (error) => onExit(127, error.message));
          child.on("close", (code) => onExit(exitStatus(code), stderr));
        },
        close: () => void child.stdin.end(),
      };
    },
  };
}

/** A host that failed to start or has exited takes no more input; its exit says why, so the write error is dropped. */
export function ignoreClosedInput(): void {}

/** A process killed by a signal has no exit status; count it as failed. */
export function exitStatus(code: number | null): number {
  return code ?? 1;
}
