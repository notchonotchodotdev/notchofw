import { describe, expect, it } from "vitest";
import { loadConfig } from "../src/config.ts";
import { biomeLinter, LINTERS, rustLinter, swiftLinter } from "../src/lint.ts";
import { fakePorts } from "./fakes.ts";

const root = "/repo";
const ctx = (fake: ReturnType<typeof fakePorts>, config = loadConfig(undefined)) => ({ root, config, ports: fake.ports });

describe("LINTERS", () => {
  it("lists Biome, Rust and Swift in that order", () => {
    expect(LINTERS.map((l) => l.name)).toEqual(["biome", "rust", "swift"]);
  });
});

describe("biomeLinter", () => {
  it("is skipped without a biome.json", () => {
    expect(biomeLinter.skipReason(ctx(fakePorts()))).toBe("no biome.json");
    expect(biomeLinter.skipReason(ctx(fakePorts({ files: { "/repo/biome.json": "{}" } })))).toBeNull();
  });

  it("matches TypeScript, JavaScript and JSON files only", () => {
    for (const path of ["a.ts", "b/c.tsx", "d.js", "e.mjs", "f.cjs", "g.json", "h.jsonc"]) expect(biomeLinter.matches(path)).toBe(true);
    for (const path of ["a.rs", "b.swift", "c.md", "ts", "d.ts.snap"]) expect(biomeLinter.matches(path)).toBe(false);
  });

  it("checks the whole repository with warnings as errors", () => {
    expect(biomeLinter.check(ctx(fakePorts()))).toEqual([["/nm/biome", "check", "--error-on-warnings", "."]]);
  });

  it("checks only the given files, ignoring ones its config excludes", () => {
    expect(biomeLinter.check(ctx(fakePorts()), ["a.ts", "b c/d.json"])).toEqual([
      ["/nm/biome", "check", "--error-on-warnings", "--no-errors-on-unmatched", "--files-ignore-unknown=true", "a.ts", "b c/d.json"],
    ]);
  });

  it("fixes by writing safe fixes and formatting", () => {
    expect(biomeLinter.fix(ctx(fakePorts()))).toEqual([["/nm/biome", "check", "--write", "."]]);
  });
});

describe("rustLinter", () => {
  it("is skipped without a Cargo.toml", () => {
    expect(rustLinter.skipReason(ctx(fakePorts()))).toBe("no Cargo.toml");
    expect(rustLinter.skipReason(ctx(fakePorts({ files: { "/repo/Cargo.toml": "" } })))).toBeNull();
  });

  it("matches Rust sources and Cargo manifests", () => {
    for (const path of ["a.rs", "crates/x/src/lib.rs", "Cargo.toml", "crates/x/Cargo.toml", "Cargo.lock"])
      expect(rustLinter.matches(path)).toBe(true);
    for (const path of ["a.ts", "MyCargo.toml", "rs", "a.rs.bak"]) expect(rustLinter.matches(path)).toBe(false);
  });

  const clippy = ["cargo", "clippy", "--workspace", "--all-targets", "--quiet", "--", "-D", "warnings"];

  it("checks formatting and clippy (with warnings denied) across the workspace", () => {
    expect(rustLinter.check(ctx(fakePorts()))).toEqual([["cargo", "fmt", "--all", "--check"], clippy]);
  });

  it("checks formatting of the given Rust files and runs clippy on the workspace", () => {
    expect(rustLinter.check(ctx(fakePorts()), ["a.rs", "Cargo.toml", "b c/d.rs"])).toEqual([
      ["rustfmt", "--check", "--edition", "2024", "a.rs", "b c/d.rs"],
      clippy,
    ]);
  });

  it("runs only clippy when just a manifest changed", () => {
    expect(rustLinter.check(ctx(fakePorts()), ["Cargo.lock"])).toEqual([clippy]);
  });

  it("fixes by formatting the workspace", () => {
    expect(rustLinter.fix(ctx(fakePorts()))).toEqual([["cargo", "fmt", "--all"]]);
  });
});

describe("swiftLinter", () => {
  const withPackages = loadConfig('{"swiftPackages":["hosts/macos/Kit","b c"]}');

  it("runs on macOS only, and only with configured packages", () => {
    expect(swiftLinter.skipReason(ctx(fakePorts({ platform: "linux" }), withPackages))).toBe("Swift runs on macOS only");
    expect(swiftLinter.skipReason(ctx(fakePorts()))).toBe("no Swift packages configured");
    expect(swiftLinter.skipReason(ctx(fakePorts(), withPackages))).toBeNull();
  });

  it("matches Swift files only", () => {
    expect(swiftLinter.matches("a/B.swift")).toBe(true);
    expect(swiftLinter.matches("a/B.swiftinterface")).toBe(false);
  });

  it("lints every configured package strictly", () => {
    expect(swiftLinter.check(ctx(fakePorts(), withPackages))).toEqual([
      ["xcrun", "swift-format", "lint", "--strict", "--recursive", "hosts/macos/Kit", "b c"],
    ]);
  });

  it("lints only the given files", () => {
    expect(swiftLinter.check(ctx(fakePorts(), withPackages), ["a/B.swift"])).toEqual([
      ["xcrun", "swift-format", "lint", "--strict", "a/B.swift"],
    ]);
  });

  it("fixes by formatting every package in place", () => {
    expect(swiftLinter.fix(ctx(fakePorts(), withPackages))).toEqual([
      ["xcrun", "swift-format", "format", "--in-place", "--recursive", "hosts/macos/Kit", "b c"],
    ]);
  });
});
