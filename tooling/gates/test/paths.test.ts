import { describe, expect, it } from "vitest";
import { matchesAny, relativeToRoot, toPosix } from "../src/paths.ts";

describe("toPosix", () => {
  it.skip("turns Windows separators into forward slashes", () => {
    expect(toPosix("a\\b\\c.ts")).toBe("a/b/c.ts");
  });
});

describe("relativeToRoot", () => {
  it("returns a forward-slash path relative to the root", () => {
    expect(relativeToRoot("/repo/with space/src/a.ts", "/repo/with space")).toBe("src/a.ts");
  });

  it("accepts paths that are already relative to the root", () => {
    expect(relativeToRoot("src/a.ts", "/repo")).toBe("src/a.ts");
  });

  it("returns null for files outside the root", () => {
    expect(relativeToRoot("/elsewhere/a.rs", "/repo")).toBeNull();
    expect(relativeToRoot("/repo-other/a.rs", "/repo")).toBeNull();
  });

  it("returns null for the root itself", () => {
    expect(relativeToRoot("/repo", "/repo")).toBeNull();
  });
});

describe("matchesAny", () => {
  it("matches globs against forward-slash paths", () => {
    expect(matchesAny("crates/x/src/generated/a.rs", ["**/generated/**"])).toBe(true);
    expect(matchesAny("crates/x/src/a.rs", ["**/generated/**"])).toBe(false);
  });

  it("matches exact paths", () => {
    expect(matchesAny("tooling/gates/src/bin.ts", ["tooling/gates/src/bin.ts"])).toBe(true);
  });

  it("matches Windows-style input", () => {
    expect(matchesAny("a\\generated\\b.ts", ["**/generated/**"])).toBe(true);
  });

  it("is false for an empty pattern list", () => {
    expect(matchesAny("a.ts", [])).toBe(false);
  });
});
