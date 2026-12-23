import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createNodePorts } from "../src/node-ports.ts";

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
