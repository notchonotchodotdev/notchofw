import { resolve } from "node:path";
import { runBenchCompare } from "./bench.ts";
import { runChangelog } from "./changelog.ts";
import { runCiChanges, runCiOk } from "./ci.ts";
import { runCommitMsg } from "./commit-msg.ts";
import { ConfigError, loadConfig } from "./config.ts";
import { runMutationCommand, runMutationScore, runMutationShard } from "./mutation.ts";
import { runStaticCrt } from "./pe.ts";
import type { Ports } from "./ports.ts";
import { runStampRelease } from "./release.ts";
import { runCheck, runCoverage, runFormat, runPreCommit, runTests } from "./run.ts";
import { type Context, SUITES, type Suite } from "./suites.ts";

export const USAGE = [
  "Usage: gates <command> [--root <dir>]",
  "  test        run every test suite (TypeScript, Rust, Swift on macOS)",
  "  coverage    run tests with coverage; fail below 100 % line and branch coverage",
  "  check       no skipped tests, valid allowlist, typecheck, lint and format check",
  "  format      rewrite files into the expected format (Biome, rustfmt, swift-format)",
  "  pre-commit  lint and format-check staged files only (the git pre-commit hook)",
  "  mutation [stryker|cargo-mutants]  mutation-test with Stryker and cargo-mutants, or the one named; fail below a 90 % score",
  "  mutation-shard <k/N>  run shard k of N of cargo-mutants (the nightly matrix); fail only if the run does",
  "  mutation-score <dir>  score the cargo-mutants outcomes of every shard folder in <dir> together; fail below 90 %",
  "  bench-compare  fail if a criterion benchmark regressed over 10 % against its baseline",
  "  commit-msg <file>  check a commit message against Conventional Commits (the git commit-msg hook)",
  "  ci-changes <file>  print CI's code and native flags for the changed files listed in <file>",
  "  ci-ok <file>  fail unless every job in <file> (CI's needs as JSON) passed or was skipped",
  "  changelog <version>  print the release notes from the commits since the previous v* tag (the release workflow)",
  "  stamp-release <version>  set every published package.json to the release version (the release workflow)",
  "  static-crt <file>  fail if the Windows executable <file> imports a C runtime DLL (CI's Windows builds)",
].join("\n");

const COMMANDS = {
  test: runTests,
  coverage: runCoverage,
  check: (ctx: Context) => runCheck(ctx),
  format: (ctx: Context) => runFormat(ctx),
  "pre-commit": (ctx: Context) => runPreCommit(ctx),
  mutation: (ctx: Context, _suites: readonly Suite[], [target]: readonly string[]) => runMutationCommand(ctx, target),
  "mutation-shard": (ctx: Context, _suites: readonly Suite[], [shard]: readonly string[]) => runMutationShard(ctx, shard as string),
  "mutation-score": (ctx: Context, _suites: readonly Suite[], [dir]: readonly string[]) => runMutationScore(ctx, dir as string),
  "bench-compare": runBenchCompare,
  "commit-msg": (ctx: Context, _suites: readonly Suite[], [file]: readonly string[]) => runCommitMsg(ctx, file as string),
  "ci-changes": (ctx: Context, _suites: readonly Suite[], [file]: readonly string[]) => runCiChanges(ctx, file as string),
  "ci-ok": (ctx: Context, _suites: readonly Suite[], [file]: readonly string[]) => runCiOk(ctx, file as string),
  changelog: (ctx: Context, _suites: readonly Suite[], [version]: readonly string[]) => runChangelog(ctx, version as string),
  "stamp-release": (ctx: Context, _suites: readonly Suite[], [version]: readonly string[]) => runStampRelease(ctx, version as string),
  "static-crt": (ctx: Context, _suites: readonly Suite[], [file]: readonly string[]) => runStaticCrt(ctx, file as string),
} as const;
/** How many positional arguments each command takes, or the least and most; the rest take none. */
const ARITY: Partial<Record<keyof typeof COMMANDS, number | readonly [number, number]>> = {
  mutation: [0, 1],
  "mutation-shard": 1,
  "mutation-score": 1,
  "commit-msg": 1,
  changelog: 1,
  "ci-changes": 1,
  "ci-ok": 1,
  "stamp-release": 1,
  "static-crt": 1,
};
type Command = keyof typeof COMMANDS;
const isCommand = (value: string): value is Command => Object.hasOwn(COMMANDS, value);

/** Entry point; returns the process exit code (0 pass, 1 gate failed, 2 usage or config error). */
export function main(argv: readonly string[], ports: Ports, defaultRoot: string, suites: readonly Suite[] = SUITES): number {
  const usage = (code: number) => {
    ports.log(USAGE);
    return code;
  };
  let command: Command | undefined;
  let root = defaultRoot;
  const args: string[] = [];
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i] as string;
    if (arg === "--help") return usage(0);
    if (arg === "--root" && argv[i + 1] !== undefined) root = resolve(ports.cwd, argv[++i] as string);
    else if (command === undefined && isCommand(arg)) command = arg;
    else if (command !== undefined && !arg.startsWith("--")) args.push(arg);
    else return usage(2);
  }
  if (command === undefined) return usage(2);
  const arity = ARITY[command] ?? 0;
  const [least, most] = typeof arity === "number" ? [arity, arity] : arity;
  if (args.length < least || args.length > most) return usage(2);

  try {
    const config = loadConfig(ports.readText(`${root}/gates.config.json`));
    return COMMANDS[command]({ root, config, ports }, suites, args);
  } catch (error) {
    if (error instanceof ConfigError) {
      ports.log(error.message);
      return 2;
    }
    throw error;
  }
}
