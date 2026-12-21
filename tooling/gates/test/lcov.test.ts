import { describe, expect, it } from "vitest";
import { LcovParseError, mergeCoverage, parseLcov } from "../src/lcov.ts";

describe("parseLcov", () => {
  it("reads line and branch hits per source file", () => {
    const report = parseLcov(["SF:/repo/a.rs", "DA:1,1", "DA:2,0", "BRDA:2,0,0,1", "BRDA:2,0,1,0", "end_of_record"].join("\n"));
    const a = report.get("/repo/a.rs");
    expect(a?.lines).toEqual(
      new Map([
        [1, 1],
        [2, 0],
      ]),
    );
    expect(a?.branches).toEqual(
      new Map([
        ["2:0:0", 1],
        ["2:0:1", 0],
      ]),
    );
  });

  it("reads multi-digit numbers, checksums and indented lines", () => {
    const report = parseLcov("SF:a.ts\n  DA:12,34,abc\nBRDA:12,34,56,78\nend_of_record\n");
    expect(report.get("a.ts")?.lines.get(12)).toBe(34);
    expect(report.get("a.ts")?.branches.get("12:34:56")).toBe(78);
  });

  it("treats a '-' branch count as not taken", () => {
    const report = parseLcov("SF:a.ts\nBRDA:3,0,0,-\nend_of_record\n");
    expect(report.get("a.ts")?.branches.get("3:0:0")).toBe(0);
  });

  it("accepts CRLF line endings and blank lines", () => {
    const report = parseLcov("SF:a.ts\r\n\r\nDA:1,2\r\nend_of_record\r\n");
    expect(report.get("a.ts")?.lines.get(1)).toBe(2);
  });

  it("merges two records for the same file, keeping the highest hit count", () => {
    const report = parseLcov("SF:a.ts\nDA:1,0\nBRDA:1,0,0,0\nend_of_record\nSF:a.ts\nDA:1,3\nBRDA:1,0,0,2\nend_of_record\n");
    expect(report.get("a.ts")?.lines.get(1)).toBe(3);
    expect(report.get("a.ts")?.branches.get("1:0:0")).toBe(2);
  });

  it("ignores summary and function records it does not need", () => {
    const report = parseLcov("TN:\nSF:a.ts\nFN:1,f\nFNDA:1,f\nFNF:1\nFNH:1\nLF:9\nLH:9\nBRF:0\nBRH:0\nend_of_record\n");
    expect(report.get("a.ts")?.lines.size).toBe(0);
  });

  it("returns an empty report for empty input", () => {
    expect(parseLcov("").size).toBe(0);
  });

  it("closes an unterminated final record", () => {
    expect(parseLcov("SF:a.ts\nDA:1,1").get("a.ts")?.lines.get(1)).toBe(1);
  });

  it.each([
    ["DA:1,1", "outside a source file record"],
    ["SF:a.ts\nDA:x,1", "invalid DA"],
    ["SF:a.ts\nDA:1", "invalid DA"],
    ["SF:a.ts\nDA:-1,1", "invalid DA"],
    ["SF:a.ts\nDA:1,1x", "invalid DA"],
    ["SF:a.ts\nBRDA:x1,0,0,1", "invalid BRDA"],
    ["SF:a.ts\nBRDA:1,0,0,1x", "invalid BRDA"],
    ["SF:a.ts\nBRDA:1,0,0", "invalid BRDA"],
    ["SF:a.ts\nBRDA:1,0,0,x", "invalid BRDA"],
    ["SF:", "empty source file path"],
    ["SF:a.ts\nSF:b.ts", "previous record not ended"],
  ])("rejects malformed input %j", (input, message) => {
    expect(() => parseLcov(input)).toThrow(expect.objectContaining({ name: "LcovParseError" }));
    expect(() => parseLcov(input)).toThrow(LcovParseError);
    expect(() => parseLcov(input)).toThrow(message);
  });

  it("reports the line number of the malformed entry", () => {
    expect(() => parseLcov("SF:a.ts\nDA:1,1\nDA:oops")).toThrow("line 3");
  });
});

describe("mergeCoverage", () => {
  it("combines reports from several tools", () => {
    const merged = mergeCoverage([
      parseLcov("SF:a.ts\nDA:1,0\nend_of_record"),
      parseLcov("SF:a.ts\nDA:1,1\nend_of_record\nSF:b.rs\nDA:1,1\nend_of_record"),
    ]);
    expect(merged.get("a.ts")?.lines.get(1)).toBe(1);
    expect(merged.has("b.rs")).toBe(true);
  });

  it("does not mutate its inputs", () => {
    const first = parseLcov("SF:a.ts\nDA:1,0\nend_of_record");
    mergeCoverage([first, parseLcov("SF:a.ts\nDA:1,5\nend_of_record")]);
    expect(first.get("a.ts")?.lines.get(1)).toBe(0);
  });
});
