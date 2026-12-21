import type { Context } from "./suites.ts";

/** One language's lint and format tools (spec §3.2: each is a small strategy behind one interface). */
export interface Linter {
  name: string;
  /** True for repository-relative paths this linter checks. */
  matches(path: string): boolean;
  /** Why the linter does not apply here, or null when it does. */
  skipReason(ctx: Context): string | null;
  /** Commands that check the whole repository, or only `files` (repository-relative) when given. Run from the root. */
  check(ctx: Context, files?: readonly string[]): string[][];
  /** Commands that rewrite the repository into the expected format. Run from the root. */
  fix(ctx: Context): string[][];
}

export const biomeLinter: Linter = {
  name: "biome",
  matches: (path) => /\.(?:[cm]?js|tsx?|jsonc?)$/.test(path),
  skipReason: (ctx) => (ctx.ports.exists(`${ctx.root}/biome.json`) ? null : "no biome.json"),
  check: (ctx, files) =>
    files === undefined
      ? [[...ctx.ports.biome, "check", "--error-on-warnings", "."]]
      : [[...ctx.ports.biome, "check", "--error-on-warnings", "--no-errors-on-unmatched", "--files-ignore-unknown=true", ...files]],
  fix: (ctx) => [[...ctx.ports.biome, "check", "--write", "."]],
};

const RUST_SOURCE = /\.rs$/;
const CLIPPY = ["cargo", "clippy", "--workspace", "--all-targets", "--quiet", "--", "-D", "warnings"];

export const rustLinter: Linter = {
  name: "rust",
  matches: (path) => RUST_SOURCE.test(path) || /(?:^|\/)Cargo\.(?:toml|lock)$/.test(path),
  skipReason: (ctx) => (ctx.ports.exists(`${ctx.root}/Cargo.toml`) ? null : "no Cargo.toml"),
  check: (_ctx, files) => {
    if (files === undefined) return [["cargo", "fmt", "--all", "--check"], CLIPPY];
    const sources = files.filter((path) => RUST_SOURCE.test(path));
    // Clippy works on whole crates, so any Rust change re-lints the workspace. The edition matches Cargo.toml's workspace.package.
    return sources.length > 0 ? [["rustfmt", "--check", "--edition", "2024", ...sources], CLIPPY] : [CLIPPY];
  },
  fix: () => [["cargo", "fmt", "--all"]],
};

export const swiftLinter: Linter = {
  name: "swift",
  matches: (path) => path.endsWith(".swift"),
  skipReason: (ctx) => {
    if (ctx.ports.platform !== "darwin") return "Swift runs on macOS only";
    return ctx.config.swiftPackages.length > 0 ? null : "no Swift packages configured";
  },
  check: (ctx, files) => [
    files === undefined
      ? ["xcrun", "swift-format", "lint", "--strict", "--recursive", ...ctx.config.swiftPackages]
      : ["xcrun", "swift-format", "lint", "--strict", ...files],
  ],
  fix: (ctx) => [["xcrun", "swift-format", "format", "--in-place", "--recursive", ...ctx.config.swiftPackages]],
};

export const LINTERS: readonly Linter[] = [biomeLinter, rustLinter, swiftLinter];
