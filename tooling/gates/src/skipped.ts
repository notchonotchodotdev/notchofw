export interface SkippedTest {
  path: string;
  line: number;
  text: string;
}

/** Allows a chain of modifiers before the marker (e.g. concurrent, then skip); `suite` is Vitest's alias for `describe`. */
const TS = /\b(?:it|test|describe|suite)(?:\.\w+)*\.(?:skip|only|todo|skipIf|runIf)\b|\b(?:xit|xdescribe|xtest|fit|fdescribe)\s*\(/;
const PATTERNS: Record<string, RegExp> = {
  ts: TS,
  tsx: TS,
  rs: /#\[ignore\b/,
  swift: /\.disabled\s*\(|\.enabled\s*\(\s*if:|\bXCTSkip\b/,
};

/** Skipped or focused tests, which would let a suite pass without running everything. */
export function findSkippedTests(files: readonly { path: string; content: string }[]): SkippedTest[] {
  const found: SkippedTest[] = [];
  for (const { path, content } of files) {
    const pattern = PATTERNS[path.slice(path.lastIndexOf(".") + 1)];
    if (!pattern) continue;
    content.split(/\r?\n/).forEach((text, index) => {
      if (pattern.test(text)) found.push({ path, line: index + 1, text: text.trim() });
    });
  }
  return found;
}
