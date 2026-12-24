import { brandLinter } from "./brand.ts";
import { noticesLinter } from "./notices.ts";
import type { CommandLine } from "./ports.ts";
import { stringsLinter } from "./strings.ts";
import type { Context } from "./suites.ts";

/** A command to run from the root, or an in-process check that logs its own problems; both report success. */
export type Step = CommandLine | ((ctx: Context) => boolean);

/** One language's lint and format tools (spec §3.2: each is a small strategy behind one interface). */
export interface Linter {
  name: string;
  /** True for repository-relative paths this linter checks. */
  matches(path: string): boolean;
  /** Why the linter does not apply here, or null when it does. */
  skipReason(ctx: Context): string | null;
  /** Commands that check the whole repository, or only `files` (repository-relative) when given. Run from the root. */
  check(ctx: Context, files?: readonly string[]): Step[];
  /** Steps that rewrite the repository into the expected format. Run from the root. */
  fix(ctx: Context): Step[];
}

/** Repository files (forward-slash, relative to the root) this linter matches. */
const filesOf = (ctx: Context, matches: (path: string) => boolean) => ctx.ports.listFiles(ctx.root).filter(matches);
const noneReason = (ctx: Context, matches: (path: string) => boolean, what: string) =>
  filesOf(ctx, matches).length > 0 ? null : `no ${what}`;

export const biomeLinter: Linter = {
  name: "biome",
  matches: (path) => /\.(?:[cm]?js|tsx?|jsonc?|md|ya?ml)$/.test(path),
  skipReason: (ctx) => (ctx.ports.exists(`${ctx.root}/biome.json`) ? null : "no biome.json"),
  check: (ctx, files) =>
    files === undefined
      ? [[...ctx.ports.biome, "check", "--error-on-warnings", "."]]
      : [[...ctx.ports.biome, "check", "--error-on-warnings", "--no-errors-on-unmatched", "--files-ignore-unknown=true", ...files]],
  fix: (ctx) => [[...ctx.ports.biome, "check", "--write", "."]],
};

const RUST_SOURCE = /\.rs$/;
const CLIPPY: CommandLine = ["cargo", "clippy", "--workspace", "--all-targets", "--quiet", "--", "-D", "warnings"];
/** The loom models (spec §5.1) only build with `--cfg loom`, into their own folder so the main build stays cached. */
const CLIPPY_LOOM: Step = (ctx) =>
  ctx.ports.exec(
    "cargo",
    ["clippy", "--workspace", "--all-targets", "--quiet", "--target-dir", `${ctx.root}/target/loom`, "--", "-D", "warnings"],
    { cwd: ctx.root, env: { RUSTFLAGS: "--cfg loom" } },
  ).code === 0;

/** The fuzz targets (spec §17) need nightly to build, so they are a workspace of their own; formatting still covers them. */
const FUZZ_MANIFEST = "fuzz/Cargo.toml";
const fuzzFmt = (ctx: Context, flags: readonly string[]): CommandLine[] =>
  ctx.ports.exists(`${ctx.root}/${FUZZ_MANIFEST}`) ? [["cargo", "fmt", ...flags, "--manifest-path", FUZZ_MANIFEST]] : [];

export const rustLinter: Linter = {
  name: "rust",
  matches: (path) => RUST_SOURCE.test(path) || /(?:^|\/)Cargo\.(?:toml|lock)$/.test(path),
  skipReason: (ctx) => (ctx.ports.exists(`${ctx.root}/Cargo.toml`) ? null : "no Cargo.toml"),
  check: (ctx, files) => {
    if (files === undefined) return [["cargo", "fmt", "--all", "--check"], ...fuzzFmt(ctx, ["--check"]), CLIPPY, CLIPPY_LOOM];
    const sources = files.filter((path) => RUST_SOURCE.test(path));
    // Clippy works on whole crates, so any Rust change re-lints the workspace. The edition matches Cargo.toml's workspace.package.
    const clippy = [CLIPPY, CLIPPY_LOOM];
    return sources.length > 0 ? [["rustfmt", "--check", "--edition", "2024", ...sources], ...clippy] : clippy;
  },
  fix: (ctx) => [["cargo", "fmt", "--all"], ...fuzzFmt(ctx, [])],
};

const CODEGEN_TEST: CommandLine = ["cargo", "test", "--quiet", "-p", "notcho-protocol", "--test", "generated"];

/** Keeps the TypeScript types and JSON Schemas generated from notcho-protocol, and the packages' copies of them, current (spec §10.4). */
export const codegenLinter: Linter = {
  name: "codegen",
  matches: (path) => path.startsWith("crates/notcho-protocol/") || /^packages\/[^/]+\/src\/generated\//.test(path),
  skipReason: (ctx) => (ctx.ports.exists(`${ctx.root}/crates/notcho-protocol/Cargo.toml`) ? null : "no notcho-protocol crate"),
  // The output depends on the whole crate, so staged files only decide whether this runs.
  check: () => [CODEGEN_TEST],
  fix: () => [
    (ctx) => ctx.ports.exec(CODEGEN_TEST[0], CODEGEN_TEST.slice(1), { cwd: ctx.root, env: { NOTCHO_REGENERATE: "1" } }).code === 0,
  ],
};

