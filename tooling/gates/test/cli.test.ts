import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { main, USAGE } from "../src/cli.ts";
import type { Suite } from "../src/suites.ts";
import { fakePorts } from "./fakes.ts";

const passing: Suite = { name: "ts", skipReason: () => null, test: () => true, coverage: () => ({ passed: true, lcov: [] }) };
const failing: Suite = { ...passing, test: () => false };

describe("main", () => {
  it("runs tests against the default root", () => {
    const fake = fakePorts();
    expect(main(["test"], fake.ports, "/repo", [passing])).toBe(0);
    expect(fake.logs).toEqual(["✓ ts tests passed"]);
  });

  it("returns 1 when tests fail", () => {
    expect(main(["test"], fakePorts().ports, "/repo", [failing])).toBe(1);
  });

  it("runs coverage", () => {
    const fake = fakePorts();
    expect(main(["coverage"], fake.ports, "/repo", [passing])).toBe(0);
    expect(fake.logs.at(-1)).toBe("Coverage: PASSED (no measurable code yet)");
  });

  it("runs check", () => {
    const fake = fakePorts();
    expect(main(["check"], fake.ports, "/repo", [passing])).toBe(0);
  });

  it("runs format", () => {
    const fake = fakePorts({ files: { "/repo/biome.json": "{}" } });
    expect(main(["format"], fake.ports, "/repo", [passing])).toBe(0);
    expect(fake.commandLines()).toEqual(["/nm/biome check --write ."]);
  });

  it("runs pre-commit", () => {
    const fake = fakePorts();
    expect(main(["pre-commit"], fake.ports, "/repo", [passing])).toBe(0);
    expect(fake.commandLines()).toEqual(["git diff --cached --name-only --diff-filter=ACMR -z"]);
  });

  it("runs mutation", () => {
    const fake = fakePorts();
    expect(main(["mutation"], fake.ports, "/repo", [passing])).toBe(0);
    expect(fake.logs).toEqual(["- stryker skipped (no stryker.config.json)", "- cargo-mutants skipped (no Cargo.toml)"]);
  });

  it("runs one mutation target", () => {
    const fake = fakePorts();
    expect(main(["mutation", "stryker"], fake.ports, "/repo", [passing])).toBe(0);
    expect(fake.logs).toEqual(["- stryker skipped (no stryker.config.json)"]);
    expect(main(["mutation", "nope"], fake.ports, "/repo", [passing])).toBe(2);
  });

  it("runs mutation-shard with the given shard", () => {
    const fake = fakePorts();
    fake.on(() => true, { code: 0, stdout: "" });
    expect(main(["mutation-shard", "0/2"], fake.ports, "/repo", [passing])).toBe(0);
    expect(fake.commandLines()).toEqual(["cargo mutants --workspace --shard 0/2 --timeout 20 --output coverage/mutants"]);
  });

  it("runs mutation-score on the given folder", () => {
    const fake = fakePorts({ cwd: "/work" });
    expect(main(["mutation-score", "shards"], fake.ports, "/repo", [passing])).toBe(1);
    expect(fake.logs).toEqual([`✗ cargo-mutants mutation run failed: no shard outcomes in ${resolve("/work", "shards")}`]);
  });

  it("runs bench-compare", () => {
    const fake = fakePorts();
    expect(main(["bench-compare"], fake.ports, "/repo", [passing])).toBe(0);
    expect(fake.logs[0]).toMatch(/^- no benchmark comparisons/);
  });

  it("runs commit-msg on the given message file", () => {
    const file = resolve("/work", "msg");
    const fake = fakePorts({ cwd: "/work", files: { [file]: "bad\n" } });
    expect(main(["commit-msg", "msg", "--root", "/repo"], fake.ports, "/repo", [passing])).toBe(1);
    expect(fake.logs[0]).toMatch(/^✗ commit message: /);
    fake.files.set(file, "feat: x\n");
    expect(main(["commit-msg", "msg"], fake.ports, "/repo", [passing])).toBe(0);
  });

  it("runs ci-changes and ci-ok on the given files", () => {
    const fake = fakePorts({ cwd: "/work", files: { [resolve("/work", "files")]: "docs/a.md\n", [resolve("/work", "needs")]: "{}" } });
    expect(main(["ci-changes", "files"], fake.ports, "/repo", [passing])).toBe(0);
    expect(main(["ci-ok", "needs"], fake.ports, "/repo", [passing])).toBe(1);
    expect(fake.logs).toEqual(["code=false", "native=false", "✗ changes: missing"]);
  });

  it("runs changelog with the given version", () => {
    const fake = fakePorts();
    expect(main(["changelog", "1.0.0"], fake.ports, "/repo", [passing])).toBe(0);
    expect(fake.logs).toEqual(["## notcho 1.0.0\n\nNo user-facing changes.\n"]);
  });

  it("runs stamp-release with the given version", () => {
    const fake = fakePorts();
    expect(main(["stamp-release", "1.0.0", "--root", "/repo"], fake.ports, "/repo", [passing])).toBe(1);
    expect(fake.logs).toEqual([`✗ ${resolve("/repo")}/packaging/npm/darwin-arm64/package.json is missing`]);
  });

  it("runs static-crt with the given file", () => {
    const fake = fakePorts({ cwd: "/work" });
    expect(main(["static-crt", "notcho.exe"], fake.ports, "/repo", [passing])).toBe(1);
    expect(fake.logs).toEqual([`✗ ${resolve("/work", "notcho.exe")} doesn't exist`]);
  });

  it.each([
    [["ci-changes"]],
    [["ci-ok"]],
    [["commit-msg"]],
    [["stamp-release"]],
    [["static-crt"]],
    [["changelog"]],
    [["commit-msg", "a", "b"]],
    [["msg", "commit-msg"]],
    [["commit-msg", "--verbose"]],
    [["test", "coverage"]],
    [["mutation", "stryker", "cargo-mutants"]],
    [["mutation-shard"]],
    [["mutation-score"]],
    [["mutation-score", "a", "b"]],
  ])("returns 2 for the wrong arguments: %j", (argv) => {
    const fake = fakePorts();
    expect(main(argv, fake.ports, "/repo", [passing])).toBe(2);
    expect(fake.logs).toEqual([USAGE]);
  });

  it("lists every command in the usage text", () => {
    expect(USAGE).toMatch(/^Usage: gates <command> \[--root <dir>\]\n/);
    for (const command of [
      "test",
      "coverage",
      "check",
      "format",
      "pre-commit",
      "mutation",
      "mutation-shard",
      "mutation-score",
      "bench-compare",
      "commit-msg",
      "ci-changes",
      "ci-ok",
      "changelog",
      "stamp-release",
      "static-crt",
    ])
      expect(USAGE).toMatch(new RegExp(`^  ${command} `, "m"));
  });

  it("uses --root, resolved against the working directory", () => {
    const root = resolve("/work dir", "fixture/a b"); // native form: drive letter and backslashes on Windows
    const fake = fakePorts({ cwd: "/work dir", files: { [`${root}/tsconfig.json`]: "{}" } });
    expect(main(["check", "--root", "fixture/a b"], fake.ports, "/repo", [])).toBe(0);
    expect(fake.calls[0]?.args).toEqual(["/nm/tsc", "--noEmit", "-p", root]);
  });

  it("accepts --root before the command", () => {
    const fake = fakePorts();
    expect(main(["--root", "/abs", "test"], fake.ports, "/repo", [passing])).toBe(0);
  });

  it("reads gates.config.json from the root", () => {
    const fake = fakePorts({ files: { "/repo/gates.config.json": '{"rustNightly":"nightly-x"}', "/repo/Cargo.toml": "" } });
    main(["coverage"], fake.ports, "/repo");
    expect(fake.commandLines()).toContain("cargo +nightly-x llvm-cov --no-report --workspace --branch -- --include-ignored");
  });

  it("returns 2 and explains an invalid config", () => {
    const fake = fakePorts({ files: { "/repo/gates.config.json": "{" } });
    expect(main(["test"], fake.ports, "/repo", [passing])).toBe(2);
    expect(fake.logs).toEqual(["gates.config.json is not valid JSON"]);
  });

  it.each([[[]], [["nope"]], [["test", "extra"]], [["test", "--root"]], [["test", "--verbose"]]])(
    "prints usage and returns 2 for %j",
    (argv) => {
      const fake = fakePorts();
      expect(main(argv, fake.ports, "/repo", [passing])).toBe(2);
      expect(fake.logs).toEqual([USAGE]);
    },
  );

  it("prints usage and returns 0 for --help", () => {
    const fake = fakePorts();
    expect(main(["--help"], fake.ports, "/repo", [passing])).toBe(0);
    expect(fake.logs).toEqual([USAGE]);
  });

  it("rethrows unexpected errors", () => {
    const fake = fakePorts();
    fake.ports.readText = () => {
      throw new Error("disk on fire");
    };
    expect(() => main(["test"], fake.ports, "/repo", [passing])).toThrow("disk on fire");
  });
});
