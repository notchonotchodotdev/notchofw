import { parse } from "@babel/parser";
import type { File, SourceLocation } from "@babel/types";
import type { Finding } from "./findings.ts";

/** Where a node starts, 1-based. The parser records every node's location. */
export function at(loc: SourceLocation | null | undefined) {
  const { line, column } = (loc as SourceLocation).start;
  return { line, column: column + 1 };
}

/** Parses an ES module (TypeScript and JSX by the file's extension), or says why it doesn't parse. */
export function parseModule(code: string, file: string): File | Finding {
  const plugins: ("typescript" | "jsx")[] = [];
  if (/\.[cm]?tsx?$/.test(file)) plugins.push("typescript");
  if (/\.[jt]sx$/.test(file)) plugins.push("jsx");
  try {
    return parse(code, { sourceType: "module", plugins });
  } catch (e) {
    const { message, loc } = e as SyntaxError & { loc: { line: number; column: number } };
    const reason = message.replace(/ \(\d+:\d+\)$/, "");
    return { level: "error", file, line: loc.line, column: loc.column + 1, message: `not valid JavaScript: ${reason}` };
  }
}
