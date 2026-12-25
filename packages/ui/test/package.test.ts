import { existsSync, readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// The package publishes its source (spec §11.9), so it must work installed outside the repository.
const root = new URL("../", import.meta.url);
const pkg = JSON.parse(readFileSync(new URL("package.json", root), "utf8"));
const src = new URL("src/", root);
/** Every source file, relative to `src/`. */
const sources = readdirSync(src, { recursive: true, encoding: "utf8" })
  .filter((file) => /\.tsx?$/.test(file))
  // Windows lists nested files with "\\"; the registry and imports use "/".
  .map((file) => file.replaceAll("\\", "/"));

it("declares no side effects, so a bundle keeps only what it imports", () => {
  expect(pkg.sideEffects).toBe(false);
});

it("publishes every file its exports name, and the registry", () => {
  expect(pkg.files).toEqual(["src", "registry.json"]);
  expect(pkg.exports).toEqual({ ".": "./src/index.ts", "./registry.json": "./registry.json" });
});

it("imports only its own files and its declared peer, @notcho/sdk", () => {
  expect(Object.keys(pkg.peerDependencies)).toEqual(["@notcho/sdk"]);
  expect(pkg.dependencies).toBeUndefined();
  const specifiers = sources.flatMap((file) =>
    [...readFileSync(new URL(file, src), "utf8").matchAll(/(?:from "|@jsxImportSource )([^"\s]+)/g)].map((m) => m[1]),
  );
  for (const specifier of specifiers) expect(specifier).toMatch(/^(\.\.?\/([\w-]+\/)?[\w-]+\.tsx?|@notcho\/sdk)$/);
  expect(specifiers).toContain("@notcho/sdk");
});

describe("registry.json, the components `notcho add` copies", () => {
  const registry = JSON.parse(readFileSync(new URL("registry.json", root), "utf8")) as {
    version: number;
    components: { name: string; files: string[]; dependencies: string[] }[];
  };
  const names = registry.components.map((c) => c.name);

  it("lists every component file once, by its exported name", () => {
    expect(registry.version).toBe(1);
    expect(names).toEqual([
      "Avatar",
      "Badge",
      "Card",
      "Checkbox",
      "Chip",
      "Countdown",
      "Gauge",
      "Grid",
      "InlineAlert",
      "Link",
      "LiveDot",
      "MediaControls",
      "RadioGroup",
      "Section",
      "SegmentedControl",
      "Skeleton",
      "Spinner",
      "Stat",
      "Stepper",
      "Tabs",
      "Toast",
    ]);
    expect(registry.components.flatMap((c) => c.files).sort()).toEqual(
      sources
        .filter((f) => f.startsWith("components/"))
        .map((f) => `src/${f}`)
        .sort(),
    );
    const index = readFileSync(new URL("index.ts", src), "utf8");
    for (const name of names) expect(index).toMatch(new RegExp(`\\b${name}\\b`));
    expect(new Set(names).size).toBe(names.length);
  });

  it("names, for each, the kit components its files import", () => {
    const byFile = new Map(registry.components.flatMap((c) => c.files.map((f) => [f.replace(/^src\/components\/|\.tsx$/g, ""), c.name])));
    for (const { name, files, dependencies } of registry.components) {
      const imported = files.flatMap((file) =>
        [...readFileSync(new URL(file, root), "utf8").matchAll(/from "\.\/([\w-]+)\.tsx"/g)].map((m) => byFile.get(m[1] as string)),
      );
      expect(dependencies, name).toEqual(imported);
      for (const dependency of dependencies) expect(names).toContain(dependency);
    }
  });

  it("lists only files that exist", () => {
    for (const file of registry.components.flatMap((c) => c.files)) expect(existsSync(new URL(file, root))).toBe(true);
  });
});
