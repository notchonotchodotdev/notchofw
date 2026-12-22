import { describe, expect, it } from "vitest";
import { evaluateCoverage, formatReport } from "../src/gate.ts";
import { parseLcov } from "../src/lcov.ts";

const root = "/repo";
const options = { root, excludes: ["**/generated/**"], allowlist: [] as { pattern: string; reason: string; line: number }[] };

describe("evaluateCoverage", () => {
  it("passes when every line and branch is covered", () => {
    const result = evaluateCoverage(parseLcov("SF:/repo/a.rs\nDA:1,1\nBRDA:1,0,0,1\nBRDA:1,0,1,2\nend_of_record"), options);
    expect(result.passed).toBe(true);
    expect(result.files).toEqual([
      {
        path: "a.rs",
        allowlisted: false,
        lines: { total: 1, covered: 1, uncovered: [] },
        branches: { total: 2, covered: 2, uncoveredLines: [] },
      },
    ]);
  });

  it("fails on a single uncovered line, even when the percentage rounds to 100", () => {
    const lines = Array.from({ length: 1000 }, (_, i) => `DA:${i + 1},${i === 0 ? 0 : 1}`).join("\n");
    const result = evaluateCoverage(parseLcov(`SF:/repo/a.ts\n${lines}\nend_of_record`), options);
    expect(result.passed).toBe(false);
    expect(result.files[0]?.lines.uncovered).toEqual([1]);
  });

  it("fails on an uncovered branch when every line is covered", () => {
    const result = evaluateCoverage(parseLcov("SF:/repo/a.rs\nDA:2,1\nBRDA:2,0,0,1\nBRDA:2,0,1,0\nend_of_record"), options);
    expect(result.passed).toBe(false);
    expect(result.files[0]?.branches).toEqual({ total: 2, covered: 1, uncoveredLines: [2] });
  });

  it("lists uncovered lines in order", () => {
    const result = evaluateCoverage(parseLcov("SF:/repo/a.ts\nDA:9,0\nDA:2,0\nDA:5,1\nend_of_record"), options);
    expect(result.files[0]?.lines.uncovered).toEqual([2, 9]);
  });

  it("lists each uncovered branch line once, sorted", () => {
    const result = evaluateCoverage(parseLcov("SF:/repo/a.rs\nBRDA:9,0,0,0\nBRDA:9,0,1,0\nBRDA:3,0,0,0\nend_of_record"), options);
    expect(result.files[0]?.branches.uncoveredLines).toEqual([3, 9]);
  });

  it("excludes files under excluded globs, such as generated code", () => {
    const result = evaluateCoverage(parseLcov("SF:/repo/src/generated/a.ts\nDA:1,0\nend_of_record"), options);
    expect(result.passed).toBe(true);
    expect(result.files).toEqual([]);
  });

  it("ignores files outside the repository root (dependencies, std)", () => {
    const result = evaluateCoverage(parseLcov("SF:/rustc/std/lib.rs\nDA:1,0\nend_of_record"), options);
    expect(result.files).toEqual([]);
  });

  it("does not fail on allowlisted files, but still reports them", () => {
    const result = evaluateCoverage(parseLcov("SF:/repo/src/bin.ts\nDA:1,0\nend_of_record"), {
      ...options,
      allowlist: [{ pattern: "src/bin.ts", reason: "entry", line: 7 }],
    });
    expect(result.passed).toBe(true);
    expect(result.files[0]?.allowlisted).toBe(true);
  });

  it("flags allowlist entries whose files are already fully covered", () => {
    const result = evaluateCoverage(parseLcov("SF:/repo/src/bin.ts\nDA:1,1\nend_of_record"), {
      ...options,
      allowlist: [{ pattern: "src/bin.ts", reason: "entry", line: 7 }],
    });
    expect(result.unneededAllowlist).toEqual(["src/bin.ts"]);
  });

  it("passes with nothing to measure", () => {
    const result = evaluateCoverage(new Map(), options);
    expect(result).toEqual({ passed: true, files: [], unneededAllowlist: [] });
  });

  it("sorts files by path", () => {
    const result = evaluateCoverage(parseLcov("SF:/repo/b.ts\nDA:1,1\nend_of_record\nSF:/repo/a.ts\nDA:1,1\nend_of_record"), options);
    expect(result.files.map((f) => f.path)).toEqual(["a.ts", "b.ts"]);
  });
});

describe("formatReport", () => {
  it("says FAILED when an earlier error makes the results partial", () => {
    const empty = evaluateCoverage(parseLcov(""), options);
    expect(formatReport(empty, true)).toBe("Coverage: FAILED (see the errors above)");
    const complete = evaluateCoverage(parseLcov("SF:/repo/ok.ts\nDA:1,1\nend_of_record"), options);
    expect(formatReport(complete, true)).toBe("Coverage: FAILED (see the errors above)\n  ✓ ok.ts  lines 1/1  branches 0/0");
    expect(formatReport(complete)).toBe("Coverage: PASSED\n  ✓ ok.ts  lines 1/1  branches 0/0");
  });

  it("lists failing files with their uncovered lines and branches", () => {
    const result = evaluateCoverage(
      parseLcov("SF:/repo/a.rs\nDA:1,0\nDA:2,1\nBRDA:2,0,0,0\nend_of_record\nSF:/repo/ok.ts\nDA:1,1\nend_of_record"),
      options,
    );
    expect(formatReport(result)).toBe(
      [
        "Coverage: FAILED (100 % line and branch coverage required)",
        "  ✗ a.rs  lines 1/2 (uncovered: 1)  branches 0/1 (uncovered on lines: 2)",
        "  ✓ ok.ts  lines 1/1  branches 0/0",
      ].join("\n"),
    );
  });

  it("marks allowlisted files and unneeded allowlist entries", () => {
    const result = evaluateCoverage(parseLcov("SF:/repo/x.ts\nDA:1,0\nend_of_record\nSF:/repo/y.ts\nDA:1,1\nend_of_record"), {
      ...options,
      allowlist: [
        { pattern: "x.ts", reason: "r", line: 1 },
        { pattern: "y.ts", reason: "r", line: 2 },
      ],
    });
    expect(formatReport(result)).toBe(
      [
        "Coverage: PASSED",
        "  ~ x.ts  lines 0/1 (uncovered: 1)  branches 0/0  [allowlisted]",
        "  ✓ y.ts  lines 1/1  branches 0/0  [allowlisted]",
        "Warning: allowlist entries no longer needed (fully covered): y.ts",
      ].join("\n"),
    );
  });

  it("says so when there is nothing to measure", () => {
    expect(formatReport({ passed: true, files: [], unneededAllowlist: [] })).toBe("Coverage: PASSED (no measurable code yet)");
  });
});
