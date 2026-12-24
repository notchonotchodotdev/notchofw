import type { Linter } from "./lint.ts";
import type { Context } from "./suites.ts";

/**
 * Keeps the brand lowercase (ADR 0018): “notcho”, even at the start of a sentence, in every file of the repository —
 * docs, the spec, CLI and SDK text, String Catalogs, templates, comments. The capitalized brand as a word of its own is
 * the mistake; a CamelCase identifier that starts with it (`NotchoHostKit`) is another word, and allowed.
 */

/** The capitalized brand, not inside a longer word or identifier. */
const CAPITALIZED = /(?<![\p{L}\p{N}_])Notcho(?![\p{L}\p{N}_])/u;

/** Files that must spell the capitalized brand: this gate and its tests. */
export const BRAND_ALLOWLIST: readonly string[] = ["tooling/gates/src/brand.ts", "tooling/gates/test/brand.test.ts"];

/** The lines (1-based) of `text` that capitalize the brand. */
export function findCapitalized(text: string): number[] {
  return text.split("\n").flatMap((line, index) => (CAPITALIZED.test(line) ? [index + 1] : []));
}

/** What capitalizes the brand, one line each, in `files` or else in every file git tracks. */
export function checkBrand(ctx: Context, files?: readonly string[]): string[] {
  let paths = files;
  if (paths === undefined) {
    const listed = ctx.ports.exec("git", ["ls-files", "-z"], { cwd: ctx.root, capture: true });
    if (listed.code !== 0) return ["could not list the repository's files (git ls-files)"];
    // The list ends with a NUL; the empty name after it would read the root folder.
    paths = listed.stdout.split("\0").filter((path) => path !== "");
  }
  return paths
    .filter((path) => !BRAND_ALLOWLIST.includes(path))
    .flatMap((path) => {
      const text = ctx.ports.readText(`${ctx.root}/${path}`) ?? "";
      // A NUL byte marks a binary file (an image), which has no text to check.
      if (text.includes("\0")) return [];
      return findCapitalized(text).map(
        (line) => `${path}:${line} writes “Notcho”: the brand is lowercase, “notcho”, even at the start of a sentence`,
      );
    });
}

export const brandLinter: Linter = {
  name: "brand",
  matches: () => true,
  skipReason: (ctx) => (ctx.ports.exists(`${ctx.root}/.git`) ? null : "not a git repository"),
  check: (_ctx, files) => [
    (ctx) => {
      const problems = checkBrand(ctx, files);
      for (const problem of problems) ctx.ports.log(`✗ ${problem}`);
      return problems.length === 0;
    },
  ],
  fix: () => [],
};
