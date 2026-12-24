import type { GatesConfig } from "./config.ts";
import { matchesAny } from "./paths.ts";
import type { Ports } from "./ports.ts";

export interface Context {
  root: string;
  config: GatesConfig;
  ports: Ports;
}

export interface CoverageRun {
  passed: boolean;
  /** lcov tracefile contents. */
  lcov: string[];
  error?: string;
}

/** One language's test and coverage commands (open for extension: add a suite, change nothing else). */
export interface Suite {
  name: string;
  /** Why the suite doesn't apply here, or null if it does. */
  skipReason(ctx: Context): string | null;
  test(ctx: Context): boolean;
  coverage(ctx: Context): CoverageRun;
}

const run = (ctx: Context, command: readonly string[], capture = false) => {
  const [head = "", ...rest] = command;
  return ctx.ports.exec(head, rest, { cwd: ctx.root, capture });
};

const readLcov = (ctx: Context, folder: string): CoverageRun => {
  const lcov = ctx.ports.readText(`${ctx.root}/${folder}/lcov.info`);
  return lcov === undefined
    ? { passed: false, lcov: [], error: `no coverage report at ${folder}/lcov.info` }
    : { passed: true, lcov: [lcov] };
};

/** Run a coverage command into a fresh report folder and read the lcov it writes. */
function lcovRun(ctx: Context, folder: string, command: readonly string[]): CoverageRun {
  ctx.ports.remove(`${ctx.root}/${folder}`);
  return run(ctx, command).code !== 0 ? { passed: false, lcov: [] } : readLcov(ctx, folder);
}

const VITEST_CONFIGS = ["vitest.config.ts", "vitest.config.mts", "vitest.config.js", "vitest.config.mjs"];

export const typescriptSuite: Suite = {
  name: "typescript",
  skipReason: (ctx) => (VITEST_CONFIGS.some((f) => ctx.ports.exists(`${ctx.root}/${f}`)) ? null : "no vitest.config file"),
  test: (ctx) => run(ctx, [...ctx.ports.vitest, "run", "--root", ctx.root]).code === 0,
  coverage: (ctx) =>
    lcovRun(ctx, "coverage/ts", [
      ...ctx.ports.vitest,
      "run",
      "--root",
      ctx.root,
      "--coverage.enabled",
      "--coverage.reporter=lcov",
      `--coverage.reportsDirectory=${ctx.root}/coverage/ts`,
    ]),
};

export const rustSuite: Suite = {
  name: "rust",
  skipReason: (ctx) => (ctx.ports.exists(`${ctx.root}/Cargo.toml`) ? null : "no Cargo.toml"),
  test: (ctx) =>
    run(ctx, ["cargo", "test", "--workspace", "--", "--include-ignored"]).code === 0 &&
    // The loom models (spec §5.1) build with `--cfg loom` into their own folder, so the main build stays cached.
    ctx.ports.exec("cargo", ["test", "--workspace", "--lib", "--release", "--target-dir", `${ctx.root}/target/loom`], {
      cwd: ctx.root,
      env: { RUSTFLAGS: "--cfg loom" },
    }).code === 0,
  coverage: (ctx) => {
    const nightly = `+${ctx.config.rustNightly}`;
    const dir = `${ctx.root}/coverage/rust`;
    ctx.ports.remove(dir);
    ctx.ports.mkdir(dir);
    // Profile data left by an earlier run (shared CARGO_TARGET_DIR, older code, renamed crates) would leak into this report.
    if (run(ctx, ["cargo", nightly, "llvm-cov", "clean"]).code !== 0) {
      return { passed: false, lcov: [], error: "llvm-cov could not clean old coverage data" };
    }
    if (run(ctx, ["cargo", nightly, "llvm-cov", "--no-report", "--workspace", "--branch", "--", "--include-ignored"]).code !== 0) {
      return { passed: false, lcov: [] };
    }
    const report = run(ctx, ["cargo", nightly, "llvm-cov", "report", "--branch", "--lcov", "--output-path", `${dir}/lcov.info`]);
    if (report.code !== 0) {
      // llvm-cov refuses to report when no crate has executable code, e.g. a workspace of empty crates.
      return hasRustFunctions(ctx) ? { passed: false, lcov: [], error: "llvm-cov could not build a report" } : { passed: true, lcov: [] };
    }
    return readLcov(ctx, "coverage/rust");
  },
};

const hasRustFunctions = (ctx: Context) =>
  ctx.ports
    .listFiles(ctx.root)
    .filter((path) => path.endsWith(".rs") && !matchesAny(path, ctx.config.excludes))
    .some((path) => /\bfn\b/.test(ctx.ports.readText(`${ctx.root}/${path}`) ?? ""));

/** Runs the prebuild commands in order; returns the first that failed, if any. */
const failedPrebuild = (ctx: Context) => ctx.config.swiftPrebuild.find((command) => run(ctx, command).code !== 0);

/** Swift Testing runs cases in parallel; without atomic counters a race can report a line that ran as missed. */
const ATOMIC_COUNTERS = ["-Xswiftc", "-Xllvm", "-Xswiftc", "-instrprof-atomic-counter-update-all"];

export const swiftSuite: Suite = {
  name: "swift",
  skipReason: (ctx) =>
    ctx.ports.platform !== "darwin"
      ? "Swift runs on macOS only"
      : ctx.config.swiftPackages.length === 0
        ? "no Swift packages configured"
        : null,
  test: (ctx) =>
    failedPrebuild(ctx) === undefined &&
    ctx.config.swiftPackages.map((pkg) => run(ctx, ["swift", "test", "--package-path", `${ctx.root}/${pkg}`]).code === 0).every(Boolean),
  coverage: (ctx) => {
    const failed = failedPrebuild(ctx);
    if (failed !== undefined) return { passed: false, lcov: [], error: `Swift prebuild failed: ${failed.join(" ")}` };
    const lcov: string[] = [];
    for (const pkg of ctx.config.swiftPackages) {
      const path = `${ctx.root}/${pkg}`;
      if (run(ctx, ["swift", "test", "--package-path", path, "--enable-code-coverage", ...ATOMIC_COUNTERS]).code !== 0)
        return { passed: false, lcov: [] };
      const binResult = run(ctx, ["swift", "build", "--package-path", path, "--show-bin-path", ...ATOMIC_COUNTERS], true);
      const bin = binResult.stdout.trim();
      if (binResult.code !== 0 || bin === "") return { passed: false, lcov: [], error: `could not find the Swift build folder for ${pkg}` };
      const bundles = ctx.ports.listDir(bin).filter((name) => name.endsWith(".xctest"));
      if (bundles.length === 0) return { passed: false, lcov: [], error: `no test bundle in ${pkg}` };
      for (const bundle of bundles) {
        const name = bundle.slice(0, -".xctest".length);
        const exported = run(
          ctx,
          [
            "xcrun",
            "llvm-cov",
            "export",
            "-format=lcov",
            "-instr-profile",
            `${bin}/codecov/default.profdata`,
            `${bin}/${bundle}/Contents/MacOS/${name}`,
          ],
          true,
        );
        if (exported.code !== 0) return { passed: false, lcov: [], error: `llvm-cov export failed for ${name}` };
        lcov.push(exported.stdout);
      }
    }
    return { passed: true, lcov };
  },
};

export const SUITES: readonly Suite[] = [typescriptSuite, rustSuite, swiftSuite];
