import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterAll, describe, expect, it } from "vitest";
import { createNodePorts } from "../src/node-ports.ts";
import type { Ports } from "../src/ports.ts";
import { fakePorts } from "./fakes.ts";

/** The same tree for every implementation: repo-relative path → contents. */
const TREE: Record<string, string> = {
  "a.ts": "a",
  "src/b.ts": "b",
  "node_modules/x/index.js": "dep",
  "pkg/node_modules/y/index.js": "nested dep",
  "target/debug/out": "build",
  ".fixtures-tmp/f.ts": "fixture",
};

const temps: string[] = [];
afterAll(() => {
  for (const dir of temps) rmSync(dir, { recursive: true, force: true });
});

/** Each implementation builds TREE under its own root. */
const implementations: [string, () => { ports: Ports; root: string }][] = [
  [
    "real (Node)",
    () => {
      const root = realpathSync(mkdtempSync(join(tmpdir(), "notcho ports ")));
      temps.push(root);
      for (const [path, content] of Object.entries(TREE)) {
        mkdirSync(dirname(join(root, path)), { recursive: true });
        writeFileSync(join(root, path), content);
      }
      return { ports: createNodePorts(() => {}), root };
    },
  ],
  [
    "fake",
    () => {
      const root = "/repo";
      const files = Object.fromEntries(Object.entries(TREE).map(([path, content]) => [`${root}/${path}`, content]));
      return {
        ports: fakePorts({ files, dirs: { [root]: ["a.ts", "src", "node_modules", "pkg", "target", ".fixtures-tmp"] } }).ports,
        root,
      };
    },
  ],
];

describe.each(implementations)("Ports contract: %s", (_name, setup) => {
  const { ports, root } = setup();

  it("lists files as forward-slash paths, skipping ignored folders at any depth", () => {
    expect(ports.listFiles(root).sort()).toEqual(["a.ts", "src/b.ts"]);
  });

  it("lists nothing under a missing root", () => {
    expect(ports.listFiles(`${root}/missing`)).toEqual([]);
  });

  it("reads files, and returns undefined for a missing one", () => {
    expect(ports.readText(`${root}/src/b.ts`)).toBe("b");
    expect(ports.readText(`${root}/missing.ts`)).toBeUndefined();
  });

  it("reads files as bytes, and returns undefined for a missing one", () => {
    expect(new TextDecoder().decode(ports.readBytes(`${root}/src/b.ts`))).toBe("b");
    expect(ports.readBytes(`${root}/missing.ts`)).toBeUndefined();
  });

  it("tells whether a path exists", () => {
    expect(ports.exists(`${root}/a.ts`)).toBe(true);
    expect(ports.exists(`${root}/missing.ts`)).toBe(false);
  });

  it("lists a directory's entries, and nothing for a missing one", () => {
    expect(ports.listDir(root).sort()).toEqual([".fixtures-tmp", "a.ts", "node_modules", "pkg", "src", "target"]);
    expect(ports.listDir(`${root}/missing`)).toEqual([]);
  });
});
