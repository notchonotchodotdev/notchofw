import { describe, expect, it } from "vitest";
import { loadConfig } from "../src/config.ts";
import { rustSuite, SUITES, swiftSuite, typescriptSuite } from "../src/suites.ts";
import { fakePorts } from "./fakes.ts";

const root = "/r o";
const config = { ...loadConfig(undefined), rustNightly: "nightly-2026-12-20", swiftPackages: ["hosts/macos/Kit"] };
const ctx = (fake: ReturnType<typeof fakePorts>, overrides = {}) => ({ root, config, ports: fake.ports, ...overrides });

describe("SUITES", () => {
  it("runs TypeScript, Rust and Swift in that order", () => {
    expect(SUITES.map((s) => s.name)).toEqual(["typescript", "rust", "swift"]);
  });
});

describe("typescriptSuite", () => {
  it.each(["vitest.config.ts", "vitest.config.mts", "vitest.config.js", "vitest.config.mjs"])("applies when %s exists", (name) => {
    expect(typescriptSuite.skipReason(ctx(fakePorts({ files: { [`${root}/${name}`]: "" } })))).toBeNull();
  });

  it("is skipped without a Vitest config", () => {
    expect(typescriptSuite.skipReason(ctx(fakePorts()))).toBe("no vitest.config file");
  });

  it("runs vitest once against the root", () => {
    const fake = fakePorts();
    expect(typescriptSuite.test(ctx(fake))).toBe(true);
    expect(fake.calls).toEqual([{ command: "node", args: ["/nm/vitest.mjs", "run", "--root", root], cwd: root, capture: false }]);
  });

  it("reports failing tests", () => {
    const fake = fakePorts();
    fake.on(() => true, { code: 1, stdout: "" });
    expect(typescriptSuite.test(ctx(fake))).toBe(false);
  });

  it("collects lcov after clearing stale reports", () => {
    const fake = fakePorts();
    fake.on(
      () => true,
      () => {
        fake.files.set(`${root}/coverage/ts/lcov.info`, "SF:a\nend_of_record");
        return { code: 0, stdout: "" };
      },
    );
    expect(typescriptSuite.coverage(ctx(fake))).toEqual({ passed: true, lcov: ["SF:a\nend_of_record"] });
    expect(fake.removed).toEqual([`${root}/coverage/ts`]);
    expect(fake.calls[0]?.args).toEqual([
      "/nm/vitest.mjs",
      "run",
      "--root",
      root,
      "--coverage.enabled",
      "--coverage.reporter=lcov",
      `--coverage.reportsDirectory=${root}/coverage/ts`,
    ]);
  });

  it("fails coverage when tests fail", () => {
    const fake = fakePorts();
    fake.on(() => true, { code: 1, stdout: "" });
    expect(typescriptSuite.coverage(ctx(fake)).passed).toBe(false);
  });

  it("fails coverage when no report was written", () => {
    const fake = fakePorts();
    expect(typescriptSuite.coverage(ctx(fake))).toEqual({ passed: false, lcov: [], error: "no coverage report at coverage/ts/lcov.info" });
  });
});

