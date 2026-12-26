import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { loadConfig } from "../src/config.ts";
import {
  cargoMutantsTarget,
  judge,
  type MutationTarget,
  ReportError,
  runMutation,
  runMutationCommand,
  runMutationScore,
  runMutationShard,
  strykerTarget,
  tallyCargoMutants,
  tallyStryker,
} from "../src/mutation.ts";
import { fakePorts } from "./fakes.ts";

const root = "/repo";
const config = loadConfig(undefined);

const strykerReport = (...statuses: string[]) =>
  JSON.stringify({ schemaVersion: "2", files: { "a.ts": { mutants: statuses.map((status, id) => ({ id: `${id}`, status })) } } });

const outcomes = (counts: Partial<Record<"caught" | "missed" | "timeout" | "unviable", number>>) =>
  JSON.stringify({ total_mutants: 0, caught: 0, missed: 0, timeout: 0, unviable: 0, success: 0, ...counts });

describe("tallyStryker", () => {
  it("counts killed and timed-out mutants as detected, survived and uncovered as undetected", () => {
    expect(tallyStryker(strykerReport("Killed", "Killed", "Timeout", "Survived", "NoCoverage"))).toEqual({ detected: 3, undetected: 2 });
  });

  it("ignores mutants that never ran a real test (compile errors, runtime errors, ignored, pending)", () => {
    expect(tallyStryker(strykerReport("CompileError", "RuntimeError", "Ignored", "Pending", "Killed"))).toEqual({
      detected: 1,
      undetected: 0,
    });
  });

  it("adds up every file", () => {
    const report = JSON.stringify({
      files: { "a.ts": { mutants: [{ status: "Killed" }] }, "b.ts": { mutants: [{ status: "Survived" }] } },
    });
    expect(tallyStryker(report)).toEqual({ detected: 1, undetected: 1 });
  });

  it.each([
    ["{", "not valid JSON"],
    ["[]", "no files object"],
    ["null", "no files object"],
    ["{}", "no files object"],
    ['{"files":[]}', "no files object"],
    ['{"files":{"a.ts":{}}}', "a.ts has no mutants list"],
    ['{"files":{"a.ts":null}}', "a.ts has no mutants list"],
    ['{"files":{"a.ts":{"mutants":[{}]}}}', "a.ts has a mutant without a status"],
    ['{"files":{"a.ts":{"mutants":[null]}}}', "a.ts has a mutant without a status"],
  ])("rejects the malformed report %s", (text, message) => {
    expect(() => tallyStryker(text)).toThrow(new ReportError(message));
    expect(() => tallyStryker(text)).toThrow(expect.objectContaining({ name: "ReportError" }));
  });
});

describe("tallyCargoMutants", () => {
  it("counts caught and timed-out mutants as detected and missed ones as undetected; unviable mutants don't count", () => {
    expect(tallyCargoMutants(outcomes({ caught: 5, timeout: 1, missed: 2, unviable: 4 }))).toEqual({ detected: 6, undetected: 2 });
  });

  it.each([
    ["{", "not valid JSON"],
    ["3", "not an object"],
    ["null", "not an object"],
    ['{"caught":1,"missed":0}', "timeout is not a count"],
    [outcomes({ caught: -1 }), "caught is not a count"],
    [outcomes({ missed: 0.5 }), "missed is not a count"],
    ['{"caught":"1","missed":0,"timeout":0}', "caught is not a count"],
  ])("rejects the malformed outcomes %s", (text, message) => {
    expect(() => tallyCargoMutants(text)).toThrow(new ReportError(message));
  });
});

describe("judge", () => {
  it("passes at exactly 90 %", () => {
    expect(judge("x", { detected: 9, undetected: 1 })).toEqual({
      passed: true,
      message: "✓ x mutation score 90.0 % (9/10 mutants killed)",
    });
  });

  it("fails when a surviving mutant drops the score below 90 %", () => {
    expect(judge("x", { detected: 8, undetected: 1 })).toEqual({
      passed: false,
      message: "✗ x mutation score 88.9 % (8/9 mutants killed; 90 % required)",
    });
  });

  it("reports a target with no mutants as such and passes", () => {
    expect(judge("x", { detected: 0, undetected: 0 })).toEqual({ passed: true, message: "✓ x has no mutants to test" });
  });
});

