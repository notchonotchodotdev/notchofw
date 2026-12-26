import { dirname, resolve } from "node:path";
import { isObject, parseJson } from "./json.ts";
import type { Context } from "./suites.ts";

/** Lowest mutation score a target may have (spec §3.5). */
export const THRESHOLD = 0.9;

/** Mutants a test caught (or that timed out) versus mutants every test missed. */
export interface Tally {
  detected: number;
  undetected: number;
}

export class ReportError extends Error {
  override name = "ReportError";
}

/** One mutation tool (open for extension: add a target, change nothing else). */
export interface MutationTarget {
  name: string;
  /** Why the target doesn't apply here, or null if it does. */
  skipReason(ctx: Context): string | null;
  /** Throws ReportError when the tool's report is malformed. */
  run(ctx: Context): Tally | { error: string };
}

const parse = (text: string): unknown => {
  const value = parseJson(text);
  if (value === undefined) throw new ReportError("not valid JSON");
  return value;
};

/** Score a Stryker JSON report (mutation-testing-report-schema); errors, ignored and pending mutants don't count. */
export function tallyStryker(text: string): Tally {
  const report = parse(text);
  if (!isObject(report) || !isObject(report.files)) throw new ReportError("no files object");
  const tally = { detected: 0, undetected: 0 };
  for (const [path, file] of Object.entries(report.files)) {
    if (!isObject(file) || !Array.isArray(file.mutants)) throw new ReportError(`${path} has no mutants list`);
    for (const mutant of file.mutants) {
      if (!isObject(mutant) || typeof mutant.status !== "string") throw new ReportError(`${path} has a mutant without a status`);
      if (mutant.status === "Killed" || mutant.status === "Timeout") tally.detected++;
      else if (mutant.status === "Survived" || mutant.status === "NoCoverage") tally.undetected++;
    }
  }
  return tally;
}

/** Score cargo-mutants' outcomes.json; unviable mutants (they don't compile) don't count. */
export function tallyCargoMutants(text: string): Tally {
  const outcomes = parse(text);
  if (!isObject(outcomes)) throw new ReportError("not an object");
  const count = (key: string) => {
    const value = outcomes[key];
    if (!Number.isInteger(value) || (value as number) < 0) throw new ReportError(`${key} is not a count`);
    return value as number;
  };
  return { detected: count("caught") + count("timeout"), undetected: count("missed") };
}

const percent = (n: number) => `${(n * 100).toFixed(1)} %`;

export function judge(name: string, { detected, undetected }: Tally): { passed: boolean; message: string } {
  const total = detected + undetected;
  if (total === 0) return { passed: true, message: `✓ ${name} has no mutants to test` };
  const score = detected / total;
  return score >= THRESHOLD
    ? { passed: true, message: `✓ ${name} mutation score ${percent(score)} (${detected}/${total} mutants killed)` }
    : {
        passed: false,
        message: `✗ ${name} mutation score ${percent(score)} (${detected}/${total} mutants killed; ${THRESHOLD * 100} % required)`,
      };
}

const STRYKER_REPORT = "coverage/mutation/stryker.json";

export const strykerTarget: MutationTarget = {
  name: "stryker",
  skipReason: (ctx) => (ctx.ports.exists(`${ctx.root}/stryker.config.json`) ? null : "no stryker.config.json"),
  run(ctx) {
    ctx.ports.remove(`${ctx.root}/coverage/mutation`);
    const [command, ...args] = ctx.ports.stryker;
    // Vitest's GitHub Actions reporter appends a job summary on each of Stryker's thousands of test
    // runs, past GitHub's 1 MB limit; an empty path turns it off.
    const { code } = ctx.ports.exec(command, [...args, "run", "stryker.config.json"], {
      cwd: ctx.root,
      env: { GITHUB_STEP_SUMMARY: "" },
    });
    if (code !== 0) return { error: `Stryker failed (exit ${code})` };
    const report = ctx.ports.readText(`${ctx.root}/${STRYKER_REPORT}`);
    return report === undefined ? { error: `no report at ${STRYKER_REPORT}` } : tallyStryker(report);
  },
};

const MUTANTS_DIR = "coverage/mutants";
const OUTCOMES = `${MUTANTS_DIR}/mutants.out/outcomes.json`;

/** cargo-mutants on the workspace, with `extra` arguments, into a fresh folder. */
function runCargoMutants(ctx: Context, extra: readonly string[]): Tally | { error: string } {
  ctx.ports.remove(`${ctx.root}/${MUTANTS_DIR}`);
  // cargo-mutants makes its output folder but not the parent, which a fresh checkout (a CI shard) lacks.
  ctx.ports.mkdir(`${ctx.root}/${dirname(MUTANTS_DIR)}`);
  const { code } = ctx.ports.exec("cargo", ["mutants", "--workspace", ...extra, "--output", MUTANTS_DIR], { cwd: ctx.root });
  // 0: all caught, 2: some missed, 3: some timed out. Anything else (4: the unmutated tests fail) is an error.
  if (code !== 0 && code !== 2 && code !== 3) return { error: `cargo-mutants failed (exit ${code})` };
  const outcomes = ctx.ports.readText(`${ctx.root}/${OUTCOMES}`);
  if (outcomes !== undefined) return tallyCargoMutants(outcomes);
  // cargo-mutants writes no outcomes when the workspace has nothing to mutate.
  return code === 0 ? { detected: 0, undetected: 0 } : { error: `no report at ${OUTCOMES}` };
}