describe("rustSuite", () => {
  it("applies when Cargo.toml exists", () => {
    expect(rustSuite.skipReason(ctx(fakePorts({ files: { [`${root}/Cargo.toml`]: "" } })))).toBeNull();
    expect(rustSuite.skipReason(ctx(fakePorts()))).toBe("no Cargo.toml");
  });

  // The loom models build with `--cfg loom` into their own target folder, so they don't rebuild the main one.
  const loomStep = `cargo test --workspace --lib --release --target-dir ${root}/target/loom`;

  it("runs every test on the pinned stable toolchain, including ignored ones, then the loom models", () => {
    const fake = fakePorts();
    expect(rustSuite.test(ctx(fake))).toBe(true);
    expect(fake.commandLines()).toEqual(["cargo test --workspace -- --include-ignored", loomStep]);
    expect(fake.calls[1]?.env).toEqual({ RUSTFLAGS: "--cfg loom" });
  });

  it.each([
    ["the tests", "--include-ignored"],
    ["the loom models", "loom"],
  ])("reports failing %s", (_, marker) => {
    const fake = fakePorts();
    fake.on((c) => c.args.join(" ").includes(marker), { code: 101, stdout: "" });
    expect(rustSuite.test(ctx(fake))).toBe(false);
  });

  const N = "+nightly-2026-12-20";
  // Stale profile data from an earlier run would leak into the report, so every run starts clean.
  // A full clean (no --workspace), so crates that left the workspace (e.g. after a rename) go too.
  const cleanStep = `cargo ${N} llvm-cov clean`;
  const runStep = `cargo ${N} llvm-cov --no-report --workspace --branch -- --include-ignored`;
  const reportStep = `cargo ${N} llvm-cov report --branch --lcov --output-path ${root}/coverage/rust/lcov.info`;

  it("runs the tests, then writes a branch-coverage report on the pinned nightly", () => {
    const fake = fakePorts();
    fake.on(
      (c) => c.args.includes("report"),
      () => {
        fake.files.set(`${root}/coverage/rust/lcov.info`, "SF:x\nend_of_record");
        return { code: 0, stdout: "" };
      },
    );
    expect(rustSuite.coverage(ctx(fake))).toEqual({ passed: true, lcov: ["SF:x\nend_of_record"] });
    expect(fake.removed).toEqual([`${root}/coverage/rust`]);
    expect(fake.made).toEqual([`${root}/coverage/rust`]);
    expect(fake.commandLines()).toEqual([cleanStep, runStep, reportStep]);
  });

  it("fails without writing a report when the tests fail", () => {
    const fake = fakePorts();
    fake.on((c) => c.args.includes("--no-report"), { code: 101, stdout: "" });
    expect(rustSuite.coverage(ctx(fake))).toEqual({ passed: false, lcov: [] });
    expect(fake.commandLines()).toEqual([cleanStep, runStep]);
  });

  it("fails without running the tests when stale coverage data cannot be cleaned", () => {
    const fake = fakePorts();
    fake.on((c) => c.args.includes("clean"), { code: 1, stdout: "" });
    expect(rustSuite.coverage(ctx(fake))).toEqual({ passed: false, lcov: [], error: "llvm-cov could not clean old coverage data" });
    expect(fake.commandLines()).toEqual([cleanStep]);
  });

  it("passes with nothing to measure when no Rust source has a function (empty crates)", () => {
    const fake = fakePorts({ files: { [`${root}/crates/a/src/lib.rs`]: "//! empty crate" } });
    fake.on((c) => c.args.includes("report"), { code: 1, stdout: "" });
    expect(rustSuite.coverage(ctx(fake))).toEqual({ passed: true, lcov: [] });
  });

  it("fails when the report step fails and there is code to measure", () => {
    const fake = fakePorts({
      files: { [`${root}/crates/a/src/lib.rs`]: "//! a", [`${root}/crates/b/src/lib.rs`]: "pub fn f() {}" },
    });
    fake.on((c) => c.args.includes("report"), { code: 1, stdout: "" });
    expect(rustSuite.coverage(ctx(fake))).toEqual({ passed: false, lcov: [], error: "llvm-cov could not build a report" });
  });

  it("ignores functions in excluded folders when deciding if there is code", () => {
    const fake = fakePorts({ files: { [`${root}/target/x.rs`]: "fn f() {}", [`${root}/crates/a/tests/t.rs`]: "fn t() {}" } });
    fake.on((c) => c.args.includes("report"), { code: 1, stdout: "" });
    expect(rustSuite.coverage(ctx(fake)).passed).toBe(true);
  });

  it("treats an unreadable source file as empty", () => {
    const fake = fakePorts({ files: { [`${root}/crates/a/src/lib.rs`]: "fn f() {}" } });
    fake.ports.readText = () => undefined;
    fake.on((c) => c.args.includes("report"), { code: 1, stdout: "" });
    expect(rustSuite.coverage(ctx(fake)).passed).toBe(true);
  });

  it("fails when the report step succeeds but writes nothing", () => {
    expect(rustSuite.coverage(ctx(fakePorts()))).toEqual({
      passed: false,
      lcov: [],
      error: "no coverage report at coverage/rust/lcov.info",
    });
  });
});

