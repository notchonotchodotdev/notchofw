import { spawnSync } from "node:child_process";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, describe, expect, it } from "vitest";
import { loadConfig } from "../src/config.ts";
import { createNodePorts } from "../src/node-ports.ts";
import { collectNotices, NOTICES_FILE, renderNotices } from "../src/notices.ts";

// Each fixture is a tiny real project. Its folder name has a space, and the gates run from an unrelated cwd.
const repo = fileURLToPath(new URL("../../..", import.meta.url));
const bin = join(repo, "tooling/gates/src/bin.ts");
const base = join(repo, ".fixtures-tmp");
afterAll(() => rmSync(base, { recursive: true, force: true }));

let counter = 0;
function fixture(files: Record<string, string>): string {
  const root = join(base, `fixture ${++counter}`);
  rmSync(root, { recursive: true, force: true });
  for (const [path, content] of Object.entries(files)) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), content);
  }
  return root;
}

function gate(command: "test" | "coverage" | "check", root: string): number {
  const result = spawnSync(process.execPath, [bin, command, "--root", root], {
    cwd: tmpdir(),
    encoding: "utf8",
    env: { ...process.env, CARGO_TARGET_DIR: join(base, "target") },
  });
  return result.status ?? -1;
}

const vitestConfig = `import { defineConfig } from "vitest/config";
export default defineConfig({ test: { include: ["src/**/*.test.ts"], allowOnly: false, coverage: { provider: "v8", include: ["src/**/*.ts"] } } });
`;
const ts = (source: string, test: string, extra: Record<string, string> = {}) =>
  fixture({ "vitest.config.mjs": vitestConfig, "src/pick.ts": source, "src/pick.test.ts": test, ...extra });
const pickTs = "export function pick(a: boolean): number {\n  if (a) {\n    return 1;\n  }\n  return 2;\n}\n";
const testBoth =
  'import { expect, it } from "vitest";\nimport { pick } from "./pick.ts";\nit("both", () => { expect(pick(true)).toBe(1); expect(pick(false)).toBe(2); });\n';
const testTrueOnly =
  'import { expect, it } from "vitest";\nimport { pick } from "./pick.ts";\nit("true", () => { expect(pick(true)).toBe(1); });\n';
const pickTsOneLine = "export const pick = (a: boolean): number => (a ? 1 : 2);\n";

describe("TypeScript gates", () => {
  it("pass for a fully covered project", () => {
    const root = ts(pickTs, testBoth);
    expect(gate("test", root)).toBe(0);
    expect(gate("coverage", root)).toBe(0);
    expect(gate("check", root)).toBe(0);
  });

  it("fail the test gate when a test fails", () => {
    expect(gate("test", ts(pickTs, testBoth.replace("toBe(2)", "toBe(3)")))).toBe(1);
  });

  it("fail coverage on an uncovered line", () => {
    expect(gate("coverage", ts(pickTs, testTrueOnly))).toBe(1);
  });

  it("fail coverage on an uncovered branch even when every line is covered", () => {
    expect(gate("coverage", ts(pickTsOneLine, testTrueOnly))).toBe(1);
  });

  it("pass coverage when the uncovered file is allowlisted", () => {
    const allowlist = "| Path | Reason |\n|---|---|\n| `src/pick.ts` | Fixture. |\n";
    expect(gate("coverage", ts(pickTs, testTrueOnly, { "coverage-allowlist.md": allowlist }))).toBe(0);
  });

  it("fail coverage and check on an allowlist entry without a reason or file", () => {
    const allowlist = "| Path | Reason |\n|---|---|\n| `src/pick.ts` | |\n| `src/gone.ts` | Gone. |\n";
    const root = ts(pickTs, testBoth, { "coverage-allowlist.md": allowlist });
    expect(gate("coverage", root)).toBe(1);
    expect(gate("check", root)).toBe(1);
  });

  it("exclude generated code from coverage", () => {
    expect(gate("coverage", ts(pickTs, testBoth, { "src/generated/types.ts": "export const x = (a: boolean) => (a ? 1 : 2);\n" }))).toBe(0);
  });

  it("fail check on a focused or skipped test", () => {
    const focused = testBoth.replace('it("both"', "it." + 'only("both"');
    expect(gate("check", ts(pickTs, focused))).toBe(1);
  });
});

