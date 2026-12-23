import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, expect, it } from "vitest";

// Builds and packs the SDK, then installs the tarball into a fresh project outside the repo (its path has spaces)
// and uses it the way a plugin and `notcho build` do, so nothing in the package may point back into the repo.
const sdk = fileURLToPath(new URL("..", import.meta.url));
const work = mkdtempSync(join(tmpdir(), "notcho sdk package "));
const consumer = join(work, "a plugin");
afterAll(() => rmSync(work, { recursive: true, force: true }));

function run(command: string, args: string[], cwd: string): string {
  const result = spawnSync(command, args, { cwd, encoding: "utf8" });
  expect(result.status, `${command} ${args.join(" ")}\n${result.stdout}${result.stderr}`).toBe(0);
  return result.stdout;
}

let tarball = "";
beforeAll(() => {
  run("bun", ["run", "build"], sdk);
  run("bun", ["pm", "pack", "--destination", work], join(sdk, "dist"));
  tarball = join(work, readdirSync(work).find((name) => name.endsWith(".tgz")) as string);
  mkdirSync(consumer);
  writeFileSync(join(consumer, "package.json"), JSON.stringify({ name: "a-plugin", private: true, type: "module" }));
  run("bun", ["add", tarball], consumer);
});

it("imports every entry point from the installed package under Node", () => {
  writeFileSync(
    join(consumer, "probe.mjs"),
    `import * as sdk from "@notcho/sdk";
import * as jsx from "@notcho/sdk/jsx-runtime";
import * as dev from "@notcho/sdk/jsx-dev-runtime";
import { sandboxLib } from "@notcho/sdk/sandbox-lib";
const lib = sandboxLib((file) => (file === "lib.es2023.d.ts" ? "declare function eval(x: string): any;\\ninterface A {}" : ""));
console.log(JSON.stringify({ abi: sdk.ABI_VERSION, definePlugin: typeof sdk.definePlugin, jsx: typeof jsx.jsx, jsxDEV: typeof dev.jsxDEV, lib }));
`,
  );
  expect(JSON.parse(run(process.execPath, ["probe.mjs"], consumer))).toEqual({
    abi: 1,
    definePlugin: "function",
    jsx: "function",
    jsxDEV: "function",
    lib: "interface A {}\n",
  });
});

it("type-checks a plugin against the installed declarations and the sandbox lib", () => {
  writeFileSync(
    join(consumer, "tsconfig.json"),
    JSON.stringify({
      compilerOptions: {
        target: "ES2023",
        lib: ["ES2023"],
        types: ["@notcho/sdk/sandbox"],
        module: "NodeNext",
        moduleResolution: "NodeNext",
        jsx: "react-jsx",
        jsxImportSource: "@notcho/sdk",
        strict: true,
        noEmit: true,
      },
      include: ["plugin.tsx"],
    }),
  );
  writeFileSync(
    join(consumer, "plugin.tsx"),
    `import { ABI_VERSION, definePlugin, Stack, Text, type PluginDefinition } from "@notcho/sdk";
const abi: 1 = ABI_VERSION;
const definition: PluginDefinition = { expanded: () => <Stack><Text>{String(abi)}</Text></Stack> };
console.log(crypto.randomUUID());
export default definePlugin(definition);
`,
  );
  const tsc = fileURLToPath(new URL("../../../node_modules/typescript/bin/tsc", import.meta.url));
  run(process.execPath, [tsc, "-p", "tsconfig.json"], consumer);
});

it("ships built files and declarations only, no TypeScript source", () => {
  const files = readdirSync(join(consumer, "node_modules/@notcho/sdk"), { recursive: true, encoding: "utf8" });
  expect(files).toContain("sandbox.d.ts");
  expect(files.filter((file) => /(?<!\.d)\.tsx?$/.test(file))).toEqual([]);
});
