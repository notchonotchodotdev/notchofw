import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

// docs/security-tests.md maps every §13 attack to its tests; this keeps the table from rotting.
const root = fileURLToPath(new URL("../../../", import.meta.url));
const table = readFileSync(`${root}docs/security-tests.md`, "utf8");
const named = [...table.matchAll(/`([^`\s]+\.(?:rs|swift))::(\w+)`/g)].map(([, path, name]) => ({
  path,
  name,
}));

describe("docs/security-tests.md", () => {
  it("names tests", () => {
    expect(named.length).toBeGreaterThan(100);
  });

  it.each(named)("$path::$name exists", ({ path, name }) => {
    expect(existsSync(`${root}${path}`), path).toBe(true);
    expect(readFileSync(`${root}${path}`, "utf8")).toMatch(new RegExp(`\\b(?:fn|func) ${name}\\(`));
  });
});
