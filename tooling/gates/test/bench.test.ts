import { describe, expect, it } from "vitest";
import { runBenchCompare } from "../src/bench.ts";
import { loadConfig } from "../src/config.ts";
import { fakePorts } from "./fakes.ts";

const root = "/repo";
const config = loadConfig(undefined);
const dir = `${root}/target/criterion`;

const change = (point: number, lower: number, upper: number) =>
  JSON.stringify({
    mean: {
      confidence_interval: { confidence_level: 0.95, lower_bound: lower, upper_bound: upper },
      point_estimate: point,
      standard_error: 0.01,
    },
    median: { confidence_interval: { confidence_level: 0.95, lower_bound: 0, upper_bound: 0 }, point_estimate: 0, standard_error: 0 },
  });

const run = (files: Record<string, string>) => {
  const fake = fakePorts({ files: Object.fromEntries(Object.entries(files).map(([path, text]) => [`${dir}/${path}`, text])) });
  return { code: runBenchCompare({ root, config, ports: fake.ports }), logs: fake.logs };
};

describe("runBenchCompare", () => {
  it("passes when nothing was compared", () => {
    expect(run({})).toEqual({
      code: 0,
      logs: ["- no benchmark comparisons in target/criterion (run `cargo bench --workspace --bench '*' -- --baseline-lenient main` first)"],
    });
  });

  it("passes when every benchmark's confidence interval stays under +10 %", () => {
    expect(run({ "sum/change/estimates.json": change(-0.124, -0.135, -0.114), "sum/new/estimates.json": "{}" })).toEqual({
      code: 0,
      logs: ["✓ sum -12.4 % (95 % CI -13.5 % to -11.4 %)"],
    });
  });

  it("ignores noise: a point estimate over +10 % passes while the interval still reaches below it", () => {
    expect(run({ "group/fn/change/estimates.json": change(0.12, 0.08, 0.16) }).code).toBe(0);
  });

  it("fails on a regression whose whole interval is over +10 %, listing benchmarks by name", () => {
    expect(run({ "b/change/estimates.json": change(0, -0.01, 0.01), "a/change/estimates.json": change(0.15, 0.12, 0.18) })).toEqual({
      code: 1,
      logs: [
        "✗ a +15.0 % (95 % CI +12.0 % to +18.0 %) regressed more than 10 %",
        "✓ b +0.0 % (95 % CI -1.0 % to +1.0 %)",
        "Benchmark comparison failed.",
      ],
    });
  });

  it("fails when a result disappears before it is read", () => {
    const fake = fakePorts({ files: { [`${dir}/x/change/estimates.json`]: "" } });
    fake.ports.readText = () => undefined;
    expect(runBenchCompare({ root, config, ports: fake.ports })).toBe(1);
    expect(fake.logs[0]).toBe("✗ x: target/criterion/x/change/estimates.json is malformed");
  });

  it("passes exactly at the limit", () => {
    expect(run({ a: "", "a/change/estimates.json": change(0.11, 0.1, 0.12) }).code).toBe(0);
  });

  it.each([
    ["not JSON", "{"],
    ["null", "null"],
    ["no mean", "{}"],
    ["mean is null", '{"mean":null}'],
    ["no interval", '{"mean":{"point_estimate":0}}'],
    ["interval is null", '{"mean":{"point_estimate":0,"confidence_interval":null}}'],
    ["a bound that is not a number", '{"mean":{"point_estimate":0,"confidence_interval":{"lower_bound":"0","upper_bound":0}}}'],
    ["no upper bound", '{"mean":{"point_estimate":0,"confidence_interval":{"lower_bound":0}}}'],
    ["no point estimate", '{"mean":{"confidence_interval":{"lower_bound":0,"upper_bound":0}}}'],
  ])("fails on a malformed estimate: %s", (_name, text) => {
    expect(run({ "x/change/estimates.json": text })).toEqual({
      code: 1,
      logs: ["✗ x: target/criterion/x/change/estimates.json is malformed", "Benchmark comparison failed."],
    });
  });
});
