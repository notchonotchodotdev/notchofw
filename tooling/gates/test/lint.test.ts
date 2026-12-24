import { describe, expect, it } from "vitest";
import { loadConfig } from "../src/config.ts";
import {
  actionsLinter,
  biomeLinter,
  codegenLinter,
  jsonConfigLinter,
  LINTERS,
  rustLinter,
  shellLinter,
  swiftLinter,
  tomlLinter,
} from "../src/lint.ts";
import { fakePorts } from "./fakes.ts";

const root = "/repo";
const ctx = (fake: ReturnType<typeof fakePorts>, config = loadConfig(undefined)) => ({ root, config, ports: fake.ports });

describe("LINTERS", () => {
  it("covers every kind of source file, in this order", () => {
    expect(LINTERS.map((l) => l.name)).toEqual([
      "biome",
      "toml",
      "shell",
      "actions",
      "json-config",
      "notices",
      "rust",
      "codegen",
      "swift",
      "strings",
      "brand",
    ]);
  });
});

describe("biomeLinter", () => {
  it("is skipped without a biome.json", () => {
    expect(biomeLinter.skipReason(ctx(fakePorts()))).toBe("no biome.json");
    expect(biomeLinter.skipReason(ctx(fakePorts({ files: { "/repo/biome.json": "{}" } })))).toBeNull();
  });

  it("matches TypeScript, JavaScript, JSON, Markdown and YAML files", () => {
    for (const path of [
      "a.ts",
      "b/c.tsx",
      "d.js",
      "e.mjs",
      "f.cjs",
      "g.json",
      "h.jsonc",
      "README.md",
      ".github/workflows/ci.yml",
      "x.yaml",
    ])
      expect(biomeLinter.matches(path)).toBe(true);
    for (const path of ["a.rs", "b.swift", "c.toml", "ts", "d.ts.snap", ".swift-format"]) expect(biomeLinter.matches(path)).toBe(false);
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

describe("codegenLinter", () => {
  const test = ["cargo", "test", "--quiet", "-p", "notcho-protocol", "--test", "generated"];

  it("is skipped without the protocol crate", () => {
    expect(codegenLinter.skipReason(ctx(fakePorts()))).toBe("no notcho-protocol crate");
    expect(codegenLinter.skipReason(ctx(fakePorts({ files: { "/repo/crates/notcho-protocol/Cargo.toml": "" } })))).toBeNull();
  });

  it("matches anything in the protocol crate, generated files included, and the packages' copies of them", () => {
    for (const path of [
      "crates/notcho-protocol/src/tree.rs",
      "crates/notcho-protocol/generated/ts/protocol.ts",
      "crates/notcho-protocol/Cargo.toml",
      "packages/sdk/src/generated/protocol.ts",
      "packages/cli/src/generated/manifest.schema.json",
    ])
      expect(codegenLinter.matches(path)).toBe(true);
    for (const path of [
      "crates/notcho-core/src/lib.rs",
      "notcho-protocol/a.rs",
      "Cargo.lock",
      "packages/sdk/src/protocol.ts",
      "packages/sdk/generated/protocol.ts",
      "apps/simulator/src/generated/protocol.ts",
      "xpackages/sdk/src/generated/protocol.ts",
    ])
      expect(codegenLinter.matches(path)).toBe(false);
  });

  it("checks that the generated files are current, whatever was staged", () => {
    expect(codegenLinter.check(ctx(fakePorts()))).toEqual([test]);
    expect(codegenLinter.check(ctx(fakePorts()), ["crates/notcho-protocol/src/tree.rs"])).toEqual([test]);
  });

  it("fixes by regenerating them, and reports the result", () => {
    for (const code of [0, 1]) {
      const fake = fakePorts();
      fake.on(() => true, { code, stdout: "" });
      const [step] = codegenLinter.fix(ctx(fake));
      expect(typeof step === "function" && step(ctx(fake))).toBe(code === 0);
      expect(fake.calls).toEqual([{ command: "cargo", args: test.slice(1), cwd: root, capture: false, env: { NOTCHO_REGENERATE: "1" } }]);
    }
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
  const loomClippy = "cargo clippy --workspace --all-targets --quiet --target-dir /repo/target/loom -- -D warnings";

  /** Runs function steps against a fake and records the command each one ran. */
  const resolve = (steps: ReturnType<typeof rustLinter.check>, code = 0) => {
    const fake = fakePorts();
    fake.on(() => true, { code, stdout: "" });
    const shown = steps.map((step) => (typeof step === "function" ? step(ctx(fake)) : step));
    return { shown, fake };
  };

  it("checks formatting and clippy (with warnings denied) across the workspace, then the loom build", () => {
    const { shown, fake } = resolve(rustLinter.check(ctx(fakePorts())));
    expect(shown).toEqual([["cargo", "fmt", "--all", "--check"], clippy, true]);
    expect(fake.commandLines()).toEqual([loomClippy]);
    expect(fake.calls[0]?.env).toEqual({ RUSTFLAGS: "--cfg loom" });
  });

  it("also checks the formatting of the fuzz crate, its own workspace, when there is one", () => {
    const withFuzz = ctx(fakePorts({ files: { "/repo/fuzz/Cargo.toml": "" } }));
    expect(resolve(rustLinter.check(withFuzz)).shown).toEqual([
      ["cargo", "fmt", "--all", "--check"],
      ["cargo", "fmt", "--check", "--manifest-path", "fuzz/Cargo.toml"],
      clippy,
      true,
    ]);
    expect(rustLinter.fix(withFuzz)).toEqual([
      ["cargo", "fmt", "--all"],
      ["cargo", "fmt", "--manifest-path", "fuzz/Cargo.toml"],
    ]);
  });

  it("checks formatting of the given Rust files and runs clippy on the workspace and the loom build", () => {
    expect(resolve(rustLinter.check(ctx(fakePorts()), ["a.rs", "Cargo.toml", "b c/d.rs"])).shown).toEqual([
      ["rustfmt", "--check", "--edition", "2024", "a.rs", "b c/d.rs"],
      clippy,
      true,
    ]);
  });

  it("runs only clippy when just a manifest changed", () => {
    expect(resolve(rustLinter.check(ctx(fakePorts()), ["Cargo.lock"])).shown).toEqual([clippy, true]);
  });

  it("fails when the loom build has lint warnings", () => {
    expect(resolve(rustLinter.check(ctx(fakePorts()), ["Cargo.lock"]), 101).shown).toEqual([clippy, false]);
  });

  it("fixes by formatting the workspace", () => {
    expect(rustLinter.fix(ctx(fakePorts()))).toEqual([["cargo", "fmt", "--all"]]);
  });
});

describe("swiftLinter", () => {
  // Package sources and app sources alike; generated code opts out with a `.swift-format-ignore`.
  const swiftRepo = () => repoWith("hosts/macos/Kit/A.swift", "hosts/macos/App/b c.swift", "README.md");

  it("runs on macOS only, and only where there are Swift files", () => {
    expect(swiftLinter.skipReason(ctx(fakePorts({ platform: "linux", files: { "/repo/A.swift": "" } })))).toBe("Swift runs on macOS only");
    expect(swiftLinter.skipReason(ctx(repoWith("a.ts")))).toBe("no Swift files");
    expect(swiftLinter.skipReason(ctx(swiftRepo()))).toBeNull();
  });

  it("matches Swift files only", () => {
    expect(swiftLinter.matches("a/B.swift")).toBe(true);
    expect(swiftLinter.matches("a/B.swiftinterface")).toBe(false);
  });

  it("lints every Swift file strictly, not only the packages'", () => {
    expect(swiftLinter.check(ctx(swiftRepo()))).toEqual([
      ["xcrun", "swift-format", "lint", "--strict", "hosts/macos/Kit/A.swift", "hosts/macos/App/b c.swift"],
    ]);
  });

  it("lints only the given files", () => {
    expect(swiftLinter.check(ctx(swiftRepo()), ["a/B.swift"])).toEqual([["xcrun", "swift-format", "lint", "--strict", "a/B.swift"]]);
  });

  it("fixes by formatting every Swift file in place", () => {
    expect(swiftLinter.fix(ctx(swiftRepo()))).toEqual([
      ["xcrun", "swift-format", "format", "--in-place", "hosts/macos/Kit/A.swift", "hosts/macos/App/b c.swift"],
    ]);
  });
});

/** A repository holding `paths` (contents irrelevant unless given). */
const repoWith = (...paths: string[]) => fakePorts({ files: Object.fromEntries(paths.map((p) => [`/repo/${p}`, ""])) });

describe("tomlLinter", () => {
  it("matches TOML files and is skipped when the repository has none", () => {
    expect(tomlLinter.matches("Cargo.toml")).toBe(true);
    expect(tomlLinter.matches("a/rust-toolchain.toml")).toBe(true);
    expect(tomlLinter.matches("Cargo.lock")).toBe(false);
    expect(tomlLinter.skipReason(ctx(repoWith("a.ts")))).toBe("no TOML files");
    expect(tomlLinter.skipReason(ctx(repoWith("Cargo.toml")))).toBeNull();
  });

  it("format-checks and lints every TOML file, or only the given ones", () => {
    const fake = repoWith("Cargo.toml", "crates/a b/Cargo.toml", "src/x.ts");
    expect(tomlLinter.check(ctx(fake))).toEqual([
      ["taplo", "fmt", "--check", "Cargo.toml", "crates/a b/Cargo.toml"],
      ["taplo", "lint", "Cargo.toml", "crates/a b/Cargo.toml"],
    ]);
    expect(tomlLinter.check(ctx(fake), ["x.toml"])).toEqual([
      ["taplo", "fmt", "--check", "x.toml"],
      ["taplo", "lint", "x.toml"],
    ]);
  });

  it("fixes by formatting every TOML file", () => {
    expect(tomlLinter.fix(ctx(repoWith("Cargo.toml")))).toEqual([["taplo", "fmt", "Cargo.toml"]]);
  });
});

describe("shellLinter", () => {
  it("matches shell scripts and git hooks, and is skipped when there are none", () => {
    for (const path of ["a.sh", "scripts/b.bash", ".githooks/pre-commit"]) expect(shellLinter.matches(path)).toBe(true);
    for (const path of ["a.ts", "githooks/pre-commit", "a.shx"]) expect(shellLinter.matches(path)).toBe(false);
    expect(shellLinter.skipReason(ctx(repoWith("a.ts")))).toBe("no shell scripts");
    expect(shellLinter.skipReason(ctx(repoWith(".githooks/pre-commit")))).toBeNull();
  });

  it("runs shellcheck and a 2-space shfmt diff on every script, or only the given ones", () => {
    expect(shellLinter.check(ctx(repoWith(".githooks/pre-commit", "a.ts")))).toEqual([
      ["shellcheck", ".githooks/pre-commit"],
      ["shfmt", "--diff", "--indent", "2", ".githooks/pre-commit"],
    ]);
    expect(shellLinter.check(ctx(repoWith()), ["b c.sh"])).toEqual([
      ["shellcheck", "b c.sh"],
      ["shfmt", "--diff", "--indent", "2", "b c.sh"],
    ]);
  });

  it("fixes by rewriting every script with shfmt", () => {
    expect(shellLinter.fix(ctx(repoWith("a.sh")))).toEqual([["shfmt", "--write", "--indent", "2", "a.sh"]]);
  });
});

describe("actionsLinter", () => {
  it("matches GitHub workflow files and is skipped when there are none", () => {
    for (const path of [".github/workflows/ci.yml", ".github/workflows/release.yaml"]) expect(actionsLinter.matches(path)).toBe(true);
    for (const path of ["ci.yml", ".github/dependabot.yml", "x/.github/workflows/ci.yml"]) expect(actionsLinter.matches(path)).toBe(false);
    expect(actionsLinter.skipReason(ctx(repoWith("a.yml")))).toBe("no GitHub workflows");
    expect(actionsLinter.skipReason(ctx(repoWith(".github/workflows/ci.yml")))).toBeNull();
  });

  it("runs actionlint on every workflow, or only the given ones", () => {
    expect(actionsLinter.check(ctx(repoWith(".github/workflows/ci.yml")))).toEqual([["actionlint", ".github/workflows/ci.yml"]]);
    expect(actionsLinter.check(ctx(repoWith()), [".github/workflows/x.yml"])).toEqual([["actionlint", ".github/workflows/x.yml"]]);
  });

  it("has nothing to fix automatically (Biome formats the YAML)", () => {
    expect(actionsLinter.fix(ctx(repoWith()))).toEqual([]);
  });
});

describe("jsonConfigLinter", () => {
  const canonical = '{\n  "indentation": {\n    "spaces": 4\n  },\n  "lineLength": 140\n}\n';

  it("matches JSON config files that have no .json extension", () => {
    expect(jsonConfigLinter.matches(".swift-format")).toBe(true);
    expect(jsonConfigLinter.matches("hosts/x/.swift-format")).toBe(true);
    expect(jsonConfigLinter.matches(".swift-format.json")).toBe(false);
    expect(jsonConfigLinter.skipReason(ctx(repoWith("a.ts")))).toBe("no extensionless JSON configs");
    expect(jsonConfigLinter.skipReason(ctx(repoWith(".swift-format")))).toBeNull();
  });

  /** Run the linter's in-process steps against a fake repository. */
  const run = (fake: ReturnType<typeof fakePorts>, steps: ReturnType<typeof jsonConfigLinter.check>) =>
    steps.map((step) => (typeof step === "function" ? step(ctx(fake)) : step));

  it("passes canonical 2-space JSON with a final newline", () => {
    const fake = fakePorts({ files: { "/repo/.swift-format": canonical } });
    expect(run(fake, jsonConfigLinter.check(ctx(fake)))).toEqual([true]);
    expect(fake.logs).toEqual([]);
  });

  it("fails a file that is valid JSON but not canonically formatted, and names it", () => {
    const fake = fakePorts({ files: { "/repo/.swift-format": '{"indentation":{"spaces":4},"lineLength":140}' } });
    expect(run(fake, jsonConfigLinter.check(ctx(fake), [".swift-format"]))).toEqual([false]);
    expect(fake.logs).toEqual(["✗ .swift-format is not formatted (2-space JSON, final newline)"]);
  });

  it("fails invalid JSON and a file that vanished, checking every file", () => {
    const fake = fakePorts({ files: { "/repo/a/.swift-format": "{ nope" } });
    expect(run(fake, jsonConfigLinter.check(ctx(fake), ["a/.swift-format", "gone/.swift-format"]))).toEqual([false]);
    expect(fake.logs).toEqual(["✗ a/.swift-format is not valid JSON", "✗ gone/.swift-format could not be read"]);
  });

  it("fixes by rewriting files canonically, leaving invalid ones alone", () => {
    const fake = fakePorts({ files: { "/repo/.swift-format": '{"lineLength":140}', "/repo/b/.swift-format": "{ nope" } });
    expect(run(fake, jsonConfigLinter.fix(ctx(fake)))).toEqual([false]);
    expect(fake.files.get("/repo/.swift-format")).toBe('{\n  "lineLength": 140\n}\n');
    expect(fake.files.get("/repo/b/.swift-format")).toBe("{ nope");
    expect(fake.logs).toEqual(["✗ b/.swift-format is not valid JSON"]);
  });

  it("succeeds fixing when every file is valid", () => {
    const fake = fakePorts({ files: { "/repo/.swift-format": canonical } });
    expect(run(fake, jsonConfigLinter.fix(ctx(fake)))).toEqual([true]);
  });
});