describe("swiftSuite", () => {
  const bin = `${root}/hosts/macos/Kit/.build/debug`;
  const swiftFake = () => {
    const fake = fakePorts({ dirs: { [bin]: ["KitTests.xctest", "Kit.swiftmodule"] } });
    fake.on((c) => c.args.includes("--show-bin-path"), { code: 0, stdout: `${bin}\n` });
    fake.on((c) => c.command === "xcrun", { code: 0, stdout: "SF:k.swift\nend_of_record" });
    return fake;
  };

  it("runs on macOS only", () => {
    expect(swiftSuite.skipReason(ctx(fakePorts({ platform: "linux" })))).toBe("Swift runs on macOS only");
    expect(swiftSuite.skipReason(ctx(fakePorts({ platform: "win32" })))).toBe("Swift runs on macOS only");
  });

  it("is skipped when no packages are configured", () => {
    expect(swiftSuite.skipReason(ctx(fakePorts(), { config: { ...config, swiftPackages: [] } }))).toBe("no Swift packages configured");
  });

  it("applies on macOS with packages", () => {
    expect(swiftSuite.skipReason(ctx(fakePorts()))).toBeNull();
  });

  it("tests every configured package and fails if any fails", () => {
    const fake = fakePorts();
    fake.on((c) => c.args.includes(`${root}/b`), { code: 1, stdout: "" });
    expect(swiftSuite.test(ctx(fake, { config: { ...config, swiftPackages: ["a", "b"] } }))).toBe(false);
    expect(fake.commandLines()).toEqual([`swift test --package-path ${root}/a`, `swift test --package-path ${root}/b`]);
  });

  it("passes when all packages pass", () => {
    expect(swiftSuite.test(ctx(fakePorts()))).toBe(true);
  });

  const prebuilt = { ...config, swiftPrebuild: [["bash", "build.sh"], ["make"]] };

  it("runs the prebuild commands before testing", () => {
    const fake = fakePorts();
    expect(swiftSuite.test(ctx(fake, { config: prebuilt }))).toBe(true);
    expect(fake.commandLines()).toEqual(["bash build.sh", "make", `swift test --package-path ${root}/hosts/macos/Kit`]);
  });

  it("tests nothing when a prebuild command fails", () => {
    const fake = fakePorts();
    fake.on((c) => c.command === "bash", { code: 1, stdout: "" });
    expect(swiftSuite.test(ctx(fake, { config: prebuilt }))).toBe(false);
    expect(fake.commandLines()).toEqual(["bash build.sh"]);
  });

  it("runs the prebuild commands before measuring coverage", () => {
    const fake = swiftFake();
    expect(swiftSuite.coverage(ctx(fake, { config: prebuilt })).passed).toBe(true);
    expect(fake.commandLines().slice(0, 3)).toEqual([
      "bash build.sh",
      "make",
      `swift test --package-path ${root}/hosts/macos/Kit --enable-code-coverage -Xswiftc -Xllvm -Xswiftc -instrprof-atomic-counter-update-all`,
    ]);
  });

  it("measures nothing when a prebuild command fails", () => {
    const fake = swiftFake();
    fake.on((c) => c.command === "bash", { code: 2, stdout: "" });
    expect(swiftSuite.coverage(ctx(fake, { config: prebuilt }))).toEqual({
      passed: false,
      lcov: [],
      error: "Swift prebuild failed: bash build.sh",
    });
    expect(fake.commandLines()).toEqual(["bash build.sh"]);
  });

  it("exports lcov for each test bundle", () => {
    const fake = swiftFake();
    expect(swiftSuite.coverage(ctx(fake))).toEqual({ passed: true, lcov: ["SF:k.swift\nend_of_record"] });
    expect(fake.calls.map((c) => [c.command, ...c.args].join(" "))).toEqual([
      `swift test --package-path ${root}/hosts/macos/Kit --enable-code-coverage -Xswiftc -Xllvm -Xswiftc -instrprof-atomic-counter-update-all`,
      `swift build --package-path ${root}/hosts/macos/Kit --show-bin-path -Xswiftc -Xllvm -Xswiftc -instrprof-atomic-counter-update-all`,
      `xcrun llvm-cov export -format=lcov -instr-profile ${bin}/codecov/default.profdata ${bin}/KitTests.xctest/Contents/MacOS/KitTests`,
    ]);
    expect(fake.calls.filter((c) => c.capture).map((c) => c.command)).toEqual(["swift", "xcrun"]);
  });

  it("fails when the tests fail", () => {
    const fresh = fakePorts();
    fresh.on(() => true, { code: 1, stdout: "" });
    expect(swiftSuite.coverage(ctx(fresh)).passed).toBe(false);
  });

  it("fails when the bin path can't be found", () => {
    const fake = fakePorts();
    fake.on((c) => c.args.includes("--show-bin-path"), { code: 1, stdout: "" });
    expect(swiftSuite.coverage(ctx(fake))).toEqual({
      passed: false,
      lcov: [],
      error: "could not find the Swift build folder for hosts/macos/Kit",
    });
  });

  it("fails when there is no test bundle", () => {
    const fake = fakePorts();
    fake.on((c) => c.args.includes("--show-bin-path"), { code: 0, stdout: bin });
    expect(swiftSuite.coverage(ctx(fake))).toEqual({ passed: false, lcov: [], error: "no test bundle in hosts/macos/Kit" });
  });

  it("fails when the export fails", () => {
    const fake = fakePorts({ dirs: { [bin]: ["KitTests.xctest"] } });
    fake.on((c) => c.args.includes("--show-bin-path"), { code: 0, stdout: bin });
    fake.on((c) => c.command === "xcrun", { code: 1, stdout: "" });
    expect(swiftSuite.coverage(ctx(fake))).toEqual({ passed: false, lcov: [], error: "llvm-cov export failed for KitTests" });
  });
});
