import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { create } from "../src/create.ts";
import { createNodePorts } from "../src/node-ports.ts";
import { TEMPLATES } from "../src/templates.ts";

// Each template, generated, then built, linted, tested against the real core and packed with this repository's
// packages, as `bun install` would link them once they are published (T-1210's done-when, short of the registry).
const repo = fileURLToPath(new URL("../../..", import.meta.url));
const notcho = join(repo, "packages", "cli", "src", "bin.ts");
// Run by path: on Windows the linked .bin launcher looks for Biome inside the project.
const biome = join(repo, "node_modules", "@biomejs", "biome", "bin", "biome");
const work = mkdtempSync(join(tmpdir(), "create notcho app "));
afterAll(() => rmSync(work, { recursive: true, force: true }));

beforeAll(() => {
  const built = spawnSync("cargo", ["build", "--quiet", "-p", "notcho-test-host"], { cwd: repo, encoding: "utf8" });
  expect(built.status, built.stderr).toBe(0);
});

const testHost = join(repo, "target", "debug", process.platform === "win32" ? "notcho-test-host.exe" : "notcho-test-host");

function run(command: string, args: string[], cwd: string) {
  const env = { ...process.env, NOTCHO_TEST_HOST: testHost };
  const result = spawnSync(command, args, { cwd, encoding: "utf8", env });
  return { code: result.status, output: `${result.stdout}${result.stderr}` };
}

/** Links what `bun install` would install: the repository's packages and its TypeScript (junctions work on Windows unprivileged). */
function install(project: string) {
  const modules = join(project, "node_modules");
  mkdirSync(join(modules, "@notcho"), { recursive: true });
  for (const [name, folder] of [
    ["sdk", "sdk"],
    ["test", "testing"],
    ["cli", "cli"],
  ]) {
    symlinkSync(join(repo, "packages", folder as string), join(modules, "@notcho", name as string), "junction");
  }
  for (const name of ["typescript", ".bin"]) {
    symlinkSync(join(repo, "node_modules", name), join(modules, name), "junction");
  }
}

describe("create-notcho-app's templates (spec §18)", () => {
  for (const template of Object.keys(TEMPLATES)) {
    it(`generates ${template}, which builds, validates, lints, passes its tests and packs`, async () => {
      const ports = { ...createNodePorts("0.0.0"), cwd: work };
      expect(await create([`my-${template}`, "--template", template], ports)).toBe(0);
      const project = join(work, `my-${template}`);
      install(project);

      const build = run("bun", [notcho, "build"], project);
      expect(build.code, build.output).toBe(0);
      expect(existsSync(join(project, ".notcho", "es2023.d.ts"))).toBe(true);

      const validate = run("bun", [notcho, "validate"], project);
      expect(validate.code, validate.output).toBe(0);

      const lint = run("bun", [biome, "check", "."], project);
      expect(lint.code, lint.output).toBe(0);

      const test = run("bun", [notcho, "test"], project);
      expect(test.code, test.output).toBe(0);

      const pack = run("bun", [notcho, "pack"], project);
      expect(pack.code, pack.output).toBe(0);
      expect(existsSync(join(project, `com.example.my-${template}-0.1.0.notchoplugin`))).toBe(true);
    });
  }

  it("compiles plugins without what the sandbox lacks: Intl, eval, Node and DOM APIs fail to type-check", async () => {
    const ports = { ...createNodePorts("0.0.0"), cwd: work };
    expect(await create(["no-intl"], ports)).toBe(0);
    const project = join(work, "no-intl");
    install(project);
    const source = join(project, "src", "index.tsx");
    writeFileSync(
      source,
      `import { definePlugin, Text } from "@notcho/sdk";
const a = new Intl.NumberFormat();
const b = eval("1");
const c = document.title;
const d = process.env;
export default definePlugin({ expanded: () => <Text>{String([a, b, c, d])}</Text> });
`,
    );
    const build = run("bun", [notcho, "build"], project);
    expect(build.code).toBe(1);
    for (const name of ["Intl", "eval", "document", "process"]) expect(build.output).toContain(`'${name}'`);
  });
});
