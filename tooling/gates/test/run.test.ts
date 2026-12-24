import { describe, expect, it } from "vitest";
import { loadConfig } from "../src/config.ts";
import type { Linter } from "../src/lint.ts";
import { NOTICES_FILE, renderNotices, SHIPPED_TARGETS } from "../src/notices.ts";
import { runCheck, runCoverage, runFormat, runPreCommit, runTests } from "../src/run.ts";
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

/** A fake linter for files ending in `.<name>`; its commands echo what they were asked to check. */
function linter(name: string, overrides: Partial<Linter> = {}): Linter {
  return {
    name,
    matches: (path) => path.endsWith(`.${name}`),
    skipReason: () => null,
    check: (_ctx, files) => [[`${name}-check`, ...(files ?? ["(all)"])]],
    fix: () => [[`${name}-fix`]],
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
      suite("b", {
        test: () => {
          ranB = true;
          return true;
        },
      }),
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
    expect(runCoverage({ root, config, ports: fake.ports }, [suite("ts", { coverage: () => ({ passed: true, lcov: [covered] }) })])).toBe(
      0,
    );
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

  it("says FAILED in the summary when a suite run fails, even if the files it did measure are complete", () => {
    const fake = fakePorts();
    const code = runCoverage({ root, config, ports: fake.ports }, [
      suite("ts", { coverage: () => ({ passed: true, lcov: [covered] }) }),
      suite("rust", { coverage: () => ({ passed: false, lcov: [] }) }),
    ]);
    expect(code).toBe(1);
    expect(fake.logs.at(-1)).toBe("Coverage: FAILED (see the errors above)\n  ✓ a.ts  lines 1/1  branches 0/0");
  });

  it("says FAILED, not 'no measurable code', when the only suite fails", () => {
    const fake = fakePorts();
    runCoverage({ root, config, ports: fake.ports }, [suite("rust", { coverage: () => ({ passed: false, lcov: [] }) })]);
    expect(fake.logs.at(-1)).toBe("Coverage: FAILED (see the errors above)");
  });

  it("says FAILED in the summary when the allowlist is invalid", () => {
    const fake = fakePorts({ files: { "/repo/coverage-allowlist.md": "| Path | Reason |\n|---|---|\n| `gone.ts` | Reason. |" } });
    const code = runCoverage({ root, config, ports: fake.ports }, [suite("ts", { coverage: () => ({ passed: true, lcov: [covered] }) })]);
    expect(code).toBe(1);
    expect(fake.logs.at(-1)).toMatch(/^Coverage: FAILED \(see the errors above\)/);
  });

  it("skips suites that don't apply", () => {
    const fake = fakePorts();
    expect(runCoverage({ root, config, ports: fake.ports }, [suite("swift", { skipReason: () => "no Swift packages configured" })])).toBe(
      0,
    );
    expect(fake.logs[0]).toBe("- swift skipped (no Swift packages configured)");
  });

  it("fails on malformed lcov", () => {
    const fake = fakePorts();
    expect(runCoverage({ root, config, ports: fake.ports }, [suite("ts", { coverage: () => ({ passed: true, lcov: ["DA:1,1"] }) })])).toBe(
      1,
    );
    expect(fake.logs).toContain("✗ ts coverage report is malformed: line 1: DA outside a source file record");
  });

  it("applies the allowlist", () => {
    const fake = fakePorts({
      files: {
        "/repo/coverage-allowlist.md": "| Path | Reason |\n|---|---|\n| `b.rs` | Thin adapter. |",
        "/repo/b.rs": "",
      },
    });
    expect(
      runCoverage({ root, config, ports: fake.ports }, [suite("rust", { coverage: () => ({ passed: true, lcov: [uncovered] }) })]),
    ).toBe(0);
  });

  it("fails on an invalid allowlist even when coverage passes", () => {
    const fake = fakePorts({
      files: { "/repo/coverage-allowlist.md": "| Path | Reason |\n|---|---|\n| `gone.ts` | Removed. |\n| `x.ts` | |" },
    });
    expect(runCoverage({ root, config, ports: fake.ports }, [])).toBe(1);
    expect(fake.logs).toEqual([
      "✗ coverage-allowlist.md line 4: `x.ts` has no reason",
      "✗ coverage-allowlist.md line 3: `gone.ts` matches no file",
      "Coverage: FAILED (see the errors above)",
    ]);
  });

  it("applies excludes from the config", () => {
    const fake = fakePorts();
    const generated = "SF:/repo/src/generated/t.ts\nDA:1,0\nend_of_record";
    expect(runCoverage({ root, config, ports: fake.ports }, [suite("ts", { coverage: () => ({ passed: true, lcov: [generated] }) })])).toBe(
      0,
    );
  });
});