export const cargoMutantsTarget: MutationTarget = {
  name: "cargo-mutants",
  skipReason: (ctx) => (ctx.ports.exists(`${ctx.root}/Cargo.toml`) ? null : "no Cargo.toml"),
  run: (ctx) => runCargoMutants(ctx, []),
};

export const TARGETS: readonly MutationTarget[] = [strykerTarget, cargoMutantsTarget];

/** The tally `run` returns, or undefined after logging why there is none. */
function attempt(ctx: Context, name: string, run: () => Tally | { error: string }): Tally | undefined {
  let result: Tally | { error: string };
  try {
    result = run();
  } catch (error) {
    if (!(error instanceof ReportError)) throw error;
    ctx.ports.log(`✗ ${name} mutation report is malformed: ${error.message}`);
    return undefined;
  }
  if ("error" in result) {
    ctx.ports.log(`✗ ${name} mutation run failed: ${result.error}`);
    return undefined;
  }
  return result;
}

/** Logs the verdict on `tally`; 1 if it fails or there is none. */
function verdict(ctx: Context, name: string, tally: Tally | undefined): number {
  if (tally === undefined) return 1;
  const { passed, message } = judge(name, tally);
  ctx.ports.log(message);
  return passed ? 0 : 1;
}

/** Mutation-test every applicable target; 1 if any scores below THRESHOLD or fails to run. */
export function runMutation(ctx: Context, targets: readonly MutationTarget[] = TARGETS): number {
  let failed = 0;
  for (const target of targets) {
    const reason = target.skipReason(ctx);
    if (reason === null)
      failed |= verdict(
        ctx,
        target.name,
        attempt(ctx, target.name, () => target.run(ctx)),
      );
    else ctx.ports.log(`- ${target.name} skipped (${reason})`);
  }
  return failed;
}

/** `mutation [target]`: every target, or only the one named; 2 for a name no target has. */
export function runMutationCommand(ctx: Context, name: string | undefined, targets: readonly MutationTarget[] = TARGETS): number {
  if (name === undefined) return runMutation(ctx, targets);
  const target = targets.find((t) => t.name === name);
  if (target !== undefined) return runMutation(ctx, [target]);
  ctx.ports.log(`✗ no mutation target is named ${name} (${targets.map((t) => t.name).join(", ")})`);
  return 2;
}

/**
 * `mutation-shard <k/N>`: one of N slices of the cargo-mutants run, as the nightly matrix runs it.
 * A slice isn't scored alone (`mutation-score` scores them together), so it fails only when the run does.
 */
/** Seconds each CI shard lets a mutant's tests run (cargo-mutants would pick about 5x the baseline). */
const SHARD_TIMEOUT_S = 20;

export function runMutationShard(ctx: Context, shard: string): number {
  const name = `cargo-mutants shard ${shard}`;
  // A mutant that loops can grow its tests by gigabytes a minute; a fixed timeout (the baseline runs in under 10 s on a
  // runner) stops it before a 16 GB runner runs out of memory and GitHub shuts the job down.
  const tally = attempt(ctx, name, () => runCargoMutants(ctx, ["--shard", shard, "--timeout", String(SHARD_TIMEOUT_S)]));
  if (tally === undefined) return 1;
  ctx.ports.log(`✓ ${name}: ${tally.detected} detected, ${tally.undetected} missed (mutation-score scores the shards together)`);
  return 0;
}

/** `mutation-score <dir>`: scores together the cargo-mutants outcomes in each folder of `dir` (one per shard). */
export function runMutationScore(ctx: Context, dir: string): number {
  const path = resolve(ctx.ports.cwd, dir);
  const name = cargoMutantsTarget.name;
  const sum = (): Tally | { error: string } => {
    const shards = ctx.ports.listDir(path);
    if (shards.length === 0) return { error: `no shard outcomes in ${path}` };
    const total = { detected: 0, undetected: 0 };
    for (const shard of shards) {
      const outcomes = ctx.ports.readText(`${path}/${shard}/outcomes.json`);
      if (outcomes === undefined) return { error: `no report at ${path}/${shard}/outcomes.json` };
      let tally: Tally;
      try {
        tally = tallyCargoMutants(outcomes);
      } catch (error) {
        // tallyCargoMutants throws only ReportErrors.
        throw new ReportError(`${shard}: ${(error as ReportError).message}`);
      }
      total.detected += tally.detected;
      total.undetected += tally.undetected;
    }
    return total;
  };
  return verdict(ctx, name, attempt(ctx, name, sum));
}
