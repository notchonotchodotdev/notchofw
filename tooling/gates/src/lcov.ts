export interface FileCoverage {
  /** Line number → hit count. */
  lines: Map<number, number>;
  /** "line:block:branch" → times taken. */
  branches: Map<string, number>;
}

export type CoverageReport = Map<string, FileCoverage>;

export class LcovParseError extends Error {
  override name = "LcovParseError";
}

/** DA:<line>,<hits>[,<checksum>] */
const DA = /^(\d+),(\d+)(?:,.*)?$/;
/** BRDA:<line>,<block>,<branch>,<taken|-> */
const BRDA = /^(\d+),(\d+),(\d+),(\d+|-)$/;

/** Parse an lcov tracefile. Multiple records for one file are merged. */
export function parseLcov(text: string): CoverageReport {
  const report: CoverageReport = new Map();
  let current: FileCoverage | undefined;
  const fail = (lineNo: number, message: string): never => {
    throw new LcovParseError(`line ${lineNo}: ${message}`);
  };

  for (const [index, raw] of text.split(/\r?\n/).entries()) {
    const lineNo = index + 1;
    const line = raw.trim();
    const colon = line.indexOf(":");
    const tag = colon === -1 ? line : line.slice(0, colon);
    const value = line.slice(colon + 1);

    if (tag === "SF") {
      if (current) fail(lineNo, "SF found but previous record not ended");
      if (value === "") fail(lineNo, "empty source file path");
      current = report.get(value) ?? { lines: new Map(), branches: new Map() };
      report.set(value, current);
    } else if (tag === "end_of_record") {
      current = undefined;
    } else if (tag === "DA" || tag === "BRDA") {
      if (!current) return fail(lineNo, `${tag} outside a source file record`);
      if (tag === "DA") {
        const match = DA.exec(value) ?? fail(lineNo, `invalid DA entry "${line}"`);
        keepMax(current.lines, Number(match[1]), Number(match[2]));
      } else {
        const match = BRDA.exec(value) ?? fail(lineNo, `invalid BRDA entry "${line}"`);
        keepMax(current.branches, `${match[1]}:${match[2]}:${match[3]}`, match[4] === "-" ? 0 : Number(match[4]));
      }
    }
  }
  return report;
}

function keepMax<K>(map: Map<K, number>, key: K, value: number): void {
  map.set(key, Math.max(map.get(key) ?? 0, value));
}

/** Combine reports from several tools without mutating them. */
export function mergeCoverage(reports: readonly CoverageReport[]): CoverageReport {
  const merged: CoverageReport = new Map();
  for (const report of reports) {
    for (const [file, coverage] of report) {
      const target = merged.get(file) ?? { lines: new Map(), branches: new Map() };
      for (const [line, hits] of coverage.lines) keepMax(target.lines, line, hits);
      for (const [branch, taken] of coverage.branches) keepMax(target.branches, branch, taken);
      merged.set(file, target);
    }
  }
  return merged;
}
