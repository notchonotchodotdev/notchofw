import { parseAllowlist, validateAllowlist } from "./allowlist.ts";
import { evaluateCoverage, formatReport } from "./gate.ts";
import { type CoverageReport, type LcovParseError, mergeCoverage, parseLcov } from "./lcov.ts";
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

/** Fast static checks: no skipped/focused tests, a valid allowlist, types, cargo check. */
export function runCheck(ctx: Context): number {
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
    const [command = "", ...args] = ctx.ports.tsc;
    if (ctx.ports.exec(command, [...args, "--noEmit", "-p", ctx.root], { cwd: ctx.root }).code === 0) ctx.ports.log("✓ typecheck passed");
    else fail("typecheck failed");
  }
  if (ctx.ports.exists(`${ctx.root}/Cargo.toml`)) {
    if (ctx.ports.exec("cargo", ["check", "--workspace", "--all-targets", "--quiet"], { cwd: ctx.root }).code === 0) ctx.ports.log("✓ cargo check passed");
    else fail("cargo check failed");
  }
  return failed ? 1 : 0;
}
