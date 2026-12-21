import { isAbsolute } from "node:path";
import { matchesAny } from "./paths.ts";

export interface AllowlistEntry {
  pattern: string;
  reason: string;
  line: number;
}

const FILE = "coverage-allowlist.md";

/** Read `| \`path\` | reason |` rows from the allowlist's markdown table. */
export function parseAllowlist(markdown: string): { entries: AllowlistEntry[]; errors: string[] } {
  const entries: AllowlistEntry[] = [];
  const errors: string[] = [];
  for (const [index, raw] of markdown.split(/\r?\n/).entries()) {
    const line = index + 1;
    const text = raw.trim();
    if (!text.startsWith("|")) continue;
    const cells = text
      .replace(/^\||\|$/g, "")
      .split("|")
      .map((c) => c.trim());
    const [pathCell = "", reason = ""] = cells;
    if (pathCell === "Path" || /^:?-+:?$/.test(pathCell)) continue;
    const match = /^`([^`]+)`$/.exec(pathCell);
    if (!match?.[1]) {
      errors.push(`${FILE} line ${line}: path must be wrapped in backticks`);
      continue;
    }
    const pattern = match[1];
    if (isAbsolute(pattern) || /^[a-zA-Z]:[\\/]/.test(pattern) || pattern.split(/[\\/]/).includes("..")) {
      errors.push(`${FILE} line ${line}: \`${pattern}\` must be relative to the repository root`);
      continue;
    }
    if (reason === "") {
      errors.push(`${FILE} line ${line}: \`${pattern}\` has no reason`);
      continue;
    }
    if (entries.some((e) => e.pattern === pattern)) {
      errors.push(`${FILE} line ${line}: duplicate entry \`${pattern}\``);
      continue;
    }
    entries.push({ pattern, reason, line });
  }
  return { entries, errors };
}

/** Errors for entries that match none of the repository's files. */
export function validateAllowlist(entries: readonly AllowlistEntry[], files: readonly string[]): string[] {
  return entries
    .filter((entry) => !files.some((file) => matchesAny(file, [entry.pattern])))
    .map((entry) => `${FILE} line ${entry.line}: \`${entry.pattern}\` matches no file`);
}
