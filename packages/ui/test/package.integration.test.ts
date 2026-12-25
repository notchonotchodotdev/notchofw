import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, expect, it } from "vitest";

// Packs @notcho/ui and unpacks it into a project outside the repo (its path has spaces), next to the SDK as its
// peer, then bundles from it the way `notcho build` does: nothing may point back into the repo.
const ui = fileURLToPath(new URL("..", import.meta.url));
const sdk = fileURLToPath(new URL("../../sdk", import.meta.url));
const work = mkdtempSync(join(tmpdir(), "notcho ui package "));
const project = join(work, "a plugin");
const installed = join(project, "node_modules", "@notcho", "ui");
afterAll(() => rmSync(work, { recursive: true, force: true }));

function run(command: string, args: string[], cwd: string): string {
  const result = spawnSync(command, args, { cwd, encoding: "utf8" });
  expect(result.status, `${command} ${args.join(" ")}\n${result.stdout}${result.stderr}`).toBe(0);
  return result.stdout;
}

function bundle(name: string, source: string): string {
  writeFileSync(join(project, `${name}.ts`), source);
  run("bun", ["build", `${name}.ts`, "--external", "@notcho/sdk", "--external", "@notcho/sdk/*", "--outfile", `${name}.js`], project);
  return readFileSync(join(project, `${name}.js`), "utf8");
}

beforeAll(() => {
  run("bun", ["pm", "pack", "--destination", work], ui);
  const tarball = readdirSync(work).find((name) => name.endsWith(".tgz")) as string;
  mkdirSync(installed, { recursive: true });
  // From inside the target, with "/" only: Windows tar reads "C:" as a host, and GNU tar mangles "\\".
  run("tar", ["-xzf", relative(installed, join(work, tarball)).split(sep).join("/"), "--strip-components=1"], installed);
  symlinkSync(sdk, join(project, "node_modules", "@notcho", "sdk"), "junction");
  writeFileSync(join(project, "package.json"), JSON.stringify({ name: "a-plugin", private: true, type: "module" }));
});

it("names a published version of its peer, not the workspace", () => {
  const pkg = JSON.parse(readFileSync(join(installed, "package.json"), "utf8"));
  expect(pkg.peerDependencies["@notcho/sdk"]).not.toMatch(/^workspace:/);
  expect(readdirSync(installed).sort()).toEqual(["package.json", "registry.json", "src"]);
});

it("leaves the theme context out of a bundle that imports only variants", () => {
  const out = bundle("only-variants", `import { variants } from "@notcho/ui";\nconsole.log(variants({ base: {}, variants: {} })());\n`);
  expect(out).toContain("function variants(");
  expect(out).not.toContain("ThemeProvider");
  expect(out).not.toContain("@notcho/sdk");
});

it("compiles ThemeProvider's JSX against the SDK's runtime without the plugin's tsconfig", () => {
  const out = bundle("provider", `import { ThemeProvider, useTheme } from "@notcho/ui";\nconsole.log(ThemeProvider, useTheme);\n`);
  expect(out).toMatch(/from "@notcho\/sdk\/jsx-(dev-)?runtime"/);
  expect(out).not.toContain("react");
});