describe("runCheck", () => {
  const files = {
    "/repo/tsconfig.json": "{}",
    "/repo/src/a.test.ts": 'it("fine", () => {})',
  };
  const linters = [linter("ts"), linter("rs")];

  it("passes when nothing is skipped and the type check and every linter pass", () => {
    const fake = fakePorts({ files });
    expect(runCheck({ root, config, ports: fake.ports }, linters)).toBe(0);
    expect(fake.commandLines()).toEqual(["node /nm/tsc --noEmit -p /repo", "ts-check (all)", "rs-check (all)"]);
    expect(fake.calls.every((c) => c.cwd === root)).toBe(true);
    expect(fake.logs).toEqual([
      "✓ no skipped or focused tests",
      "✓ coverage allowlist valid",
      "✓ typecheck passed",
      "✓ ts lint passed",
      "✓ rs lint passed",
    ]);
  });

  it("uses the real linters by default", () => {
    const fake = fakePorts({ files: { "/repo/Cargo.toml": "" } });
    fake.on((c) => c.args[0] === "metadata", { code: 0, stdout: '{"workspace_members":[],"packages":[],"resolve":{"nodes":[]}}' });
    fake.files.set(`/repo/${NOTICES_FILE}`, renderNotices([], fake.ports));
    expect(runCheck({ root, config, ports: fake.ports })).toBe(0);
    expect(fake.commandLines()).toEqual([
      "taplo fmt --check Cargo.toml",
      "taplo lint Cargo.toml",
      ...SHIPPED_TARGETS.map((target) => `cargo metadata --format-version 1 --locked --filter-platform ${target}`),
      "cargo fmt --all --check",
      "cargo clippy --workspace --all-targets --quiet -- -D warnings",
      "cargo clippy --workspace --all-targets --quiet --target-dir /repo/target/loom -- -D warnings",
    ]);
  });

  it("fails on a skipped test and reports where", () => {
    const fake = fakePorts({ files: { ...files, "/repo/crates/x/src/lib.rs": "#[test]\n#[" + "ignore]\nfn t() {}" } });
    expect(runCheck({ root, config, ports: fake.ports }, linters)).toBe(1);
    expect(fake.logs[0]).toBe("✗ skipped or focused test at crates/x/src/lib.rs:2: #[" + "ignore]");
  });

  it("treats a file deleted between listing and reading as empty", () => {
    const fake = fakePorts({ files });
    const read = fake.ports.readText;
    fake.ports.readText = (path) => (path === "/repo/src/a.test.ts" ? undefined : read(path));
    expect(runCheck({ root, config, ports: fake.ports }, linters)).toBe(0);
  });

  it("ignores files in excluded folders", () => {
    const fake = fakePorts({ files: { ...files, "/repo/node_modules/x/a.test.ts": "it." + "only(" } });
    expect(runCheck({ root, config, ports: fake.ports }, linters)).toBe(0);
  });

  it("fails on type errors and on a failing linter, and still runs every check", () => {
    const fake = fakePorts({ files });
    fake.on((c) => c.command !== "rs-check", { code: 2, stdout: "" });
    expect(runCheck({ root, config, ports: fake.ports }, linters)).toBe(1);
    expect(fake.logs).toEqual(expect.arrayContaining(["✗ typecheck failed", "✗ ts lint failed", "✓ rs lint passed"]));
  });

  it("fails a linter when any one of its commands fails, after running them all", () => {
    const two = linter("ts", { check: () => [["first"], ["second"]] });
    const fake = fakePorts();
    fake.on((c) => c.command === "first", { code: 1, stdout: "" });
    expect(runCheck({ root, config, ports: fake.ports }, [two])).toBe(1);
    expect(fake.commandLines()).toEqual(["first", "second"]);
  });

  it("runs in-process steps with the context alongside commands", () => {
    const seen: string[] = [];
    const mixed = linter("ts", {
      check: () => [
        () => true,
        (c) => {
          seen.push(c.root);
          return false;
        },
        ["after"],
      ],
    });
    const fake = fakePorts();
    expect(runCheck({ root, config, ports: fake.ports }, [mixed])).toBe(1);
    expect(seen).toEqual([root]);
    expect(fake.commandLines()).toEqual(["after"]);
    expect(fake.logs).toContain("✗ ts lint failed");
  });

  it("fails on an invalid allowlist", () => {
    const fake = fakePorts({ files: { "/repo/coverage-allowlist.md": "| `a` | |" } });
    expect(runCheck({ root, config, ports: fake.ports }, [])).toBe(1);
    expect(fake.logs).toContain("✗ coverage-allowlist.md line 1: `a` has no reason");
  });

  it("skips the type check and linters that do not apply", () => {
    const fake = fakePorts();
    expect(runCheck({ root, config, ports: fake.ports }, [linter("ts", { skipReason: () => "no config" })])).toBe(0);
    expect(fake.calls).toEqual([]);
    expect(fake.logs).toContain("- ts lint skipped (no config)");
  });
});

