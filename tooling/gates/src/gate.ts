import type { AllowlistEntry } from "./allowlist.ts";
import type { CoverageReport } from "./lcov.ts";
import { matchesAny, relativeToRoot } from "./paths.ts";

export interface FileResult {
  path: string;
  allowlisted: boolean;
  lines: { total: number; covered: number; uncovered: number[] };
  branches: { total: number; covered: number; uncoveredLines: number[] };
}

export interface GateResult {
  passed: boolean;
  files: FileResult[];
  /** Allowlisted files that are fully covered anyway. */
  unneededAllowlist: string[];
}

export interface GateOptions {
  root: string;
  excludes: readonly string[];
  allowlist: readonly AllowlistEntry[];
}

const isComplete = (f: FileResult) => f.lines.covered === f.lines.total && f.branches.covered === f.branches.total;

/** 100 % line and branch coverage for every measured, non-excluded, non-allowlisted file. */
export function evaluateCoverage(report: CoverageReport, options: GateOptions): GateResult {
  const patterns = options.allowlist.map((e) => e.pattern);
  const files: FileResult[] = [];
  for (const [file, coverage] of report) {
    const path = relativeToRoot(file, options.root);
    if (path === null || matchesAny(path, options.excludes)) continue;
    const uncovered = [...coverage.lines].filter(([, hits]) => hits === 0).map(([line]) => line);
    const missedBranches = [...coverage.branches].filter(([, taken]) => taken === 0);
    files.push({
      path,
      allowlisted: matchesAny(path, patterns),
      lines: { total: coverage.lines.size, covered: coverage.lines.size - uncovered.length, uncovered: uncovered.sort((a, b) => a - b) },
      branches: {
        total: coverage.branches.size,
        covered: coverage.branches.size - missedBranches.length,
        uncoveredLines: [...new Set(missedBranches.map(([key]) => Number(key.split(":")[0])))].sort((a, b) => a - b),
      },
    });
  }
  files.sort((a, b) => a.path.localeCompare(b.path));
  return {
    passed: files.every((f) => f.allowlisted || isComplete(f)),
    files,
    unneededAllowlist: files.filter((f) => f.allowlisted && isComplete(f)).map((f) => f.path),
  };
}

/** `erroredEarlier`: a suite run or the allowlist already failed, so the files listed are not the whole story. */
export function formatReport(result: GateResult, erroredEarlier = false): string {
  const header = erroredEarlier
    ? "Coverage: FAILED (see the errors above)"
    : result.files.length === 0
      ? "Coverage: PASSED (no measurable code yet)"
      : result.passed
        ? "Coverage: PASSED"
        : "Coverage: FAILED (100 % line and branch coverage required)";
  const lines = [header];
  for (const f of result.files) {
    const mark = isComplete(f) ? "✓" : f.allowlisted ? "~" : "✗";
    const lineText = `lines ${f.lines.covered}/${f.lines.total}${f.lines.uncovered.length ? ` (uncovered: ${f.lines.uncovered.join(", ")})` : ""}`;
    const branchText = `branches ${f.branches.covered}/${f.branches.total}${
      f.branches.uncoveredLines.length ? ` (uncovered on lines: ${f.branches.uncoveredLines.join(", ")})` : ""
    }`;
    lines.push(`  ${mark} ${f.path}  ${lineText}  ${branchText}${f.allowlisted ? "  [allowlisted]" : ""}`);
  }
  if (result.unneededAllowlist.length) {
    lines.push(`Warning: allowlist entries no longer needed (fully covered): ${result.unneededAllowlist.join(", ")}`);
  }
  return lines.join("\n");
}
