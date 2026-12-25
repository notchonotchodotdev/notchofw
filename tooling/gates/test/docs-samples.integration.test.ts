import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, expect, it } from "vitest";
import { create } from "../../../packages/create-notcho-app/src/create.ts";
import { createNodePorts } from "../../../packages/create-notcho-app/src/node-ports.ts";

// Every code block fenced as tsx in docs/*.md is a whole plugin module: it must type-check against the SDK and @notcho/ui under a
// new plugin's tsconfig, so the guides never show code that doesn't compile. Snippets that aren't (tests, fragments)
// are fenced as ts.
const repo = fileURLToPath(new URL("../../..", import.meta.url));
const docs = join(repo, "docs");
const work = mkdtempSync(join(tmpdir(), "notcho docs samples "));
afterAll(() => rmSync(work, { recursive: true, force: true }));

const samples = readdirSync(docs)
  .filter((file) => file.endsWith(".md"))
  .flatMap((file) =>
    [...readFileSync(join(docs, file), "utf8").matchAll(/^```tsx\n([\s\S]*?)^```$/gm)].map(([, code = ""], index) => ({
      name: `${file.slice(0, -".md".length)}-${index + 1}.tsx`,
      code,
    })),
  );

function run(command: string, args: string[], cwd: string) {
  const result = spawnSync(command, args, { cwd, encoding: "utf8" });
  return { code: result.status, output: `${result.stdout}${result.stderr}` };
}

it("finds the samples", () => {
  expect(samples.length).toBeGreaterThan(40);
});

it("type-checks every tsx sample in docs/ as a plugin module", async () => {
  expect(await create(["docs-samples"], { ...createNodePorts("0.0.0"), cwd: work })).toBe(0);
  const project = join(work, "docs-samples");
  const modules = join(project, "node_modules");
  mkdirSync(join(modules, "@notcho"), { recursive: true });
  for (const name of ["sdk", "ui"]) symlinkSync(join(repo, "packages", name), join(modules, "@notcho", name), "junction");
  for (const name of ["typescript", ".bin"]) symlinkSync(join(repo, "node_modules", name), join(modules, name), "junction");
  mkdirSync(join(project, "src", "docs"));
  for (const { name, code } of samples) writeFileSync(join(project, "src", "docs", name), code);

  const types = run("bun", [join(repo, "packages", "cli", "src", "bin.ts"), "types"], project);
  expect(types.code, types.output).toBe(0);
  // Errors name the sample's file, `src/docs/<guide>-<n>.tsx`: the guide and the block's position in it.
  const tsc = run("bun", ["x", "tsc", "--noEmit", "--pretty", "false", "-p", "tsconfig.src.json"], project);
  expect(tsc.output).toBe("");
  expect(tsc.code).toBe(0);
});
