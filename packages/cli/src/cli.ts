import { resolve } from "node:path";
import type { Ports } from "./ports.ts";
import { findProject, MANIFEST } from "./project.ts";
import { closest } from "./suggest.ts";

/** Exit codes: 0 success, 1 the command failed, 2 the command line was wrong. */
export const EXIT = { ok: 0, failure: 1, usage: 2 } as const;

/** One `notcho` subcommand. Every command runs inside a plugin project. */
export interface Command {
  name: string;
  summary: string;
  /** The boolean flags it takes, e.g. `--json`, each with a one-line description. */
  flags: Readonly<Record<string, string>>;
  /** The arguments it takes besides flags, if any. Without these, an argument is a usage error. */
  operands?: {
    /** How they read in the usage line, e.g. `[paths...]`. */
    usage: string;
    summary: string;
    /** Each names a plugin project (a folder in one), which the command runs in instead of the working directory's. */
    projects?: boolean;
  };
  run(invocation: Invocation): Promise<number>;
}

export interface Invocation {
  /** The plugin project's root folder: the first of `projects`. */
  project: string;
  /** Every project the command runs in: those its operands name, else the working directory's. */
  projects: readonly string[];
  flags: ReadonlySet<string>;
  operands: readonly string[];
}

const HELP_FLAGS = ["-h", "--help"];
const HELP_LINE = ["-h, --help", "show help"] as const;

/** Runs the `notcho` command line and returns its exit code. */
export async function main(argv: readonly string[], commands: readonly Command[], ports: Ports): Promise<number> {
  const [first, ...rest] = argv;
  if (first === undefined || HELP_FLAGS.includes(first)) return print(ports, globalHelp(commands));
  if (first === "--version") return print(ports, [`notcho ${ports.version}`]);
  if (first.startsWith("-")) return usageError(ports, "notcho", `unknown option "${first}".`, "Run notcho --help to see the options.");

  const command = commands.find((c) => c.name === first);
  if (!command) {
    const hint = closest(
      first,
      commands.map((c) => c.name),
    );
    return usageError(ports, "notcho", `unknown command "${first}".${didYouMean(hint)}`, "Run notcho --help to see the commands.");
  }
  if (rest.some((arg) => HELP_FLAGS.includes(arg))) return print(ports, commandHelp(command));

  const prefix = `notcho ${command.name}`;
  const flags = new Set<string>();
  const operands: string[] = [];
  for (const [at, arg] of rest.entries()) {
    if (arg === "--" && command.operands) {
      operands.push(...rest.slice(at + 1));
      break;
    }
    if (!arg.startsWith("-")) {
      if (!command.operands) return usageError(ports, prefix, `unexpected argument "${arg}".`, `Run ${prefix} --help for its usage.`);
      operands.push(arg);
      continue;
    }
    if (!Object.hasOwn(command.flags, arg)) {
      const hint = closest(arg, Object.keys(command.flags));
      return usageError(ports, prefix, `unknown option "${arg}".${didYouMean(hint)}`, `Run ${prefix} --help to see the options.`);
    }
    flags.add(arg);
  }

  const named = command.operands?.projects && operands.length > 0;
  const starts = named ? operands.map((path) => resolve(ports.cwd, path)) : [ports.cwd];
  const projects: string[] = [];
  for (const start of starts) {
    if (named && !ports.exists(start)) {
      ports.err(`${prefix}: ${start} doesn't exist.`);
      return EXIT.failure;
    }
    const project = findProject(start, ports);
    if (project === undefined) {
      ports.err(`${prefix}: not inside a Notcho plugin project: no ${MANIFEST} in ${start} or any folder above it.`);
      ports.err("Run it in a plugin's folder, or create a plugin with: bunx create-notcho-app my-plugin");
      return EXIT.failure;
    }
    projects.push(project);
  }
  return command.run({ project: projects[0] as string, projects, flags, operands });
}

const didYouMean = (hint: string | undefined) => (hint === undefined ? "" : ` Did you mean "${hint}"?`);

function print(ports: Ports, lines: readonly string[]): number {
  for (const line of lines) ports.out(line);
  return EXIT.ok;
}

function usageError(ports: Ports, prefix: string, message: string, hint: string): number {
  ports.err(`${prefix}: ${message}`);
  ports.err(hint);
  return EXIT.usage;
}

/** Two aligned columns. */
function table(rows: readonly (readonly [string, string])[]): string[] {
  const width = Math.max(...rows.map(([left]) => left.length));
  return rows.map(([left, right]) => `  ${left.padEnd(width)}  ${right}`);
}

function globalHelp(commands: readonly Command[]): string[] {
  return [
    "Usage: notcho <command> [options]",
    "",
    "Commands:",
    ...table(commands.map((c) => [c.name, c.summary])),
    "",
    "Options:",
    ...table([HELP_LINE, ["--version", "show the version"]]),
  ];
}

function commandHelp(command: Command): string[] {
  const { operands } = command;
  return [
    `Usage: notcho ${command.name} [options]${operands ? ` ${operands.usage}` : ""}`,
    "",
    command.summary,
    "",
    ...(operands ? ["Arguments:", ...table([[operands.usage, operands.summary]]), ""] : []),
    "Options:",
    ...table([...Object.entries(command.flags), HELP_LINE]),
  ];
}
