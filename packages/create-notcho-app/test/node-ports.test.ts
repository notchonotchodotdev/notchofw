import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createNodePorts } from "../src/node-ports.ts";

describe("create-notcho-app's node ports", () => {
  afterEach(() => vi.restoreAllMocks());

  it("lists folders, makes them and writes text and bytes into new ones, with spaces in paths", () => {
    const dir = mkdtempSync(join(tmpdir(), "create notcho "));
    try {
      const ports = createNodePorts("1.2.3");
      expect(ports.cwd).toBe(process.cwd());
      expect(ports.version).toBe("1.2.3");
      expect(ports.entries(join(dir, "missing"))).toBeUndefined();
      ports.writeFile(join(dir, "my plugin", "src", "index.tsx"), "x");
      ports.writeFile(join(dir, "my plugin", "assets", "icon.png"), new Uint8Array([1, 2]));
      ports.mkdir(join(dir, "my plugin", "dist", "app"));
      expect(ports.entries(join(dir, "my plugin"))?.sort()).toEqual(["assets", "dist", "src"]);
      expect(ports.entries(join(dir, "my plugin", "dist"))).toEqual(["app"]);
      expect(readFileSync(join(dir, "my plugin", "src", "index.tsx"), "utf8")).toBe("x");
      expect([...readFileSync(join(dir, "my plugin", "assets", "icon.png"))]).toEqual([1, 2]);
      writeFileSync(join(dir, "a file"), "");
      expect(() => ports.entries(join(dir, "a file"))).toThrow(/ENOTDIR/);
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
