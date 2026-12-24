import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { beforeAll, describe, expect, it } from "vitest";

// Every example plugin, as its README tells people to run it: built, linted, tested against the real core,
// validated and packed with this repository's packages. Its tests use bun:test, so `notcho test` runs them, not Vitest.
const repo = fileURLToPath(new URL("..", import.meta.url));
const examples = fileURLToPath(new URL(".", import.meta.url));
const notcho = join(repo, "packages", "cli", "src", "bin.ts");
// Run by path: on Windows the linked .bin launcher looks for Biome inside the project.
const biome = join(repo, "node_modules", "@biomejs", "biome", "bin", "biome");
const testHost = join(repo, "target", "debug", process.platform === "win32" ? "notcho-test-host.exe" : "notcho-test-host");
const plugins = readdirSync(examples, { withFileTypes: true })
  .filter((entry) => entry.isDirectory() && existsSync(join(examples, entry.name, "notcho.json")))
  .map((entry) => entry.name);

beforeAll(() => {
  const built = spawnSync("cargo", ["build", "--quiet", "-p", "notcho-test-host"], { cwd: repo, encoding: "utf8" });
  expect(built.status, built.stderr).toBe(0);
});

function run(args: string[], cwd: string) {
  const result = spawnSync("bun", args, { cwd, encoding: "utf8", env: { ...process.env, NOTCHO_TEST_HOST: testHost } });
  return { code: result.status, output: `${result.stdout}${result.stderr}` };
}

describe("the example plugins (spec §17)", () => {
  it("has hello-notch and Focus", () => expect(plugins).toEqual(expect.arrayContaining(["hello-notch", "focus"])));

  for (const name of plugins) {
    it(`${name} builds, lints, passes its tests, validates and packs`, () => {
      const project = join(examples, name);
      for (const args of [
        [notcho, "build"],
        [biome, "check", "."],
        [notcho, "test"],
        [notcho, "validate"],
        [notcho, "pack"],
      ]) {
        const step = run(args, project);
        expect(step.code, `${args.slice(1).join(" ")}: ${step.output}`).toBe(0);
      }
      const { id, version } = JSON.parse(readFileSync(join(project, "notcho.json"), "utf8")) as { id: string; version: string };
      const packed = join(project, `${id}-${version}.notchoplugin`);
      expect(existsSync(packed)).toBe(true);
      rmSync(packed);
    });
  }
});