describe("strykerTarget", () => {
  const report = `${root}/coverage/mutation/stryker.json`;

  it("is skipped without stryker.config.json", () => {
    expect(strykerTarget.skipReason({ root, config, ports: fakePorts().ports })).toBe("no stryker.config.json");
    expect(
      strykerTarget.skipReason({ root, config, ports: fakePorts({ files: { [`${root}/stryker.config.json`]: "{}" } }).ports }),
    ).toBeNull();
  });

  it("runs Stryker into a fresh report and tallies it", () => {
    const fake = fakePorts({ files: { [report]: "stale" } });
    fake.on(
      (c) => c.args.includes("run"),
      () => {
        fake.files.set(report, strykerReport("Killed", "Survived"));
        return { code: 0, stdout: "" };
      },
    );
    expect(strykerTarget.run({ root, config, ports: fake.ports })).toEqual({ detected: 1, undetected: 1 });
    expect(fake.removed).toEqual([`${root}/coverage/mutation`]);
    // Vitest's GitHub Actions reporter would append a job summary for each of Stryker's test runs.
    expect(fake.calls).toEqual([
      {
        command: "node",
        args: ["/nm/stryker.js", "run", "stryker.config.json"],
        cwd: root,
        capture: false,
        env: { GITHUB_STEP_SUMMARY: "" },
      },
    ]);
  });

  it("fails when Stryker fails", () => {
    const fake = fakePorts();
    fake.on(() => true, { code: 1, stdout: "" });
    expect(strykerTarget.run({ root, config, ports: fake.ports })).toEqual({ error: "Stryker failed (exit 1)" });
  });

  it("fails when Stryker writes no report", () => {
    expect(strykerTarget.run({ root, config, ports: fakePorts().ports })).toEqual({ error: "no report at coverage/mutation/stryker.json" });
  });
});

describe("cargoMutantsTarget", () => {
  const out = `${root}/coverage/mutants/mutants.out/outcomes.json`;
  const runWith = (code: number, written?: string) => {
    const fake = fakePorts({ files: { [out]: "stale" } });
    fake.on(
      () => true,
      () => {
        if (written !== undefined) fake.files.set(out, written);
        return { code, stdout: "" };
      },
    );
    return { fake, result: cargoMutantsTarget.run({ root, config, ports: fake.ports }) };
  };

  it("is skipped without Cargo.toml", () => {
    expect(cargoMutantsTarget.skipReason({ root, config, ports: fakePorts().ports })).toBe("no Cargo.toml");
    expect(cargoMutantsTarget.skipReason({ root, config, ports: fakePorts({ files: { [`${root}/Cargo.toml`]: "" } }).ports })).toBeNull();
  });

  it("runs cargo-mutants on the workspace into a fresh folder", () => {
    const { fake, result } = runWith(0, outcomes({ caught: 3 }));
    expect(result).toEqual({ detected: 3, undetected: 0 });
    expect(fake.removed).toEqual([`${root}/coverage/mutants`]);
    expect(fake.calls).toEqual([
      { command: "cargo", args: ["mutants", "--workspace", "--output", "coverage/mutants"], cwd: root, capture: false },
    ]);
  });

  it.each([2, 3])("tallies the outcomes when mutants were missed or timed out (exit %i)", (code) => {
    expect(runWith(code, outcomes({ caught: 1, missed: 1 })).result).toEqual({ detected: 1, undetected: 1 });
  });

  it("treats a clean exit with no outcomes as no mutants", () => {
    expect(runWith(0).result).toEqual({ detected: 0, undetected: 0 });
  });

  it("fails when missed mutants leave no outcomes", () => {
    expect(runWith(2).result).toEqual({ error: "no report at coverage/mutants/mutants.out/outcomes.json" });
  });

  it("fails when the unmutated tests fail or cargo-mutants errors", () => {
    expect(runWith(4).result).toEqual({ error: "cargo-mutants failed (exit 4)" });
    expect(runWith(1).result).toEqual({ error: "cargo-mutants failed (exit 1)" });
  });
});

