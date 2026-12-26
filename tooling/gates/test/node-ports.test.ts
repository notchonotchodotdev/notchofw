import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { createNodePorts, exitCode, IGNORED_DIRS } from "../src/node-ports.ts";

let dir: string;
beforeEach(() => {
  dir = realpathSync(mkdtempSync(join(tmpdir(), "notcho gates ")));
});
afterEach(() => {
  rmSync(dir, { recursive: true, force: true });
});

describe("createNodePorts", () => {
  const ports = createNodePorts();

  it("exposes the process cwd, platform and tool entry points", () => {
    expect(ports.cwd).toBe(process.cwd());
    expect(ports.platform).toBe(process.platform);
    expect(ports.vitest).toEqual([process.execPath, expect.stringMatching(/vitest[\\/]vitest\.mjs$/)]);
    expect(ports.tsc).toEqual([process.execPath, expect.stringMatching(/typescript[\\/]bin[\\/]tsc$/)]);
    expect(ports.biome).toEqual([process.execPath, expect.stringMatching(/@biomejs[\\/]biome[\\/]bin[\\/]biome$/)]);
    expect(ports.stryker).toEqual([process.execPath, expect.stringMatching(/@stryker-mutator[\\/]core[\\/]bin[\\/]stryker\.js$/)]);
  });

  it("captures stdout and the exit code without a shell", () => {
    const result = ports.exec(process.execPath, ["-e", "process.stdout.write('hi '+process.argv[1]); process.exit(3)", "a b"], {
      cwd: dir,
      capture: true,
    });
    expect(result).toEqual({ code: 3, stdout: "hi a b" });
  });

  it("runs in the given working directory", () => {
    const result = ports.exec(process.execPath, ["-e", "process.stdout.write(process.cwd())"], { cwd: dir, capture: true });
    expect(result.stdout).toBe(dir);
  });

  it("adds the given environment variables to the process environment", () => {
    const script = "process.stdout.write(process.env.NOTCHO_GATES_X + ' ' + typeof process.env.PATH)";
    const result = ports.exec(process.execPath, ["-e", script], { cwd: dir, capture: true, env: { NOTCHO_GATES_X: "1" } });
    expect(result).toEqual({ code: 0, stdout: "1 string" });
  });

  it("inherits output when not capturing", () => {
    expect(ports.exec(process.execPath, ["-e", "process.exit(0)"], { cwd: dir })).toEqual({ code: 0, stdout: "" });
  });

  it("returns 127 and logs when the command is missing", () => {
    const logs: string[] = [];
    const quiet = createNodePorts((m) => void logs.push(m));
    expect(quiet.exec("definitely-not-a-command-xyz", [], { cwd: dir })).toEqual({ code: 127, stdout: "" });
    expect(logs).toEqual(["command not found: definitely-not-a-command-xyz"]);
  });

  it("returns 1 when the process is killed by a signal", () => {
    const result = ports.exec(process.execPath, ["-e", "process.kill(process.pid, 'SIGTERM')"], { cwd: dir, capture: true });
    expect(result.code).toBe(1);
  });

  it("maps a missing exit status (killed by a signal) to 1 and keeps real ones", () => {
    // Tested directly: on Windows a signal ends the child with status 1, so exec never sees null there.
    expect(exitCode(null)).toBe(1);
    expect(exitCode(0)).toBe(0);
    expect(exitCode(3)).toBe(3);
  });

  it("reads text files and returns undefined for missing ones", () => {
    writeFileSync(join(dir, "a.txt"), "hello");
    expect(ports.readText(join(dir, "a.txt"))).toBe("hello");
    expect(ports.readText(join(dir, "missing.txt"))).toBeUndefined();
  });

  it("rethrows read errors other than a missing file", () => {
    expect(() => ports.readText(dir)).toThrow();
  });

  it("rethrows byte read errors other than a missing file", () => {
    expect(() => ports.readBytes(dir)).toThrow();
  });

  it("checks existence", () => {
    expect(ports.exists(dir)).toBe(true);
    expect(ports.exists(join(dir, "nope"))).toBe(false);
  });

  it("lists files recursively as forward-slash paths, skipping ignored folders", () => {
    mkdirSync(join(dir, "src", "deep"), { recursive: true });
    writeFileSync(join(dir, "src", "deep", "a.ts"), "");
    writeFileSync(join(dir, "root.rs"), "");
    for (const ignored of IGNORED_DIRS) {
      mkdirSync(join(dir, ignored), { recursive: true });
      writeFileSync(join(dir, ignored, "x.ts"), "");
    }
    expect(ports.listFiles(dir).sort()).toEqual(["root.rs", "src/deep/a.ts"]);
    expect(ports.listFiles(join(dir, "missing"))).toEqual([]);
  });

  it("ignores dependency, build and VCS folders", () => {
    // build: the macOS smoke test's DerivedData (hosts/macos/build), full of third-party sources.
    expect(IGNORED_DIRS).toEqual(
      expect.arrayContaining(["node_modules", "target", ".build", "build", ".git", "coverage", ".fixtures-tmp", ".stryker-tmp"]),
    );
  });

  it("resolves symlinked folders to their real path", () => {
    mkdirSync(join(dir, "store", "pkg"), { recursive: true });
    symlinkSync(join(dir, "store", "pkg"), join(dir, "link"), "junction"); // junction: no admin rights needed on Windows
    expect(ports.realPath(join(dir, "link"))).toBe(join(dir, "store", "pkg"));
  });

  it("lists a directory, empty when missing", () => {
    writeFileSync(join(dir, "b"), "");
    expect(ports.listDir(dir)).toEqual(["b"]);
    expect(ports.listDir(join(dir, "missing"))).toEqual([]);
  });

  it("writes text files", () => {
    const target = join(dir, "out.json");
    ports.writeText(target, "{}\n");
    expect(readFileSync(target, "utf8")).toBe("{}\n");
  });

  it("removes and creates directories", () => {
    const target = join(dir, "x", "y");
    ports.mkdir(target);
    writeFileSync(join(target, "f"), "1");
    expect(readFileSync(join(target, "f"), "utf8")).toBe("1");
    ports.remove(join(dir, "x"));
    expect(ports.exists(join(dir, "x"))).toBe(false);
    ports.remove(join(dir, "never-existed"));
  });

  it("logs to stdout", () => {
    const writes: string[] = [];
    const original = process.stdout.write.bind(process.stdout);
    process.stdout.write = ((chunk: string) => {
      writes.push(chunk);
      return true;
    }) as typeof process.stdout.write;
    try {
      ports.log("hello");
    } finally {
      process.stdout.write = original;
    }
    expect(writes).toEqual(["hello\n"]);
  });
});
