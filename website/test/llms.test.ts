import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import type { SiteConfig } from "vitepress";
import { afterAll, beforeAll, expect, it } from "vitest";
import config, { GUIDES, SITE_URL } from "../.vitepress/config.ts";

// Coding agents load the docs as one file (llms.txt, T-1220): the build writes it from docs/, so it can't drift.
const docs = fileURLToPath(new URL("../../docs", import.meta.url));
const out = mkdtempSync(join(tmpdir(), "notcho site "));
beforeAll(() => config.buildEnd?.({ outDir: out } as SiteConfig));
afterAll(() => rmSync(out, { recursive: true, force: true }));
const guide = (link: string) => readFileSync(join(docs, `${link.slice("/docs/".length)}.md`), "utf8");

it("serves the custom domain's address, which manifests' $schema and the scaffold's AGENTS.md name", () => {
  expect(SITE_URL).toBe("https://notchonotcho.dev");
});

it("writes llms.txt: what notcho is, then a link to each guide and to llms-full.txt", () => {
  const index = readFileSync(join(out, "llms.txt"), "utf8");
  expect(index).toMatch(/^# notcho\n\n> .+\n/);
  for (const { text, link } of GUIDES) expect(index).toContain(`- [${text}](${SITE_URL}${link})`);
  expect(index).toContain(`${SITE_URL}/llms-full.txt`);
});

it("writes llms-full.txt: every guide's Markdown, in the sidebar's order", () => {
  const full = readFileSync(join(out, "llms-full.txt"), "utf8");
  const at = GUIDES.map(({ link }) => full.indexOf(guide(link)));
  expect(at.every((index) => index >= 0)).toBe(true);
  expect(at).toEqual([...at].sort((a, b) => a - b));
});