describe("Rust gates", () => {
  const cargo = (lib: string) =>
    fixture({
      "Cargo.toml":
        '[package]\nname = "fx"\nversion = "0.0.0"\nedition = "2024"\n\n# Standalone: the fixture lives inside the repository workspace folder.\n[workspace]\n',
      "src/lib.rs": lib,
      [NOTICES_FILE]: renderNotices([], createNodePorts()),
    });
  const pick = "pub fn pick(a: bool) -> u8 {\n    if a { 1 } else { 2 }\n}\n";
  // rustfmt-clean, so the check gate fails only for the reason a test plants.
  const tests = (...body: string[]) =>
    `\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n${body.map((line) => `        ${line}\n`).join("")}    }\n}\n`;
  const both = ["assert_eq!(super::pick(true), 1);", "assert_eq!(super::pick(false), 2);"];

  it("pass for a fully covered, lint-clean crate", () => {
    const root = cargo(pick + tests(...both));
    expect(gate("test", root)).toBe(0);
    expect(gate("coverage", root)).toBe(0);
    expect(gate("check", root)).toBe(0);
  });

  it("fail check on unformatted code", () => {
    expect(gate("check", cargo(pick.replace("if a { 1 }", "if a {1}") + tests(...both)))).toBe(1);
  });

  it("fail check on a clippy warning", () => {
    expect(gate("check", cargo(`${pick}\npub fn same(a: u8) -> bool {\n    a == a\n}\n${tests(...both)}`))).toBe(1);
  });

  it("fail coverage on an uncovered branch even when every line is covered", () => {
    expect(gate("coverage", cargo(pick + tests("assert_eq!(super::pick(true), 1);")))).toBe(1);
  });

  it("not reuse coverage data from an earlier fully covered run in the same target folder", () => {
    expect(gate("coverage", cargo(pick + tests(...both)))).toBe(0);
    expect(gate("coverage", cargo(pick + tests("assert_eq!(super::pick(true), 1);")))).toBe(1);
  });

  it("fail the test gate when a test fails", () => {
    expect(gate("test", cargo(pick + tests("assert_eq!(super::pick(true), 2);")))).toBe(1);
  });

  it("pass for an empty crate", () => {
    expect(gate("coverage", cargo("//! nothing yet\n"))).toBe(0);
  });

  it("fail check on an ignored test", () => {
    expect(gate("check", cargo(pick + tests(...both).replace("#[test]", "#[test]\n    #[" + "ignore]")))).toBe(1);
  });
});

// Swift only builds on macOS; the Swift suite reports itself as skipped elsewhere (covered by unit tests).
if (process.platform === "darwin")
  describe("Swift gates", () => {
    const pkg = (source: string, test: string) =>
      fixture({
        "gates.config.json": '{"swiftPackages": ["Kit"]}',
        "Kit/Package.swift":
          '// swift-tools-version: 6.0\nimport PackageDescription\nlet package = Package(name: "Kit", targets: [.target(name: "Kit"), .testTarget(name: "KitTests", dependencies: ["Kit"])])\n',
        "Kit/Sources/Kit/Kit.swift": source,
        "Kit/Tests/KitTests/KitTests.swift": `import Testing\n@testable import Kit\n${test}\n`,
      });
    const source = "public func pick(_ a: Bool) -> Int {\n    if a {\n        return 1\n    }\n    return 2\n}\n";

    it("pass for a fully covered package", () => {
      const root = pkg(source, "@Test func both() { #expect(pick(true) == 1); #expect(pick(false) == 2) }");
      expect(gate("test", root)).toBe(0);
      expect(gate("coverage", root)).toBe(0);
    });

    it("fail coverage on an uncovered line", () => {
      expect(gate("coverage", pkg(source, "@Test func one() { #expect(pick(true) == 1) }"))).toBe(1);
    });

    it("fail the test gate when a test fails", () => {
      expect(gate("test", pkg(source, "@Test func bad() { #expect(pick(true) == 2) }"))).toBe(1);
    });
  });

describe("third-party notices on real dependency trees", () => {
  it("lists a crates.io dependency and npm packages found through Bun's symlinked store, with their licence texts", () => {
    // The fixture sits inside the repository, so Node's lookup reaches the repository's node_modules, as a workspace would.
    const root = fixture({
      "Cargo.toml": '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n',
      "crates/app/Cargo.toml": '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2024"\n\n[dependencies]\nitoa = "1"\n',
      "crates/app/src/lib.rs": "",
      "package.json": '{ "private": true, "dependencies": { "vitest": "*" } }\n',
    });
    expect(spawnSync("cargo", ["generate-lockfile", "--quiet"], { cwd: root }).status).toBe(0);
    const { text, problems } = collectNotices({ root, config: loadConfig(undefined), ports: createNodePorts(() => {}) });
    expect(problems).toEqual([]);
    expect(text).toMatch(/^itoa 1\.\d+\.\d+ \(crates\.io\)\nLicence: MIT OR Apache-2\.0\n\n--- LICENSE-APACHE ---\n/m);
    expect(text).toMatch(/^vitest \d+\.\d+\.\d+ \(npm\)\nLicence: MIT\n\n--- LICENSE/m);
    expect(text).toMatch(/^chai \d/m); // a dependency of vitest, inside Bun's .bun store
    expect(text).not.toMatch(/^app /m);
  }, 120_000);
});
