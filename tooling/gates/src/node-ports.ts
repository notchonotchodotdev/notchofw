import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import type { Ports } from "./ports.ts";

/** Folders never scanned: dependencies, build output, VCS data and throwaway fixtures. */
export const IGNORED_DIRS = ["node_modules", "target", ".build", "build", ".git", "coverage", ".fixtures-tmp", ".swiftpm", ".stryker-tmp"];

const require = createRequire(import.meta.url);
const binOf = (pkg: string, bin: string) => {
  const manifest = require.resolve(`${pkg}/package.json`);
  return join(dirname(manifest), (require(manifest) as { bin: Record<string, string> }).bin[bin] as string);
};

const writeLine = (message: string) => void process.stdout.write(`${message}\n`);

/** A process killed by a signal has no exit status; report it as a failure. */
export const exitCode = (status: number | null): number => status ?? 1;

/** Real Ports backed by Node's fs and child_process. */
export function createNodePorts(log: (message: string) => void = writeLine): Ports {
  return {
    cwd: process.cwd(),
    platform: process.platform,
    vitest: [process.execPath, binOf("vitest", "vitest")],
    tsc: [process.execPath, binOf("typescript", "tsc")],
    biome: [process.execPath, binOf("@biomejs/biome", "biome")],
    stryker: [process.execPath, binOf("@stryker-mutator/core", "stryker")],
    exec(command, args, options) {
      const result = spawnSync(command, args, {
        cwd: options.cwd,
        env: { ...process.env, ...options.env },
        encoding: "utf8",
        stdio: options.capture ? ["ignore", "pipe", "inherit"] : "inherit",
        maxBuffer: 256 * 1024 * 1024,
      });
      if (result.error) {
        log(`command not found: ${command}`);
        return { code: 127, stdout: "" };
      }
      return { code: exitCode(result.status), stdout: result.stdout ?? "" };
    },
    readText(path) {
      try {
        return readFileSync(path, "utf8");
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
        throw error;
      }
    },
    readBytes(path) {
      try {
        return readFileSync(path);
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
        throw error;
      }
    },
    exists: existsSync,
    realPath: (path) => realpathSync(path),
    listFiles(root) {
      const files: string[] = [];
      const walk = (dir: string, prefix: string) => {
        for (const entry of readdirSync(dir, { withFileTypes: true })) {
          if (entry.isDirectory()) {
            if (!IGNORED_DIRS.includes(entry.name)) walk(join(dir, entry.name), `${prefix}${entry.name}/`);
          } else files.push(`${prefix}${entry.name}`);
        }
      };
      if (existsSync(root)) walk(root, "");
      return files;
    },
    listDir: (path) => (existsSync(path) ? readdirSync(path) : []),
    writeText: (path, content) => writeFileSync(path, content),
    remove: (path) => rmSync(path, { recursive: true, force: true }),
    mkdir: (path) => void mkdirSync(path, { recursive: true }),
    log,
  };
}
