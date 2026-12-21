import { describe, expect, it } from "vitest";
import { loadConfig } from "../src/config.ts";
import { runCheck, runCoverage, runTests } from "../src/run.ts";
import type { Suite } from "../src/suites.ts";
import { fakePorts } from "./fakes.ts";

const root = "/repo";
const config = loadConfig(undefined);

function suite(name: string, overrides: Partial<Suite> = {}): Suite {
  return {
    name,
    skipReason: () => null,
    test: () => true,
    coverage: () => ({ passed: true, lcov: [] }),
    ...overrides,
  };
}

describe("runTests", () => {
  it("passes when every suite passes", () => {
    const fake = fakePorts();
    expect(runTests({ root, config, ports: fake.ports }, [suite("a"), suite("b")])).toBe(0);
    expect(fake.logs).toEqual(["✓ a tests passed", "✓ b tests passed"]);
  });

  it("runs every suite and fails if any one fails", () => {
    const fake = fakePorts();
    let ranB = false;
    const code = runTests({ root, config, ports: fake.ports }, [
      suite("a", { test: () => false }),
      suite("b", { test: () => ((ranB = true), true) }),
    ]);
    expect(code).toBe(1);
    expect(ranB).toBe(true);
    expect(fake.logs).toEqual(["✗ a tests failed", "✓ b tests passed"]);
  });

  it("logs skipped suites with their reason", () => {
    const fake = fakePorts();
    expect(runTests({ root, config, ports: fake.ports }, [suite("swift", { skipReason: () => "Swift runs on macOS only" })])).toBe(0);
    expect(fake.logs).toEqual(["- swift skipped (Swift runs on macOS only)"]);
  });
});

describe("runCoverage", () => {
  const covered = "SF:/repo/a.ts\nDA:1,1\nend_of_record";
  const uncovered = "SF:/repo/b.rs\nDA:1,1\nBRDA:1,0,0,1\nBRDA:1,0,1,0\nend_of_record";

  it("passes at 100 % and prints the report", () => {
    const fake = fakePorts();
    expect(runCoverage({ root, config, ports: fake.ports }, [suite("ts", { coverage: () => ({ passed: true, lcov: [covered] }) })])).toBe(0);
    expect(fake.logs.at(-1)).toBe("Coverage: PASSED\n  ✓ a.ts  lines 1/1  branches 0/0");
  });

  it("fails on any uncovered branch, merging all suites", () => {
    const fake = fakePorts();
    const code = runCoverage({ root, config, ports: fake.ports }, [
      suite("ts", { coverage: () => ({ passed: true, lcov: [covered] }) }),
      suite("rust", { coverage: () => ({ passed: true, lcov: [uncovered] }) }),
    ]);
    expect(code).toBe(1);
    expect(fake.logs.at(-1)).toContain("✗ b.rs");
  });

  it("fails when a suite's tests fail, and says why", () => {
    const fake = fakePorts();
    const code = runCoverage({ root, config, ports: fake.ports }, [
      suite("ts", { coverage: () => ({ passed: false, lcov: [], error: "no coverage report at coverage/ts/lcov.info" }) }),
      suite("rust", { coverage: () => ({ passed: false, lcov: [] }) }),
    ]);
    expect(code).toBe(1);
    expect(fake.logs).toContain("✗ ts coverage run failed: no coverage report at coverage/ts/lcov.info");
    expect(fake.logs).toContain("✗ rust coverage run failed: tests failed");
  });

  it("skips suites that don't apply", () => {
    const fake = fakePorts();
    expect(runCoverage({ root, config, ports: fake.ports }, [suite("swift", { skipReason: () => "no Swift packages configured" })])).toBe(0);
    expect(fake.logs[0]).toBe("- swift skipped (no Swift packages configured)");
  });

  it("fails on malformed lcov", () => {
    const fake = fakePorts();
    expect(runCoverage({ root, config, ports: fake.ports }, [suite("ts", { coverage: () => ({ passed: true, lcov: ["DA:1,1"] }) })])).toBe(1);
    expect(fake.logs).toContain("✗ ts coverage report is malformed: line 1: DA outside a source file record");
  });

  it("applies the allowlist", () => {
    const fake = fakePorts({
      files: {
        "/repo/coverage-allowlist.md": "| Path | Reason |\n|---|---|\n| `b.rs` | Thin adapter. |",
        "/repo/b.rs": "",
      },
    });
    expect(runCoverage({ root, config, ports: fake.ports }, [suite("rust", { coverage: () => ({ passed: true, lcov: [uncovered] }) })])).toBe(0);
  });

  it("fails on an invalid allowlist even when coverage passes", () => {
    const fake = fakePorts({
      files: { "/repo/coverage-allowlist.md": "| Path | Reason |\n|---|---|\n| `gone.ts` | Removed. |\n| `x.ts` | |" },
    });
    expect(runCoverage({ root, config, ports: fake.ports }, [])).toBe(1);
    expect(fake.logs).toEqual([
      "✗ coverage-allowlist.md line 4: `x.ts` has no reason",
      "✗ coverage-allowlist.md line 3: `gone.ts` matches no file",
      "Coverage: PASSED (no measurable code yet)",
    ]);
  });

  it("applies excludes from the config", () => {
    const fake = fakePorts();
    const generated = "SF:/repo/src/generated/t.ts\nDA:1,0\nend_of_record";
    expect(runCoverage({ root, config, ports: fake.ports }, [suite("ts", { coverage: () => ({ passed: true, lcov: [generated] }) })])).toBe(0);
  });
});

