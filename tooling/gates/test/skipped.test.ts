import { describe, expect, it } from "vitest";
import { findSkippedTests } from "../src/skipped.ts";

// Markers are assembled from parts so this file never trips the scanner itself.
const dot = (a: string, b: string) => `${a}.${b}`;

describe("findSkippedTests", () => {
  it.each([
    ["a.test.ts", `${dot("it", "skip")}("x", () => {})`],
    ["a.test.ts", `${dot("it", "only")}("x", () => {})`],
    ["a.test.ts", `${dot("test", "skip")}("x", () => {})`],
    ["a.test.tsx", `${dot("describe", "only")}("x", () => {})`],
    ["a.test.ts", `${dot("it", "todo")}("x")`],
    ["a.test.ts", `${dot("it", "skipIf")}(true)("x", () => {})`],
    ["a.test.ts", `${dot("describe", "runIf")}(false)("x", () => {})`],
    ["a.test.ts", `${"x"}it("x", () => {})`],
    ["a.test.ts", `${"f"}describe("x", () => {})`],
    ["a.test.ts", `${dot("describe", "concurrent")}.skip("x", () => {})`],
    ["a.test.ts", `${dot("it", "concurrent")}.only("x", () => {})`],
    ["a.test.ts", `${dot("test", "sequential")}.only("x", () => {})`],
    ["a.test.ts", `${dot("suite", "skip")}("x", () => {})`],
    ["a.test.ts", `${dot("it", "skip")}.each([1])("x", () => {})`],
    ["lib.rs", `#[${"ignore"}]\nfn t() {}`],
    ["lib.rs", `#[${"ignore"} = "slow"]`],
    ["T.swift", `@Test(${"."}disabled("later")) func t() {}`],
    ["T.swift", `throw ${"XCTSkip"}("no")`],
    ["T.swift", `@Test(${"."}enabled(if: false)) func t() {}`],
    ["a.test.ts", `${"x"}it ("x", () => {})`],
    ["T.swift", `@Test(${"."}disabled ("later")) func t() {}`],
    ["T.swift", `@Test(${"."}enabled (if: false)) func t() {}`],
    ["T.swift", `@Test(${"."}enabled( if: false)) func t() {}`],
  ])("finds a skipped or focused test in %s", (path, content) => {
    expect(findSkippedTests([{ path, content }])).toHaveLength(1);
  });

  it("reports the path, line number and line text", () => {
    const content = `ok\n  ${dot("it", "only")}("focus", () => {})\n`;
    expect(findSkippedTests([{ path: "a.test.ts", content }])).toEqual([
      { path: "a.test.ts", line: 2, text: `${dot("it", "only")}("focus", () => {})` },
    ]);
  });

  it("ignores normal tests and words that only look similar", () => {
    const content = [
      'it("skips nothing", () => {})',
      "const onlyOne = 1;",
      "split.skip_while(x)",
      "item.concurrent.skip(x)",
      "commit.skip()",
      "@Test func enabled() {}",
    ].join("\n");
    expect(
      findSkippedTests([
        { path: "a.test.ts", content },
        { path: "a.rs", content: "#[test]\nfn t() {}" },
      ]),
    ).toEqual([]);
  });

  it("ignores file types it does not know", () => {
    expect(findSkippedTests([{ path: "notes.md", content: `${dot("it", "only")}(` }])).toEqual([]);
  });
});
