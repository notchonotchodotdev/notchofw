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
  run(invocation: Invocation): Promise<number>;
}

export interface Invocation {
  /** The plugin project's root folder. */
  project: string;
  flags: ReadonlySet<string>;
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
  for (const arg of rest) {
    if (!arg.startsWith("-")) return usageError(ports, prefix, `unexpected argument "${arg}".`, `Run ${prefix} --help for its usage.`);
    if (!Object.hasOwn(command.flags, arg)) {
      const hint = closest(arg, Object.keys(command.flags));
      return usageError(ports, prefix, `unknown option "${arg}".${didYouMean(hint)}`, `Run ${prefix} --help to see the options.`);
    }
    flags.add(arg);
  }

  const project = findProject(ports);
  if (project === undefined) {
    ports.err(`${prefix}: not inside a Notcho plugin project: no ${MANIFEST} in ${ports.cwd} or any folder above it.`);
    ports.err("Run it in a plugin's folder, or create a plugin with: bunx create-notcho-app my-plugin");
    return EXIT.failure;
  }
  return command.run({ project, flags });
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
  return [
    `Usage: notcho ${command.name} [options]`,
    "",
    command.summary,
    "",
    "Options:",
    ...table([...Object.entries(command.flags), HELP_LINE]),
  ];
}
