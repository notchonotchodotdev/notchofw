import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import type { SiteConfig } from "vitepress";
import { afterAll, expect, it } from "vitest";
import config, { MANIFEST_SCHEMA_PATH } from "../.vitepress/config.ts";

// Manifests point `$schema` at the site (T-1906): the build serves the generated manifest schema at that URL's path.
const repo = fileURLToPath(new URL("../..", import.meta.url));
const generated = readFileSync(join(repo, "crates/notcho-protocol/generated/schema/manifest.schema.json"), "utf8");
const out = mkdtempSync(join(tmpdir(), "notcho site "));
afterAll(() => rmSync(out, { recursive: true, force: true }));

const schemaUrls = [
  ...readdirSync(join(repo, "examples"), { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => join("examples", entry.name, "notcho.json")),
  "docs/manifest.md",
  "spec.md",
  "packages/create-notcho-app/src/create.ts",
].flatMap((file) => [...readFileSync(join(repo, file), "utf8").matchAll(/"?\$schema"?: "(https:[^"]+)"/g)].map(([, url = ""]) => url));

it("finds the $schema of the examples, the guides and the template", () => {
  expect(schemaUrls.length).toBeGreaterThanOrEqual(6);
});

it("serves the generated manifest schema at the path every manifest's $schema names", async () => {
  await config.buildEnd?.({ outDir: out } as SiteConfig);
  expect(readFileSync(join(out, MANIFEST_SCHEMA_PATH), "utf8")).toBe(generated);
  for (const url of schemaUrls) expect(url).toBe(`https://notchonotcho.dev/${MANIFEST_SCHEMA_PATH}`);
});
