import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, describe, expect, it } from "vitest";

// Real `git commit`s through the repository's own .githooks (pre-commit and commit-msg), in throwaway repos whose paths contain a space.
const repo = fileURLToPath(new URL("../../..", import.meta.url));
const hooks = join(repo, ".githooks");
const created: string[] = [];
afterAll(() => {
  for (const dir of created) rmSync(dir, { recursive: true, force: true });
});

const env = { ...process.env, CARGO_TARGET_DIR: join(repo, ".fixtures-tmp", "hook-target") };
const git = (root: string, ...args: string[]) => spawnSync("git", args, { cwd: root, encoding: "utf8", env });

function project(files: Record<string, string>): string {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "notcho hook ")));
  created.push(root);
  git(root, "init", "-q", "-b", "main");
  for (const [key, value] of Object.entries({
    "user.name": "fixture",
    "user.email": "fixture@example.invalid",
    "commit.gpgsign": "false",
    "core.hooksPath": hooks,
  }))
    git(root, "config", key, value);
  write(root, { "biome.json": '{ "formatter": { "indentStyle": "space" } }\n', ...files });
  return root;
}

function write(root: string, files: Record<string, string>): void {
  for (const [path, content] of Object.entries(files)) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), content);
  }
}

/** Stage `paths` (default: everything) and commit through the hook; returns git's exit code and output. */
function commit(root: string, paths: string[] = ["-A"], ...flags: string[]) {
  git(root, "add", ...paths);
  const result = git(root, "commit", "-q", "-m", "test: change", ...flags);
  return { code: result.status, output: `${result.stdout}${result.stderr}` };
}

const good = "export const a = 1;\n";
const bad = "export const a  =  1\n";

describe("pre-commit hook", () => {
  it("rejects a commit whose staged TypeScript is badly formatted", () => {
    const result = commit(project({ "src/bad.ts": bad }));
    expect(result.code).not.toBe(0);
    expect(result.output).toContain("biome lint failed (2 files)"); // bad.ts and the fixture's biome.json
  });

  it("lets a clean first commit through", () => {
    expect(commit(project({ "src/good.ts": good })).code).toBe(0);
  });

  it("does not lint unstaged files, whether untracked or modified", () => {
    const root = project({ "src/tracked.ts": good });
    expect(commit(root).code).toBe(0);
    write(root, { "src/tracked.ts": bad, "src/loose.ts": bad, "src/new.ts": good });
    expect(commit(root, ["src/new.ts"]).code).toBe(0);
  });

  it("handles a file deleted in the commit", () => {
    const root = project({ "src/bad.ts": bad, "src/keep.ts": good });
    expect(commit(root, ["-A"], "--no-verify").code).toBe(0);
    git(root, "rm", "-q", "src/bad.ts");
    expect(commit(root, ["-A"]).code).toBe(0);
  });

  it("lints a renamed file under its new path", () => {
    const root = project({ "src/good.ts": good, "src/bad.ts": bad });
    expect(commit(root, ["-A"], "--no-verify").code).toBe(0);
    git(root, "mv", "src/good.ts", "src/moved good.ts");
    expect(commit(root).code).toBe(0);
    git(root, "mv", "src/bad.ts", "src/moved bad.ts");
    const result = commit(root);
    expect(result.code).not.toBe(0);
    expect(result.output).toContain("biome lint failed (1 file)");
  });

  it("runs a linter only when files of its language are staged", () => {
    // The Cargo.toml is broken, so any Rust lint would fail; staging only TypeScript must not run it.
    const root = project({ "Cargo.toml": "this is not toml [[[\n", "src/good.ts": good });
    const result = commit(root, ["src/good.ts", "biome.json"]);
    expect(result.code).toBe(0);
    expect(result.output).toContain("rust lint skipped (no staged files)");
  });

  it("rejects badly formatted staged Rust", () => {
    const root = project({
      "Cargo.toml": '[package]\nname = "fx"\nversion = "0.0.0"\nedition = "2024"\n\n[workspace]\n',
      "src/lib.rs": "pub fn one() -> u8 {1}\n",
    });
    const result = commit(root);
    expect(result.code).not.toBe(0);
    expect(result.output).toContain("rust lint failed (2 files)");
  });

  // swift-format ships with Xcode; elsewhere the Swift linter reports itself as skipped (covered by unit tests).
  if (process.platform === "darwin")
    it("rejects badly formatted staged Swift", () => {
      const root = project({
        "gates.config.json": '{"swiftPackages": ["Kit"]}\n',
        "Kit/Sources/Kit/Kit.swift": "struct A{\n  let x=1\n}\n",
      });
      const result = commit(root);
      expect(result.code).not.toBe(0);
      expect(result.output).toContain("swift lint failed (1 file)");
    });
});

describe("commit-msg hook", () => {
  const attempt = (message: string) => {
    const root = project({ "src/good.ts": good });
    git(root, "add", "-A");
    const result = git(root, "commit", "-q", "-m", message);
    return { code: result.status, output: `${result.stdout}${result.stderr}` };
  };

  it("rejects a message that is not a conventional commit", () => {
    const result = attempt("updated stuff");
    expect(result.code).not.toBe(0);
    expect(result.output).toContain("✗ commit message: the first line must be");
  });

  it("rejects an unknown type", () => {
    expect(attempt("feature: add x").output).toContain('unknown type "feature"');
  });

  it("accepts a conventional commit, breaking-change marker included", () => {
    expect(attempt("feat(core)!: change the frame format").code).toBe(0);
  });
});