const isSwift = (path: string) => path.endsWith(".swift");

/** Every Swift file, packages' and the app's; generated code opts out with a `.swift-format-ignore`. */
export const swiftLinter: Linter = {
  name: "swift",
  matches: isSwift,
  skipReason: (ctx) => (ctx.ports.platform !== "darwin" ? "Swift runs on macOS only" : noneReason(ctx, isSwift, "Swift files")),
  check: (ctx, files) => [["xcrun", "swift-format", "lint", "--strict", ...(files ?? filesOf(ctx, isSwift))]],
  fix: (ctx) => [["xcrun", "swift-format", "format", "--in-place", ...filesOf(ctx, isSwift)]],
};

const isToml = (path: string) => path.endsWith(".toml");

export const tomlLinter: Linter = {
  name: "toml",
  matches: isToml,
  skipReason: (ctx) => noneReason(ctx, isToml, "TOML files"),
  check: (ctx, files = filesOf(ctx, isToml)) => [
    ["taplo", "fmt", "--check", ...files],
    ["taplo", "lint", ...files],
  ],
  fix: (ctx) => [["taplo", "fmt", ...filesOf(ctx, isToml)]],
};

const isShell = (path: string) => /\.(?:sh|bash)$/.test(path) || /^\.githooks\/[^/]+$/.test(path);

export const shellLinter: Linter = {
  name: "shell",
  matches: isShell,
  skipReason: (ctx) => noneReason(ctx, isShell, "shell scripts"),
  check: (ctx, files = filesOf(ctx, isShell)) => [
    ["shellcheck", ...files],
    ["shfmt", "--diff", "--indent", "2", ...files],
  ],
  fix: (ctx) => [["shfmt", "--write", "--indent", "2", ...filesOf(ctx, isShell)]],
};

const isWorkflow = (path: string) => /^\.github\/workflows\/[^/]+\.ya?ml$/.test(path);

export const actionsLinter: Linter = {
  name: "actions",
  matches: isWorkflow,
  skipReason: (ctx) => noneReason(ctx, isWorkflow, "GitHub workflows"),
  check: (ctx, files = filesOf(ctx, isWorkflow)) => [["actionlint", ...files]],
  // Biome formats the YAML; actionlint only reports.
  fix: () => [],
};

/** JSON config files whose names tools fix, so Biome cannot tell they are JSON. */
const isJsonConfig = (path: string) => /(?:^|\/)\.swift-format$/.test(path);
const canonicalJson = (value: unknown) => `${JSON.stringify(value, null, 2)}\n`;

/** Parse each file, log what is wrong, and hand valid ones to `onValid`; true if every file passed. */
function eachJsonConfig(ctx: Context, files: readonly string[], onValid: (path: string, text: string, value: unknown) => boolean): boolean {
  let passed = true;
  for (const file of files) {
    const text = ctx.ports.readText(`${ctx.root}/${file}`);
    if (text === undefined) {
      ctx.ports.log(`✗ ${file} could not be read`);
      passed = false;
      continue;
    }
    let value: unknown;
    try {
      value = JSON.parse(text);
    } catch {
      ctx.ports.log(`✗ ${file} is not valid JSON`);
      passed = false;
      continue;
    }
    passed = onValid(file, text, value) && passed;
  }
  return passed;
}

export const jsonConfigLinter: Linter = {
  name: "json-config",
  matches: isJsonConfig,
  skipReason: (ctx) => noneReason(ctx, isJsonConfig, "extensionless JSON configs"),
  check: (ctx, files = filesOf(ctx, isJsonConfig)) => [
    (c) =>
      eachJsonConfig(c, files, (file, text, value) => {
        if (text === canonicalJson(value)) return true;
        c.ports.log(`✗ ${file} is not formatted (2-space JSON, final newline)`);
        return false;
      }),
  ],
  fix: (ctx) => [
    (c) =>
      eachJsonConfig(c, filesOf(ctx, isJsonConfig), (file, _text, value) => {
        c.ports.writeText(`${c.root}/${file}`, canonicalJson(value));
        return true;
      }),
  ],
};

export const LINTERS: readonly Linter[] = [
  biomeLinter,
  tomlLinter,
  shellLinter,
  actionsLinter,
  jsonConfigLinter,
  noticesLinter,
  rustLinter,
  codegenLinter,
  swiftLinter,
  stringsLinter,
  brandLinter,
];
