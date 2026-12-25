import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, it } from "vitest";

// The README shows hello-notch's source beside its screenshots, and links into the repository (T-1910).
const repo = fileURLToPath(new URL("../../..", import.meta.url));
const readme = readFileSync(join(repo, "README.md"), "utf8");

it("shows hello-notch's source as it is", () => {
  const [, shown] = readme.match(/^```tsx\n([\s\S]*?)^```$/m) ?? [];
  expect(shown).toBe(readFileSync(join(repo, "examples/hello-notch/src/index.tsx"), "utf8"));
});

it("links and shows only files that exist", () => {
  const targets = [...readme.matchAll(/\]\(([^)#\s]+)[^)]*\)|src="([^"]+)"/g)]
    .map(([, link, src]) => link ?? src ?? "")
    .filter((target) => !/^[a-z]+:/.test(target));
  expect(targets).toContain("docs/images/simulator-expanded.png");
  expect(targets.filter((target) => !existsSync(join(repo, target)))).toEqual([]);
});