describe("runFormat", () => {
  it("runs every applicable linter's fixes from the root", () => {
    const fake = fakePorts();
    const skipped = linter("swift", { skipReason: () => "Swift runs on macOS only" });
    expect(runFormat({ root, config, ports: fake.ports }, [linter("ts"), skipped, linter("rs")])).toBe(0);
    expect(fake.commandLines()).toEqual(["ts-fix", "rs-fix"]);
    expect(fake.calls.every((c) => c.cwd === root)).toBe(true);
    expect(fake.logs).toEqual(["✓ ts formatted", "- swift format skipped (Swift runs on macOS only)", "✓ rs formatted"]);
  });

  it("fails when a fix command fails, after running the rest", () => {
    const fake = fakePorts();
    fake.on((c) => c.command === "ts-fix", { code: 1, stdout: "" });
    expect(runFormat({ root, config, ports: fake.ports }, [linter("ts"), linter("rs")])).toBe(1);
    expect(fake.logs).toEqual(["✗ ts format failed", "✓ rs formatted"]);
  });

  it("uses the real linters by default", () => {
    const fake = fakePorts({ files: { "/repo/biome.json": "{}" } });
    expect(runFormat({ root, config, ports: fake.ports })).toBe(0);
    expect(fake.commandLines()).toEqual(["/nm/biome check --write ."]);
  });
});

describe("runPreCommit", () => {
  const staged = (fake: ReturnType<typeof fakePorts>, paths: string[]) =>
    fake.on((c) => c.command === "git", { code: 0, stdout: paths.map((p) => `${p}\0`).join("") });

  it("asks git for staged files only, without deletions, with renames under their new name", () => {
    const fake = fakePorts();
    staged(fake, []);
    runPreCommit({ root, config, ports: fake.ports }, []);
    expect(fake.calls[0]).toEqual({
      command: "git",
      args: ["diff", "--cached", "--name-only", "--diff-filter=ACMR", "-z"],
      cwd: root,
      capture: true,
    });
  });

  it("passes with nothing staged", () => {
    const fake = fakePorts();
    staged(fake, []);
    expect(runPreCommit({ root, config, ports: fake.ports }, [linter("ts")])).toBe(0);
    expect(fake.commandLines()).toEqual(["git diff --cached --name-only --diff-filter=ACMR -z"]);
    expect(fake.logs).toEqual(["- nothing staged to lint"]);
  });

  it("runs each linter only on its own staged files, and skips linters with none", () => {
    const fake = fakePorts();
    staged(fake, ["a.ts", "dir with space/b.ts", "README.md"]);
    expect(runPreCommit({ root, config, ports: fake.ports }, [linter("ts"), linter("rs")])).toBe(0);
    expect(fake.commandLines().slice(1)).toEqual(["ts-check a.ts dir with space/b.ts"]);
    expect(fake.calls[1]?.args).toEqual(["a.ts", "dir with space/b.ts"]);
    expect(fake.logs).toEqual(["✓ ts lint passed (2 files)", "- rs lint skipped (no staged files)"]);
  });

  it("fails when a linter fails on staged files and says how to fix formatting", () => {
    const fake = fakePorts();
    staged(fake, ["a.ts"]);
    fake.on((c) => c.command === "ts-check", { code: 1, stdout: "" });
    expect(runPreCommit({ root, config, ports: fake.ports }, [linter("ts")])).toBe(1);
    expect(fake.logs).toEqual(["✗ ts lint failed (1 file)", "Run `bun run format` to fix formatting, then stage the changes."]);
  });

  it("skips a linter that does not apply even when its files are staged", () => {
    const fake = fakePorts();
    staged(fake, ["a.swift"]);
    expect(runPreCommit({ root, config, ports: fake.ports }, [linter("swift", { skipReason: () => "Swift runs on macOS only" })])).toBe(0);
    expect(fake.logs).toEqual(["- swift lint skipped (Swift runs on macOS only)"]);
  });

  it("fails when git cannot list the staged files", () => {
    const fake = fakePorts();
    fake.on((c) => c.command === "git", { code: 128, stdout: "" });
    expect(runPreCommit({ root, config, ports: fake.ports }, [linter("ts")])).toBe(1);
    expect(fake.logs).toEqual(["✗ could not list staged files (is this a git repository?)"]);
  });

  it("uses the real linters by default", () => {
    const fake = fakePorts({ files: { "/repo/biome.json": "{}" } });
    staged(fake, ["a.ts"]);
    expect(runPreCommit({ root, config, ports: fake.ports })).toBe(0);
    expect(fake.commandLines()[1]).toBe("/nm/biome check --error-on-warnings --no-errors-on-unmatched --files-ignore-unknown=true a.ts");
  });
});
