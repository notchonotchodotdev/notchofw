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

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null;

const parse = (text: string): unknown => {
  try {
    return JSON.parse(text);
  } catch {
    throw new ReportError("not valid JSON");
  }
};

/** Score a Stryker JSON report (mutation-testing-report-schema); errors, ignored and pending mutants don't count. */
export function tallyStryker(text: string): Tally {
  const report = parse(text);
  if (!isObject(report) || !isObject(report.files) || Array.isArray(report.files)) throw new ReportError("no files object");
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
    const { code } = ctx.ports.exec(command, [...args, "run", "stryker.config.json"], { cwd: ctx.root });
    if (code !== 0) return { error: `Stryker failed (exit ${code})` };
    const report = ctx.ports.readText(`${ctx.root}/${STRYKER_REPORT}`);
    return report === undefined ? { error: `no report at ${STRYKER_REPORT}` } : tallyStryker(report);
  },
};

const MUTANTS_DIR = "coverage/mutants";
const OUTCOMES = `${MUTANTS_DIR}/mutants.out/outcomes.json`;

export const cargoMutantsTarget: MutationTarget = {
  name: "cargo-mutants",
  skipReason: (ctx) => (ctx.ports.exists(`${ctx.root}/Cargo.toml`) ? null : "no Cargo.toml"),
  run(ctx) {
    ctx.ports.remove(`${ctx.root}/${MUTANTS_DIR}`);
    const { code } = ctx.ports.exec("cargo", ["mutants", "--workspace", "--output", MUTANTS_DIR], { cwd: ctx.root });
    // 0: all caught, 2: some missed, 3: some timed out. Anything else (4: the unmutated tests fail) is an error.
    if (code !== 0 && code !== 2 && code !== 3) return { error: `cargo-mutants failed (exit ${code})` };
    const outcomes = ctx.ports.readText(`${ctx.root}/${OUTCOMES}`);
    if (outcomes !== undefined) return tallyCargoMutants(outcomes);
    // cargo-mutants writes no outcomes when the workspace has nothing to mutate.
    return code === 0 ? { detected: 0, undetected: 0 } : { error: `no report at ${OUTCOMES}` };
  },
};

export const TARGETS: readonly MutationTarget[] = [strykerTarget, cargoMutantsTarget];

/** Mutation-test every applicable target; 1 if any scores below THRESHOLD or fails to run. */
export function runMutation(ctx: Context, targets: readonly MutationTarget[] = TARGETS): number {
  let failed = false;
  for (const target of targets) {
    const reason = target.skipReason(ctx);
    if (reason !== null) {
      ctx.ports.log(`- ${target.name} skipped (${reason})`);
      continue;
    }
    let result: Tally | { error: string };
    try {
      result = target.run(ctx);
    } catch (error) {
      if (!(error instanceof ReportError)) throw error;
      failed = true;
      ctx.ports.log(`✗ ${target.name} mutation report is malformed: ${error.message}`);
      continue;
    }
    if ("error" in result) {
      failed = true;
      ctx.ports.log(`✗ ${target.name} mutation run failed: ${result.error}`);
      continue;
    }
    const verdict = judge(target.name, result);
    failed ||= !verdict.passed;
    ctx.ports.log(verdict.message);
  }
  return failed ? 1 : 0;
}
