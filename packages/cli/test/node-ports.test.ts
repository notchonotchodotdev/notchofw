import { mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createNodePorts, exitStatus } from "../src/node-ports.ts";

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
});
