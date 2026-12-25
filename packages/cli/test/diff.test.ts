import { describe, expect, it } from "vitest";
import { unifiedDiff } from "../src/diff.ts";

const lines = (n: number, from = 1) => Array.from({ length: n }, (_, i) => `line ${from + i}`);
const text = (rows: readonly string[]) => `${rows.join("\n")}\n`;

describe("unifiedDiff", () => {
  it("is empty for the same text", () => {
    expect(unifiedDiff("a\nb\n", "a\nb\n", "mine", "theirs")).toEqual([]);
  });

  it("shows a changed line with three lines of context, removals first", () => {
    const before = lines(9);
    const after = [...before];
    after[4] = "changed";
    expect(unifiedDiff(text(before), text(after), "mine", "theirs")).toEqual([
      "--- mine",
      "+++ theirs",
      "@@ -2,7 +2,7 @@",
      " line 2",
      " line 3",
      " line 4",
      "-line 5",
      "+changed",
      " line 6",
      " line 7",
      " line 8",
    ]);
  });

  it("numbers an insertion at the start and a removal at the end", () => {
    expect(unifiedDiff("a\n", "new\na\n", "x", "y")).toEqual(["--- x", "+++ y", "@@ -1,2 +1,3 @@", "+new", " a", " "]);
    expect(unifiedDiff("a\nb\n", "a\n", "x", "y")).toEqual(["--- x", "+++ y", "@@ -1,3 +1,2 @@", " a", "-b", " "]);
  });

  it("diffs texts without a final newline, and an empty one", () => {
    expect(unifiedDiff("", "a", "x", "y")).toEqual(["--- x", "+++ y", "@@ -1,1 +1,1 @@", "-", "+a"]);
    expect(unifiedDiff("a\nb", "a\nb\nc\nd", "x", "y")).toEqual(["--- x", "+++ y", "@@ -1,2 +1,4 @@", " a", " b", "+c", "+d"]);
    expect(unifiedDiff("a\nb\nc\nd\ne", "e", "x", "y")).toEqual(["--- x", "+++ y", "@@ -1,5 +1,1 @@", "-a", "-b", "-c", "-d", " e"]);
  });

  it("keeps the longest run of common lines", () => {
    expect(unifiedDiff("a\nb\nx", "x\na\nb", "x", "y").slice(3)).toEqual(["+x", " a", " b", "-x"]);
    expect(unifiedDiff("x\na\nb", "a\nb\nx", "x", "y").slice(3)).toEqual(["-x", " a", " b", "+x"]);
  });

  it("joins changes six unchanged lines apart into one hunk, and splits them seven apart", () => {
    const joined = lines(8);
    const joinedAfter = ["first", ...joined.slice(1, 7), "last"];
    expect(unifiedDiff(text(joined), text(joinedAfter), "x", "y").filter((l) => l.startsWith("@@"))).toEqual(["@@ -1,9 +1,9 @@"]);

    const split = lines(9);
    const splitAfter = ["first", ...split.slice(1, 8), "last"];
    expect(unifiedDiff(text(split), text(splitAfter), "x", "y").filter((l) => l.startsWith("@@"))).toEqual([
      "@@ -1,4 +1,4 @@",
      "@@ -6,5 +6,5 @@",
    ]);
  });

  it("numbers each hunk from its first line on both sides", () => {
    const before = lines(10);
    const after = [...before.slice(0, 5), "added", ...before.slice(5)];
    expect(unifiedDiff(text(before), text(after), "x", "y")[2]).toBe("@@ -3,6 +3,7 @@");
    expect(unifiedDiff(text(after), text(before), "x", "y")[2]).toBe("@@ -3,7 +3,6 @@");
    expect(unifiedDiff("", "a\n", "x", "y")[2]).toBe("@@ -1,1 +1,2 @@");
  });
});
