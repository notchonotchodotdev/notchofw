/**
 * Each value's height, 0 at the bottom to 1 at the top (§10.5): between `min` and `max`, each the values' own lowest
 * or highest when left out, held within them; at the middle when there is no range (one value, or all equal).
 */
export function levels(values: readonly number[], min?: number, max?: number): number[] {
  const low = min ?? Math.min(...values);
  const high = max ?? Math.max(...values);
  return values.map((value) => (high > low ? Math.min(Math.max((value - low) / (high - low), 0), 1) : 0.5));
}

/**
 * The sparkline, bars or a line, in a 1 × 1 box, y down, as SVG paths: the area filled under it (bars, or a line's when `fill`) and
 * the line stroked. A line runs from the first value at the left edge to the last at the right (one value spans the
 * box); bars share the width, a fifth of each one's share left as the gap.
 */
export function sparklinePaths(heights: readonly number[], bar: boolean, fill: boolean): { area: string; line: string } {
  const n = heights.length;
  if (bar) {
    const bars = heights.map((h, i) => `M${(i + 0.1) / n} ${1 - h}H${(i + 0.9) / n}V1H${(i + 0.1) / n}Z`);
    return { area: bars.join(""), line: "" };
  }
  const points = (n === 1 ? [0, 1].map((x) => [x, heights[0]]) : heights.map((h, i) => [i / (n - 1), h])) as [number, number][];
  const line = points.map(([x, h], i) => `${i === 0 ? "M" : "L"}${x} ${1 - h}`).join("");
  return { area: fill && n > 0 ? `M0 1L${line.slice(1)}L1 1Z` : "", line };
}

/** What a screen reader says of the values when the plugin says nothing (§19): the lowest, the highest and the last. */
export function sparklineSummary(values: readonly number[], locale: string): string | undefined {
  if (values.length === 0) return undefined;
  const number = new Intl.NumberFormat(locale);
  const say = (value: number) => number.format(value);
  return `Lowest ${say(Math.min(...values))}, highest ${say(Math.max(...values))}, last ${say(values.at(-1) as number)}`;
}
