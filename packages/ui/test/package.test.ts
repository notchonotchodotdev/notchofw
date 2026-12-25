import { readdirSync, readFileSync } from "node:fs";
import { expect, it } from "vitest";

// The package publishes its source (spec §11.9), so it must work installed outside the repository.
const root = new URL("../", import.meta.url);
const pkg = JSON.parse(readFileSync(new URL("package.json", root), "utf8"));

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
  const src = new URL("src/", root);
  const specifiers = readdirSync(src).flatMap((file) =>
    [...readFileSync(new URL(file, src), "utf8").matchAll(/(?:from "|@jsxImportSource )([^"\s]+)/g)].map((m) => m[1]),
  );
  for (const specifier of specifiers) expect(specifier).toMatch(/^(\.\/[\w-]+\.tsx?|@notcho\/sdk)$/);
  expect(specifiers).toContain("@notcho/sdk");
});

it("ships a registry of the components `notcho add` copies, none yet", () => {
  expect(JSON.parse(readFileSync(new URL("registry.json", root), "utf8"))).toEqual({ version: 1, components: [] });
});
