/** Lines of unchanged text shown around each change, as `diff -u` does. */
const CONTEXT = 3;

type Op = { kind: " " | "-" | "+"; line: string; from: number; to: number };

/** A unified diff of two texts, line by line (`--- from`, `+++ to`, then hunks); empty when they are the same. */
export function unifiedDiff(from: string, to: string, fromName: string, toName: string): string[] {
  const a = from.split("\n");
  const b = to.split("\n");
  // common[i][j]: the length of the longest common subsequence of a[i..] and b[j..].
  const common = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0));
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      const row = common[i] as number[];
      const next = common[i + 1] as number[];
      row[j] = a[i] === b[j] ? (next[j + 1] as number) + 1 : Math.max(next[j] as number, row[j + 1] as number);
    }
  }
  const ops: Op[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    const at = { from: i, to: j };
    if (a[i] === b[j]) {
      ops.push({ kind: " ", line: a[i] as string, ...at });
      i++;
      j++;
    } else if (j === b.length || (i < a.length && (common[i + 1]?.[j] as number) >= (common[i]?.[j + 1] as number))) {
      // Removals before insertions, as diff prints them.
      ops.push({ kind: "-", line: a[i++] as string, ...at });
    } else ops.push({ kind: "+", line: b[j++] as string, ...at });
  }
  const changed = ops.flatMap((op, at) => (op.kind === " " ? [] : [at]));
  if (changed.length === 0) return [];
  const lines = [`--- ${fromName}`, `+++ ${toName}`];
  for (let k = 0; k < changed.length; ) {
    const first = changed[k] as number;
    let last = first;
    // Changes with at most twice the context between them share a hunk.
    while (k < changed.length && (changed[k] as number) - last <= 2 * CONTEXT + 1) last = changed[k++] as number;
    const hunk = ops.slice(Math.max(0, first - CONTEXT), last + CONTEXT + 1);
    const start = hunk[0] as Op;
    const size = (skip: Op["kind"]) => hunk.filter((op) => op.kind !== skip).length;
    lines.push(`@@ -${start.from + 1},${size("+")} +${start.to + 1},${size("-")} @@`, ...hunk.map((op) => op.kind + op.line));
  }
  return lines;
}
