import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { create } from "../src/create.ts";
import { createNodePorts } from "../src/node-ports.ts";

// A plugin developed outside the repository (T-1214): in a folder whose path has spaces, its @notcho packages either
// linked from this checkout (`--local`) or installed from their packed tarballs, so nothing they ship may point back
// into the repository. Real `bun install`s, so Biome and TypeScript come from the registry or bun's cache.
const repo = fileURLToPath(new URL("../../..", import.meta.url));
const work = mkdtempSync(join(tmpdir(), "notcho outside "));
afterAll(() => rmSync(work, { recursive: true, force: true }));

beforeAll(() => {
  const built = spawnSync("cargo", ["build", "--quiet", "-p", "notcho-test-host"], { cwd: repo, encoding: "utf8" });
  expect(built.status, built.stderr).toBe(0);
});

const testHost = join(repo, "target", "debug", process.platform === "win32" ? "notcho-test-host.exe" : "notcho-test-host");

function run(args: string[], cwd: string, status = 0) {
  const result = spawnSync("bun", args, { cwd, encoding: "utf8", env: { ...process.env, NOTCHO_TEST_HOST: testHost } });
  expect(result.status, `bun ${args.join(" ")}\n${result.stdout}${result.stderr}`).toBe(status);
}

async function scaffold(name: string, argv: string[] = []): Promise<string> {
  expect(await create([name, "--template", "timer", ...argv], { ...createNodePorts("0.0.0"), cwd: work })).toBe(0);
  return join(work, name);
}

/**
 * Installs the project, which then type-checks before any build (T-1215 F4), type-checks its tests with
 * @notcho/test's matchers on Bun's `expect` (F9), then builds, tests, validates and packs it with the installed `notcho`.
 */
function develop(project: string) {
  run(["install"], project);
  run(["x", "tsc", "-p", "tsconfig.src.json"], project);
  const matchers = join(project, "src", "matchers.test.tsx");
  const uses = (text: string) =>
    `import { expect, test } from "bun:test";\ntest("types the matchers", () => void (() => expect({}).toContainText(${text})));\n`;
  writeFileSync(matchers, uses("1"));
  run(["x", "tsc", "-p", "tsconfig.test.json"], project, 2);
  writeFileSync(matchers, uses('"25:00"'));
  run(["run", "test"], project);
  for (const command of ["build", "validate", "pack"]) run(["run", "notcho", command], project);
  expect(existsSync(join(project, `com.example.${basename(project)}-0.1.0.notchoplugin`))).toBe(true);
}

describe("a plugin outside the repository (spec §18)", () => {
  it("is developed against this checkout with --local", async () => {
    develop(await scaffold("linked", ["--local", repo]));
  });

  it("is developed against the packed packages", async () => {
    const tarballs = join(work, "packed packages");
    const packed: Record<string, string> = {};
    for (const [name, folder] of [
      ["@notcho/sdk", "sdk"],
      ["@notcho/cli", "cli"],
      ["@notcho/test", "testing"],
    ] as const) {
      run(["pm", "pack", "--destination", tarballs], join(repo, "packages", folder));
      packed[name] = `file:${join(tarballs, `${name.slice(1).replace("/", "-")}-0.0.0.tgz`)}`;
    }
    const project = await scaffold("packed");
    const manifest = JSON.parse(readFileSync(join(project, "package.json"), "utf8"));
    Object.assign(manifest.dependencies, { "@notcho/sdk": packed["@notcho/sdk"] });
    Object.assign(manifest.devDependencies, { "@notcho/cli": packed["@notcho/cli"], "@notcho/test": packed["@notcho/test"] });
    // Until they are published, the packages' dependencies on each other (their version, 0.0.0) resolve to the tarballs too.
    manifest.overrides = packed;
    writeFileSync(join(project, "package.json"), JSON.stringify(manifest));
    develop(project);
  });
});
