import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { changedPath, createNodePorts, entryKind, exitStatus } from "../src/node-ports.ts";

describe("node ports", () => {
  afterEach(() => vi.restoreAllMocks());

  it("reads the working directory and checks files, including paths with spaces", () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      writeFileSync(join(dir, "notcho.json"), "{}");
      const ports = createNodePorts("9.9.9");
      expect(ports.cwd).toBe(process.cwd());
      expect(ports.version).toBe("9.9.9");
      expect(ports.exists(join(dir, "notcho.json"))).toBe(true);
      expect(ports.exists(join(dir, "missing.json"))).toBe(false);
      expect(ports.readText(join(dir, "notcho.json"))).toBe("{}");
      expect(ports.readText(join(dir, "missing.json"))).toBeUndefined();
      expect(() => ports.readText(dir)).toThrow(/EISDIR/);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("writes files and runs programs in a folder with spaces, passing arguments as they are", async () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      const ports = createNodePorts("1.0.0");
      ports.writeText(join(dir, "out.json"), "{ }");
      expect(ports.readText(join(dir, "out.json"))).toBe("{ }");
      const script = "console.log(process.cwd(), process.argv[1]); console.error('oops'); process.exit(3)";
      const result = await ports.run(process.execPath, ["-e", script, "an argument"], dir);
      expect(result).toEqual({ code: 3, stdout: `${realpathSync(dir)} an argument\n`, stderr: "oops\n" });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("reads and writes bytes and lists folders, in a folder with spaces", () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      const ports = createNodePorts("1.0.0");
      ports.writeBytes(join(dir, "a b.png"), new Uint8Array([0, 255]));
      mkdirSync(join(dir, "icons"));
      expect(ports.readBytes(join(dir, "a b.png"))).toEqual(new Uint8Array([0, 255]));
      expect(ports.readBytes(join(dir, "missing.png"))).toBeUndefined();
      expect(() => ports.readBytes(dir)).toThrow(/EISDIR/);
      expect(ports.list(dir).sort((a, b) => a.name.localeCompare(b.name))).toEqual([
        { name: "a b.png", kind: "file" },
        { name: "icons", kind: "directory" },
      ]);
      expect(ports.list(join(dir, "missing"))).toEqual([]);
      expect(() => ports.list(join(dir, "a b.png"))).toThrow(/ENOTDIR/);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("tells symlinks and other entries from files and folders, without following links", () => {
    // Fake entries: creating a symlink needs extra rights on Windows, and every platform's CI checks coverage.
    const entry = (kind: "file" | "dir" | "link" | "") => ({
      isSymbolicLink: () => kind === "link",
      isDirectory: () => kind === "dir",
      isFile: () => kind === "file",
    });
    expect([entry("file"), entry("dir"), entry("link"), entry("")].map(entryKind)).toEqual(["file", "directory", "symlink", "other"]);
  });

  it("reports a missing program as exit code 127 and a killed one as a failure", async () => {
    const ports = createNodePorts("1.0.0");
    expect(await ports.run("notcho-no-such-program", [], tmpdir())).toEqual({ code: 127, stdout: "", stderr: "" });
    const killed = await ports.run(process.execPath, ["-e", "process.kill(process.pid, 'SIGTERM')"], tmpdir());
    expect(killed.code).toBe(1);
  });

  it("counts a process with no exit status (killed by a signal) as a failure", () => {
    // Windows reports a signal kill as an exit code, so this branch can't be reached by killing a process there.
    expect(exitStatus(null)).toBe(1);
    expect(exitStatus(0)).toBe(0);
    expect(exitStatus(3)).toBe(3);
  });

  it("writes lines to stdout and stderr", () => {
    const stdout = vi.spyOn(process.stdout, "write").mockReturnValue(true);
    const stderr = vi.spyOn(process.stderr, "write").mockReturnValue(true);
    const ports = createNodePorts("1.0.0");
    ports.out("hello");
    ports.err("oops");
    expect(stdout).toHaveBeenCalledWith("hello\n");
    expect(stderr).toHaveBeenCalledWith("oops\n");
  });

  it("knows the environment and the platform", () => {
    const ports = createNodePorts("1.0.0");
    expect(ports.env).toBe(process.env);
    expect(ports.platform).toBe(process.platform);
  });

  it("runs a program on the CLI's own stdio and resolves with its exit code", async () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      const ports = createNodePorts("1.0.0");
      const script = "require('fs').writeFileSync('ran here', process.argv[1]); process.exit(4)";
      expect(await ports.exec(process.execPath, ["-e", script, "an argument"], dir)).toBe(4);
      expect(ports.readText(join(dir, "ran here"))).toBe("an argument");
      expect(await ports.exec("notcho-no-such-program", [], dir)).toBe(127);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("talks to a program over stdio, line by line, until it exits", async () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      const ports = createNodePorts("1.0.0");
      const script =
        "process.stdin.on('data', (d) => process.stdout.write(String(d).toUpperCase())); process.stdin.on('end', () => process.exit(5))";
      const child = ports.spawn(process.execPath, ["-e", script], dir);
      const lines: string[] = [];
      const exited = new Promise<number>((resolve) => child.listen((line) => lines.push(line), resolve));
      child.send("hello there");
      await vi.waitFor(() => expect(lines).toEqual(["HELLO THERE"]), { timeout: 10_000 });
      child.close();
      expect(await exited).toBe(5);

      const missing = ports.spawn("notcho-no-such-program", [], dir);
      missing.send("ignored");
      expect(await new Promise<number>((resolve) => missing.listen(() => {}, resolve))).toBe(127);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 30_000);

  it("watches a folder's tree, reporting changed paths with forward slashes, until stopped", async () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      mkdirSync(join(dir, "src dir"));
      const ports = createNodePorts("1.0.0");
      const changes: string[] = [];
      const stop = ports.watch(dir, (path) => changes.push(path));
      writeFileSync(join(dir, "src dir", "a.ts"), "1");
      await vi.waitFor(() => expect(changes).toContain("src dir/a.ts"), { timeout: 10_000 });
      stop();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 30_000);

  it("names a changed path with forward slashes, or none when the platform doesn't say", () => {
    // Windows reports backslashes, and some platforms no name at all; every CI checks coverage.
    expect(changedPath(join("src", "a.ts"))).toBe("src/a.ts");
    expect(changedPath("src\\ui\\b.ts")).toBe("src/ui/b.ts");
    expect(changedPath(null)).toBe("");
  });

  it("fires a timer once unless it is cancelled", () => {
    vi.useFakeTimers();
    try {
      const ports = createNodePorts("1.0.0");
      const fired: string[] = [];
      ports.after(100, () => fired.push("kept"));
      const cancel = ports.after(100, () => fired.push("cancelled"));
      cancel();
      vi.advanceTimersByTime(99);
      expect(fired).toEqual([]);
      vi.advanceTimersByTime(1);
      expect(fired).toEqual(["kept"]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("resolves when the user presses Ctrl-C", async () => {
    const once = vi.spyOn(process, "once").mockImplementation(((event: string, listener: () => void) => {
      expect(event).toBe("SIGINT");
      listener();
      return process;
    }) as typeof process.once);
    await createNodePorts("1.0.0").interrupted();
    expect(once).toHaveBeenCalledTimes(1);
  });
});
