import type { Context } from "./suites.ts";

/** Largest slowdown allowed against the baseline, as a fraction (spec §3.5). */
export const REGRESSION_LIMIT = 0.1;

const CRITERION = "target/criterion";
const CHANGE = "/change/estimates.json";

interface Change {
  point: number;
  lower: number;
  upper: number;
}

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null;

/** The mean's relative change from criterion's change/estimates.json, or undefined if malformed. */
function readChange(text: string): Change | undefined {
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    // Not JSON: raw stays undefined and fails the shape check below.
  }
  if (!isObject(raw) || !isObject(raw.mean) || !isObject(raw.mean.confidence_interval)) return undefined;
  const { point_estimate: point } = raw.mean;
  const { lower_bound: lower, upper_bound: upper } = raw.mean.confidence_interval;
  return typeof point === "number" && typeof lower === "number" && typeof upper === "number" ? { point, lower, upper } : undefined;
}

const signed = (n: number) => `${n < 0 ? "-" : "+"}${Math.abs(n * 100).toFixed(1)} %`;

/**
 * Compare criterion's results against its saved baseline. A benchmark fails only when its whole
 * 95 % confidence interval sits above the limit, so run-to-run noise doesn't fail the build.
 */
export function runBenchCompare(ctx: Context): number {
  const dir = `${ctx.root}/${CRITERION}`;
  const changes = ctx.ports
    .listFiles(dir)
    .filter((path) => path.endsWith(CHANGE))
    .sort();
  if (changes.length === 0) {
    ctx.ports.log(`- no benchmark comparisons in ${CRITERION} (run \`cargo bench --workspace --bench '*' -- --baseline main\` first)`);
    return 0;
  }
  let failed = false;
  for (const path of changes) {
    const name = path.slice(0, -CHANGE.length);
    const change = readChange(ctx.ports.readText(`${dir}/${path}`) ?? "");
    if (change === undefined) {
      failed = true;
      ctx.ports.log(`✗ ${name}: ${CRITERION}/${path} is malformed`);
      continue;
    }
    const summary = `${name} ${signed(change.point)} (95 % CI ${signed(change.lower)} to ${signed(change.upper)})`;
    if (change.lower > REGRESSION_LIMIT) {
      failed = true;
      ctx.ports.log(`✗ ${summary} regressed more than ${REGRESSION_LIMIT * 100} %`);
    } else ctx.ports.log(`✓ ${summary}`);
  }
  if (failed) ctx.ports.log("Benchmark comparison failed.");
  return failed ? 1 : 0;
}