describe("runCheck", () => {
  const files = {
    "/repo/tsconfig.json": "{}",
    "/repo/Cargo.toml": "",
    "/repo/src/a.test.ts": 'it("fine", () => {})',
  };

  it("passes when nothing is skipped and type and cargo checks pass", () => {
    const fake = fakePorts({ files });
    expect(runCheck({ root, config, ports: fake.ports })).toBe(0);
    expect(fake.commandLines()).toEqual(["node /nm/tsc --noEmit -p /repo", "cargo check --workspace --all-targets --quiet"]);
    expect(fake.logs).toEqual(["✓ no skipped or focused tests", "✓ coverage allowlist valid", "✓ typecheck passed", "✓ cargo check passed"]);
  });

  it("fails on a skipped test and reports where", () => {
    const fake = fakePorts({ files: { ...files, "/repo/crates/x/src/lib.rs": "#[test]\n#[" + "ignore]\nfn t() {}" } });
    expect(runCheck({ root, config, ports: fake.ports })).toBe(1);
    expect(fake.logs[0]).toBe("✗ skipped or focused test at crates/x/src/lib.rs:2: #[" + "ignore]");
  });

  it("treats a file deleted between listing and reading as empty", () => {
    const fake = fakePorts({ files });
    const read = fake.ports.readText;
    fake.ports.readText = (path) => (path === "/repo/src/a.test.ts" ? undefined : read(path));
    expect(runCheck({ root, config, ports: fake.ports })).toBe(0);
  });

  it("ignores files in excluded folders", () => {
    const fake = fakePorts({ files: { ...files, "/repo/node_modules/x/a.test.ts": "it." + "only(" } });
    expect(runCheck({ root, config, ports: fake.ports })).toBe(0);
  });

  it("fails on type errors and cargo errors", () => {
    const fake = fakePorts({ files });
    fake.on(() => true, { code: 2, stdout: "" });
    expect(runCheck({ root, config, ports: fake.ports })).toBe(1);
    expect(fake.logs).toContain("✗ typecheck failed");
    expect(fake.logs).toContain("✗ cargo check failed");
  });

  it("fails on an invalid allowlist", () => {
    const fake = fakePorts({ files: { "/repo/coverage-allowlist.md": "| `a` | |" } });
    expect(runCheck({ root, config, ports: fake.ports })).toBe(1);
    expect(fake.logs).toContain("✗ coverage-allowlist.md line 1: `a` has no reason");
  });

  it("skips type and cargo checks when the project has neither", () => {
    const fake = fakePorts();
    expect(runCheck({ root, config, ports: fake.ports })).toBe(0);
    expect(fake.calls).toEqual([]);
  });
});
