import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, expect, it } from "vitest";
import { create } from "../../create-notcho-app/src/create.ts";
import { createNodePorts } from "../../create-notcho-app/src/node-ports.ts";

// @notcho/ui ships TypeScript source, so a plugin's `tsc` checks all of it against the plugin's tsconfig: the
// sandbox's ES2023 and globals (§11.6), not the DOM or Node. Every export must type-check there, as a plugin sees it.
const repo = fileURLToPath(new URL("../../..", import.meta.url));
const notcho = join(repo, "packages", "cli", "src", "bin.ts");
const work = mkdtempSync(join(tmpdir(), "notcho ui sandbox types "));
afterAll(() => rmSync(work, { recursive: true, force: true }));

function run(command: string, args: string[], cwd: string) {
  const result = spawnSync(command, args, { cwd, encoding: "utf8" });
  return { code: result.status, output: `${result.stdout}${result.stderr}` };
}

it("type-checks every export under a new plugin's tsconfig (noLib, the sandbox's library and globals)", async () => {
  expect(await create(["a-plugin"], { ...createNodePorts("0.0.0"), cwd: work })).toBe(0);
  const project = join(work, "a-plugin");
  const modules = join(project, "node_modules");
  mkdirSync(join(modules, "@notcho"), { recursive: true });
  for (const name of ["sdk", "ui"]) symlinkSync(join(repo, "packages", name), join(modules, "@notcho", name), "junction");
  for (const name of ["typescript", ".bin"]) symlinkSync(join(repo, "node_modules", name), join(modules, name), "junction");
  writeFileSync(
    join(project, "src", "index.tsx"),
    `import { definePlugin, Text } from "@notcho/sdk";
import * as ui from "@notcho/ui";

export default definePlugin({ expanded: () => <Text value={Object.keys(ui).join(", ")} /> });
`,
  );

  const types = run("bun", [notcho, "types"], project);
  expect(types.code, types.output).toBe(0);
  const tsc = run("bun", ["x", "tsc", "--noEmit", "--pretty", "false", "-p", "tsconfig.src.json"], project);
  expect(tsc.output).toBe("");
  expect(tsc.code).toBe(0);
});