describe("runMutation", () => {
  const target = (name: string, overrides: Partial<MutationTarget> = {}): MutationTarget => ({
    name,
    skipReason: () => null,
    run: () => ({ detected: 1, undetected: 0 }),
    ...overrides,
  });

  it("passes when every target meets the threshold, logging skipped ones", () => {
    const fake = fakePorts();
    expect(runMutation({ root, config, ports: fake.ports }, [target("a", { skipReason: () => "nothing" }), target("b")])).toBe(0);
    expect(fake.logs).toEqual(["- a skipped (nothing)", "✓ b mutation score 100.0 % (1/1 mutants killed)"]);
  });

  it("runs every target and fails if one is below the threshold", () => {
    const fake = fakePorts();
    const code = runMutation({ root, config, ports: fake.ports }, [
      target("a", { run: () => ({ detected: 1, undetected: 1 }) }),
      target("b"),
    ]);
    expect(code).toBe(1);
    expect(fake.logs).toEqual([
      "✗ a mutation score 50.0 % (1/2 mutants killed; 90 % required)",
      "✓ b mutation score 100.0 % (1/1 mutants killed)",
    ]);
  });

  it("fails on a target error", () => {
    const fake = fakePorts();
    expect(runMutation({ root, config, ports: fake.ports }, [target("a", { run: () => ({ error: "boom" }) })])).toBe(1);
    expect(fake.logs).toEqual(["✗ a mutation run failed: boom"]);
  });

  it("fails on a malformed report", () => {
    const fake = fakePorts();
    const bad = target("a", {
      run: () => {
        throw new ReportError("bad");
      },
    });
    expect(runMutation({ root, config, ports: fake.ports }, [bad])).toBe(1);
    expect(fake.logs).toEqual(["✗ a mutation report is malformed: bad"]);
  });

  it("lets unexpected errors through", () => {
    const bad = target("a", {
      run: () => {
        throw new TypeError("bug");
      },
    });
    expect(() => runMutation({ root, config, ports: fakePorts().ports }, [bad])).toThrow(TypeError);
  });

  it("defaults to Stryker then cargo-mutants", () => {
    const fake = fakePorts();
    expect(runMutation({ root, config, ports: fake.ports })).toBe(0);
    expect(fake.logs).toEqual(["- stryker skipped (no stryker.config.json)", "- cargo-mutants skipped (no Cargo.toml)"]);
  });
});

describe("runMutationCommand", () => {
  const target = (name: string): MutationTarget => ({ name, skipReason: () => null, run: () => ({ detected: 1, undetected: 0 }) });
  const targets = [target("a"), target("b")];

  it("runs every target without a name", () => {
    const fake = fakePorts();
    expect(runMutationCommand({ root, config, ports: fake.ports }, undefined, targets)).toBe(0);
    expect(fake.logs).toEqual(["✓ a mutation score 100.0 % (1/1 mutants killed)", "✓ b mutation score 100.0 % (1/1 mutants killed)"]);
  });

  it("runs only the target named", () => {
    const fake = fakePorts();
    expect(runMutationCommand({ root, config, ports: fake.ports }, "b", targets)).toBe(0);
    expect(fake.logs).toEqual(["✓ b mutation score 100.0 % (1/1 mutants killed)"]);
  });

  it("is a usage error for a name no target has", () => {
    const fake = fakePorts();
    expect(runMutationCommand({ root, config, ports: fake.ports }, "c", targets)).toBe(2);
    expect(fake.logs).toEqual(["✗ no mutation target is named c (a, b)"]);
  });

  it("knows Stryker and cargo-mutants by default", () => {
    const fake = fakePorts();
    expect(runMutationCommand({ root, config, ports: fake.ports }, "cargo-mutants")).toBe(0);
    expect(fake.logs).toEqual(["- cargo-mutants skipped (no Cargo.toml)"]);
  });
});

