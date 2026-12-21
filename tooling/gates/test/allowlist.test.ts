import { describe, expect, it } from "vitest";
import { parseAllowlist, validateAllowlist } from "../src/allowlist.ts";

const table = (...rows: string[]) =>
  ["# Coverage allowlist", "", "Intro text.", "", "| Path | Reason |", "|---|---|", ...rows, "", "Footer."].join("\n");

describe("parseAllowlist", () => {
  it("reads path and reason from each table row", () => {
    const { entries, errors } = parseAllowlist(table("| `src/bin.ts` | Process entry point. |"));
    expect(errors).toEqual([]);
    expect(entries).toEqual([{ pattern: "src/bin.ts", reason: "Process entry point.", line: 7 }]);
  });

  it("reads several rows, indented or not, ignoring prose that merely ends in a pipe", () => {
    const { entries, errors } = parseAllowlist(table("  | `a.ts` | A. |  ", "| `b.ts` | B. |", "Not a row |", "| :---: | --- |"));
    expect(errors).toEqual([]);
    expect(entries.map((e) => e.pattern)).toEqual(["a.ts", "b.ts"]);
  });

  it("accepts a path with a drive-like segment that is not at the start", () => {
    expect(parseAllowlist(table("| `xa:/b.ts` | Because. |")).errors).toEqual([]);
  });

  it("accepts an allowlist with no rows", () => {
    expect(parseAllowlist(table())).toEqual({ entries: [], errors: [] });
  });

  it("accepts an empty file", () => {
    expect(parseAllowlist("")).toEqual({ entries: [], errors: [] });
  });

  it("rejects a row without a reason", () => {
    const { entries, errors } = parseAllowlist(table("| `src/a.ts` |  |"));
    expect(entries).toEqual([]);
    expect(errors).toEqual(["coverage-allowlist.md line 7: `src/a.ts` has no reason"]);
  });

  it("rejects a row with too few columns", () => {
    expect(parseAllowlist(table("| `src/a.ts` |")).errors[0]).toContain("has no reason");
  });

  it.each(["src/a.ts", "a-", "-a", "x`a.ts`", "`a.ts`x"])("rejects path cell %j not wrapped in backticks", (cell) => {
    expect(parseAllowlist(table(`| ${cell} | Because. |`)).errors).toEqual([
      "coverage-allowlist.md line 7: path must be wrapped in backticks",
    ]);
  });

  it.each(["/abs/a.ts", "../a.ts", "src/../../a.ts", "C:\\a.ts"])("rejects path %j that leaves the repository", (p) => {
    expect(parseAllowlist(table(`| \`${p}\` | Because. |`)).errors[0]).toContain("must be relative to the repository root");
  });

  it("rejects duplicate entries", () => {
    const { entries, errors } = parseAllowlist(table("| `a.ts` | One. |", "| `a.ts` | Two. |"));
    expect(entries).toHaveLength(1);
    expect(errors).toEqual(["coverage-allowlist.md line 8: duplicate entry `a.ts`"]);
  });
});

describe("validateAllowlist", () => {
  const entries = [
    { pattern: "src/bin.ts", reason: "r", line: 7 },
    { pattern: "src/native/**", reason: "r", line: 8 },
    { pattern: "src/gone.ts", reason: "r", line: 9 },
  ];

  it("reports entries that match no file", () => {
    expect(validateAllowlist(entries, ["src/bin.ts", "src/native/panel.swift"])).toEqual([
      "coverage-allowlist.md line 9: `src/gone.ts` matches no file",
    ]);
  });

  it("passes when every entry matches", () => {
    expect(validateAllowlist(entries.slice(0, 2), ["src/bin.ts", "src/native/a.swift"])).toEqual([]);
  });
});
