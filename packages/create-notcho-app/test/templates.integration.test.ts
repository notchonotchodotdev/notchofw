import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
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
const here = fileURLToPath(new URL("..", import.meta.url));
const notcho = join(repo, "packages", "cli", "src", "bin.ts");
const tsc = join(repo, "node_modules", "typescript", "bin", "tsc");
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
    ["ui", "ui"],
  ]) {
    symlinkSync(join(repo, "packages", folder as string), join(modules, "@notcho", name as string), "junction");
  }
  for (const name of ["typescript", ".bin"]) {
    symlinkSync(join(repo, "node_modules", name), join(modules, name), "junction");
  }
  // The @types/bun a new project pins, which this package installs to test with.
  mkdirSync(join(modules, "@types"));
  symlinkSync(join(here, "node_modules", "@types", "bun"), join(modules, "@types", "bun"), "junction");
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

      // What an editor checks: tsconfig.json's references, the sources' and the tests' (bun run test's tsc -p tsconfig.test.json).
      const types = run("bun", [tsc, "-b"], project);
      expect(types.code, types.output).toBe(0);
      const pinned = JSON.parse(readFileSync(join(here, "package.json"), "utf8")).devDependencies["@types/bun"];
      expect(JSON.parse(readFileSync(join(project, "package.json"), "utf8")).devDependencies["@types/bun"]).toBe(pinned);

      const test = run("bun", [notcho, "test"], project);
      expect(test.code, test.output).toBe(0);

      const pack = run("bun", [notcho, "pack"], project);
      expect(pack.code, pack.output).toBe(0);
      expect(existsSync(join(project, `com.example.my-${template}-0.1.0.notchoplugin`))).toBe(true);
    });
  }

  it("generates a standalone app whose app section and placeholder icon validate, and builds and lints", async () => {
    const ports = { ...createNodePorts("0.0.0"), cwd: work };
    expect(await create(["my-app", "--standalone"], ports)).toBe(0);
    const project = join(work, "my-app");
    install(project);
    const build = run("bun", [notcho, "build"], project);
    expect(build.code, build.output).toBe(0);
    const validate = run("bun", [notcho, "validate"], project);
    expect(validate.code, validate.output).toBe(0);
    expect(validate.output).toContain("no problems found");
    const lint = run("bun", [biome, "check", "."], project);
    expect(lint.code, lint.output).toBe(0);
  });

  it("inlines a mode's NOTCHO_PUBLIC_ variables, typed, and builds and tests a flavor of notcho.config.ts", async () => {
    const ports = { ...createNodePorts("0.0.0"), cwd: work };
    expect(await create(["flavored"], ports)).toBe(0);
    const project = join(work, "flavored");
    install(project);
    writeFileSync(join(project, ".env.staging"), 'NOTCHO_PUBLIC_GREETING="Hi \\"staging\\""\nSECRET=never bundled\n');
    const source = join(project, "src", "index.tsx");
    writeFileSync(
      source,
      `import { definePlugin, isDevelopment, mode, Text } from "@notcho/sdk";
const greeting = process.env.NOTCHO_PUBLIC_GREETING ?? "none";
export default definePlugin({ expanded: () => <Text>{\`\${greeting} \${mode} \${isDevelopment ? "dev" : "prod"}\`}</Text> });
`,
    );
    writeFileSync(
      join(project, "src", "index.test.tsx"),
      `import { expect, it } from "bun:test";
import { render } from "@notcho/test";

it("runs the flavor the test command names", async () => {
  const rendered = await render(import.meta.dir + "/..");
  expect(rendered.plugins).toEqual(["com.example.flavored.staging"]);
  expect(rendered).toContainText('Hi "staging" staging prod');
  await rendered.unmount();
});
`,
    );
    const build = run("bun", [notcho, "build", "--flavor", "staging"], project);
    expect(build.code, build.output).toBe(0);
    const bundle = readFileSync(join(project, "dist", "index.js"), "utf8");
    // Inlined, whichever quotes Bun prints it in.
    expect(bundle).toMatch(/Hi \\?"staging\\?"/);
    expect(bundle).not.toContain("never bundled");
    expect(bundle).not.toMatch(/\bprocess\b/);
    expect(JSON.parse(readFileSync(join(project, "dist", "notcho.json"), "utf8"))).toMatchObject({
      id: "com.example.flavored.staging",
      name: "Flavored Staging",
      version: "0.1.0-staging",
    });
    expect(readFileSync(join(project, ".notcho", "env.d.ts"), "utf8")).toContain("readonly NOTCHO_PUBLIC_GREETING?: string;");
    const test = run("bun", [notcho, "test", "--flavor", "staging"], project);
    expect(test.code, test.output).toBe(0);
  });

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
const d = process.argv;
export default definePlugin({ expanded: () => <Text>{String([a, b, c, d])}</Text> });
`,
    );
    const build = run("bun", [notcho, "build"], project);
    expect(build.code).toBe(1);
    // process holds only env, the NOTCHO_PUBLIC_ variables the build inlines (.notcho/env.d.ts).
    for (const name of ["Intl", "eval", "document", "argv"]) expect(build.output).toContain(`'${name}'`);
  });

  it("adds @notcho/ui components the project then owns: they compile, bundle, lint and show their diff (notcho add)", async () => {
    const ports = { ...createNodePorts("0.0.0"), cwd: work };
    expect(await create(["with-ui"], ports)).toBe(0);
    const project = join(work, "with-ui");
    install(project);
    // Run from a subfolder; Section and Toast both use other components (Card, InlineAlert).
    const add = run("bun", [notcho, "add", "section", "toast"], join(project, "src"));
    expect(add.code, add.output).toBe(0);
    const copies = join(project, "src", "components", "ui");
    for (const name of ["section", "card", "toast", "inline-alert"]) expect(existsSync(join(copies, `${name}.tsx`)), name).toBe(true);
    expect(readFileSync(join(copies, "section.tsx"), "utf8")).toContain('import { useTheme } from "@notcho/ui";');
    // Every other component too, so the project's lint and type check see them all.
    const registry = JSON.parse(readFileSync(join(repo, "packages", "ui", "registry.json"), "utf8")) as { components: { name: string }[] };
    const rest = registry.components.map(({ name }) => name).filter((name) => !["Section", "Card", "Toast", "InlineAlert"].includes(name));
    const addRest = run("bun", [notcho, "add", ...rest], project);
    expect(addRest.code, addRest.output).toBe(0);

    writeFileSync(
      join(project, "src", "index.tsx"),
      `import { definePlugin, Text } from "@notcho/sdk";
import { Section } from "./components/ui/section.tsx";
import { Toast } from "./components/ui/toast.tsx";

export default definePlugin({
  expanded: () => (
    <Section title="Mine">
      <Text value="Hello" />
      <Toast title="Saved" onDismiss={() => {}} />
    </Section>
  ),
});
`,
    );
    const build = run("bun", [notcho, "build"], project);
    expect(build.code, build.output).toBe(0);
    // The copies are written as the project's Biome formats and organizes them.
    const lint = run("bun", [biome, "check", "."], project);
    expect(lint.code, lint.output).toBe(0);

    writeFileSync(join(copies, "card.tsx"), readFileSync(join(copies, "card.tsx"), "utf8").replace("Groups content", "Holds content"));
    const diff = run("bun", [notcho, "add", "card", "--diff"], project);
    expect(diff.code, diff.output).toBe(0);
    expect(diff.output).toContain("-/** Holds content");
    expect(diff.output).toContain("+/** Groups content");
  });
});