describe("runMutationShard", () => {
  const out = `${root}/coverage/mutants/mutants.out/outcomes.json`;
  const shard = (code: number, written?: string) => {
    const fake = fakePorts({ files: { [out]: "stale" } });
    fake.on(
      () => true,
      () => {
        if (written !== undefined) fake.files.set(out, written);
        return { code, stdout: "" };
      },
    );
    return { fake, code: runMutationShard({ root, config, ports: fake.ports }, "3/20") };
  };

  it("runs one shard of the workspace into a fresh folder and passes whatever its score", () => {
    const { fake, code } = shard(2, outcomes({ caught: 1, missed: 3 }));
    expect(code).toBe(0);
    expect(fake.removed).toEqual([`${root}/coverage/mutants`]);
    // cargo-mutants makes the output folder but not its parent, which a fresh checkout lacks.
    expect(fake.made).toEqual([`${root}/coverage`]);
    expect(fake.calls).toEqual([
      {
        command: "cargo",
        args: ["mutants", "--workspace", "--shard", "3/20", "--timeout", "20", "--output", "coverage/mutants"],
        cwd: root,
        capture: false,
      },
    ]);
    expect(fake.logs).toEqual(["✓ cargo-mutants shard 3/20: 1 detected, 3 missed (mutation-score scores the shards together)"]);
  });

  it("passes a shard with nothing to mutate", () => {
    expect(shard(0).code).toBe(0);
  });

  it("fails when the run fails", () => {
    const { fake, code } = shard(4);
    expect(code).toBe(1);
    expect(fake.logs).toEqual(["✗ cargo-mutants shard 3/20 mutation run failed: cargo-mutants failed (exit 4)"]);
  });

  it("fails on malformed outcomes", () => {
    const { fake, code } = shard(2, "{");
    expect(code).toBe(1);
    expect(fake.logs).toEqual(["✗ cargo-mutants shard 3/20 mutation report is malformed: not valid JSON"]);
  });
});

describe("runMutationScore", () => {
  const dir = resolve("/work", "shards");
  const score = (shards: Record<string, string | undefined>) => {
    const files: Record<string, string> = {};
    for (const [name, text] of Object.entries(shards)) if (text !== undefined) files[`${dir}/${name}/outcomes.json`] = text;
    const fake = fakePorts({ cwd: "/work", files, dirs: { [dir]: Object.keys(shards) } });
    return { fake, code: runMutationScore({ root, config, ports: fake.ports }, "shards") };
  };

  it("scores every shard's outcomes together", () => {
    const { fake, code } = score({ a: outcomes({ caught: 8, timeout: 1 }), b: outcomes({ caught: 9, missed: 1, unviable: 5 }) });
    expect(code).toBe(0);
    expect(fake.logs).toEqual(["✓ cargo-mutants mutation score 94.7 % (18/19 mutants killed)"]);
  });

  it("fails when the shards together are below the threshold, though one alone passes", () => {
    const { fake, code } = score({ a: outcomes({ caught: 10 }), b: outcomes({ caught: 1, missed: 2 }) });
    expect(code).toBe(1);
    expect(fake.logs).toEqual(["✗ cargo-mutants mutation score 84.6 % (11/13 mutants killed; 90 % required)"]);
  });

  it("fails without any shard", () => {
    const { fake, code } = score({});
    expect(code).toBe(1);
    expect(fake.logs).toEqual([`✗ cargo-mutants mutation run failed: no shard outcomes in ${dir}`]);
  });

  it("fails when a shard has no outcomes", () => {
    const { fake, code } = score({ a: outcomes({ caught: 1 }), b: undefined });
    expect(code).toBe(1);
    expect(fake.logs).toEqual([`✗ cargo-mutants mutation run failed: no report at ${dir}/b/outcomes.json`]);
  });

  it("fails on a malformed shard", () => {
    const { fake, code } = score({ a: outcomes({ caught: 1 }), b: "[]" });
    expect(code).toBe(1);
    expect(fake.logs).toEqual(["✗ cargo-mutants mutation report is malformed: b: not an object"]);
  });
});
