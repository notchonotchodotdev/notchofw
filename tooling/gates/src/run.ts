import { parseAllowlist, validateAllowlist } from "./allowlist.ts";
import { evaluateCoverage, formatReport } from "./gate.ts";
import { type CoverageReport, type LcovParseError, mergeCoverage, parseLcov } from "./lcov.ts";
import { LINTERS, type Linter, type Step } from "./lint.ts";
import { matchesAny } from "./paths.ts";
import { findSkippedTests } from "./skipped.ts";
import type { Context, Suite } from "./suites.ts";

const applicable = (ctx: Context, suites: readonly Suite[]) =>
  suites.filter((suite) => {
    const reason = suite.skipReason(ctx);
    if (reason !== null) ctx.ports.log(`- ${suite.name} skipped (${reason})`);
    return reason === null;
  });

/** Allowlist entries plus every problem with the file (bad rows, entries matching nothing). */
function readAllowlist(ctx: Context) {
  const { entries, errors } = parseAllowlist(ctx.ports.readText(`${ctx.root}/coverage-allowlist.md`) ?? "");
  return { entries, errors: [...errors, ...validateAllowlist(entries, ctx.ports.listFiles(ctx.root))] };
}

/** Run every applicable suite's tests; 1 if any failed. */
export function runTests(ctx: Context, suites: readonly Suite[]): number {
  let failed = false;
  for (const suite of applicable(ctx, suites)) {
    const passed = suite.test(ctx);
    failed ||= !passed;
    ctx.ports.log(passed ? `✓ ${suite.name} tests passed` : `✗ ${suite.name} tests failed`);
  }
  return failed ? 1 : 0;
}

/** Measure coverage in every applicable suite and enforce 100 % line and branch coverage. */
export function runCoverage(ctx: Context, suites: readonly Suite[]): number {
  let failed = false;
  const reports: CoverageReport[] = [];
  for (const suite of applicable(ctx, suites)) {
    const result = suite.coverage(ctx);
    if (!result.passed) {
      failed = true;
      ctx.ports.log(`✗ ${suite.name} coverage run failed: ${result.error ?? "tests failed"}`);
      continue;
    }
    try {
      reports.push(...result.lcov.map(parseLcov));
    } catch (error) {
      // parseLcov only throws LcovParseError.
      failed = true;
      ctx.ports.log(`✗ ${suite.name} coverage report is malformed: ${(error as LcovParseError).message}`);
    }
  }
  const allowlist = readAllowlist(ctx);
  for (const message of allowlist.errors) ctx.ports.log(`✗ ${message}`);
  const result = evaluateCoverage(mergeCoverage(reports), { root: ctx.root, excludes: ctx.config.excludes, allowlist: allowlist.entries });
  ctx.ports.log(formatReport(result));
  return failed || allowlist.errors.length > 0 || !result.passed ? 1 : 0;
}

const SOURCE = /\.(?:ts|tsx|rs|swift)$/;

/** Fast static checks: no skipped/focused tests, a valid allowlist, types, then every linter. */
export function runCheck(ctx: Context, linters: readonly Linter[] = LINTERS): number {
  let failed = false;
  const fail = (message: string) => {
    failed = true;
    ctx.ports.log(`✗ ${message}`);
  };

  const sources = ctx.ports
    .listFiles(ctx.root)
    .filter((path) => SOURCE.test(path) && !matchesAny(path, ["**/node_modules/**", "**/.fixtures-tmp/**"]))
    .map((path) => ({ path, content: ctx.ports.readText(`${ctx.root}/${path}`) ?? "" }));
  const skipped = findSkippedTests(sources);
  for (const s of skipped) fail(`skipped or focused test at ${s.path}:${s.line}: ${s.text}`);
  if (skipped.length === 0) ctx.ports.log("✓ no skipped or focused tests");

  const { errors } = readAllowlist(ctx);
  for (const message of errors) fail(message);
  if (errors.length === 0) ctx.ports.log("✓ coverage allowlist valid");

  if (ctx.ports.exists(`${ctx.root}/tsconfig.json`)) {
    const [command, ...args] = ctx.ports.tsc;
    if (ctx.ports.exec(command, [...args, "--noEmit", "-p", ctx.root], { cwd: ctx.root }).code === 0) ctx.ports.log("✓ typecheck passed");
    else fail("typecheck failed");
  }
  for (const linter of applicableLinters(ctx, linters, "lint")) {
    if (runAll(ctx, linter.check(ctx))) ctx.ports.log(`✓ ${linter.name} lint passed`);
    else fail(`${linter.name} lint failed`);
  }
  return failed ? 1 : 0;
}

/** Rewrite the repository into the expected format with every applicable linter's fixes. */
export function runFormat(ctx: Context, linters: readonly Linter[] = LINTERS): number {
  let failed = false;
  for (const linter of applicableLinters(ctx, linters, "format")) {
    const passed = runAll(ctx, linter.fix(ctx));
    failed ||= !passed;
    ctx.ports.log(passed ? `✓ ${linter.name} formatted` : `✗ ${linter.name} format failed`);
  }
  return failed ? 1 : 0;
}

/** The pre-commit hook: lint only staged files, with each linter only when files of its language are staged. */
export function runPreCommit(ctx: Context, linters: readonly Linter[] = LINTERS): number {
  // ACMR leaves out deleted files and lists renames under their new path.
  // shortcut: lints the working-tree copy, so unstaged edits to a staged file are checked too; stash them first if that matters.
  const listed = ctx.ports.exec("git", ["diff", "--cached", "--name-only", "--diff-filter=ACMR", "-z"], { cwd: ctx.root, capture: true });
  if (listed.code !== 0) {
    ctx.ports.log("✗ could not list staged files (is this a git repository?)");
    return 1;
  }
  const staged = listed.stdout.split("\0").filter((path) => path !== "");
  if (staged.length === 0) {
    ctx.ports.log("- nothing staged to lint");
    return 0;
  }
  let failed = false;
  for (const linter of linters) {
    const files = staged.filter((path) => linter.matches(path));
    const reason = files.length === 0 ? "no staged files" : linter.skipReason(ctx);
    if (reason !== null) {
      ctx.ports.log(`- ${linter.name} lint skipped (${reason})`);
      continue;
    }
    const count = `${files.length} file${files.length === 1 ? "" : "s"}`;
    const passed = runAll(ctx, linter.check(ctx, files));
    failed ||= !passed;
    ctx.ports.log(passed ? `✓ ${linter.name} lint passed (${count})` : `✗ ${linter.name} lint failed (${count})`);
  }
  if (failed) ctx.ports.log("Run `bun run format` to fix formatting, then stage the changes.");
  return failed ? 1 : 0;
}

/** Linters that apply, in order; a skipped one is logged where it would have run. */
function* applicableLinters(ctx: Context, linters: readonly Linter[], action: string) {
  for (const linter of linters) {
    const reason = linter.skipReason(ctx);
    if (reason === null) yield linter;
    else ctx.ports.log(`- ${linter.name} ${action} skipped (${reason})`);
  }
}

/** Run every step from the root, even after a failure, so all problems show; true if all passed. */
function runAll(ctx: Context, steps: readonly Step[]): boolean {
  let passed = true;
  for (const step of steps) {
    if (typeof step === "function") passed = step(ctx) && passed;
    else {
      const [command, ...args] = step;
      passed = ctx.ports.exec(command, args, { cwd: ctx.root }).code === 0 && passed;
    }
  }
  return passed;
}
