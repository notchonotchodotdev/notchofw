import { resolve } from "node:path";
import { ConfigError, loadConfig } from "./config.ts";
import type { Ports } from "./ports.ts";
import { runCheck, runCoverage, runTests } from "./run.ts";
import { SUITES, type Suite } from "./suites.ts";

export const USAGE = [
  "Usage: gates <test|coverage|check> [--root <dir>]",
  "  test      run every test suite (TypeScript, Rust, Swift on macOS)",
  "  coverage  run tests with coverage; fail below 100 % line and branch coverage",
  "  check     no skipped tests, valid allowlist, typecheck, cargo check",
].join("\n");

const COMMANDS = { test: runTests, coverage: runCoverage, check: (ctx: Parameters<typeof runCheck>[0]) => runCheck(ctx) } as const;
type Command = keyof typeof COMMANDS;
const isCommand = (value: string): value is Command => Object.hasOwn(COMMANDS, value);

/** Entry point; returns the process exit code (0 pass, 1 gate failed, 2 usage or config error). */
export function main(argv: readonly string[], ports: Ports, defaultRoot: string, suites: readonly Suite[] = SUITES): number {
  let command: Command | undefined;
  let root = defaultRoot;
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i] as string;
    if (arg === "--help") return (ports.log(USAGE), 0);
    if (arg === "--root" && argv[i + 1] !== undefined) root = resolve(ports.cwd, argv[++i] as string);
    else if (command === undefined && isCommand(arg)) command = arg;
    else return (ports.log(USAGE), 2);
  }
  if (command === undefined) return (ports.log(USAGE), 2);

  try {
    const config = loadConfig(ports.readText(`${root}/gates.config.json`));
    return COMMANDS[command]({ root, config, ports }, suites);
  } catch (error) {
    if (error instanceof ConfigError) return (ports.log(error.message), 2);
    throw error;
  }
}
