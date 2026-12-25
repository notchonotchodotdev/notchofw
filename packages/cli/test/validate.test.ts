import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { EXIT } from "../src/cli.ts";
import { report, validateCommand } from "../src/validate.ts";
import { fakePorts } from "./fakes.ts";

const root = join("/", "Users", "me", "my plugin");
const manifest = {
  schemaVersion: 1,
  id: "com.example.focus",
  name: "Focus",
  version: "1.0.0",
  category: "widget",
  presentation: "on-demand",
  engines: { notcho: "^1.0.0" },
  permissions: ["storage"],
};
const goodSource =
  'import { storage, Button } from "@notcho/sdk";\nstorage.set("k", 1);\nexport const b = <Button icon="play" accessibilityLabel="Play" />;';

function project(files: Record<string, string | undefined> = {}) {
  const all: Record<string, string | undefined> = {
    "notcho.json": JSON.stringify(manifest),
    "dist/index.js": "export default {};",
    "src/index.tsx": goodSource,
    ...files,
  };
  const entries = Object.entries(all).filter((e): e is [string, string] => e[1] !== undefined);
  return fakePorts({ cwd: root, files: Object.fromEntries(entries.map(([name, code]) => [join(root, ...name.split("/")), code])) });
}

async function run(files: Record<string, string | undefined> = {}, flags: string[] = []) {
  const fake = project(files);
  const code = await validateCommand(fake.ports).run({ project: root, projects: [root], flags: new Set(flags), operands: [] });
  return { code, out: fake.out, err: fake.err };
}

describe("notcho validate (spec §18)", () => {
  it("prints a finding without a file, a tool's failure, as its level and message", () => {
    const fake = fakePorts({ cwd: "/" });
    expect(report([{ level: "error", message: "bun build failed" }], fake.ports, "notcho build")).toBe(EXIT.failure);
    expect(fake.out).toEqual(["error: bun build failed", "notcho build: 1 error, 0 warnings"]);
  });

  it("declares its --json flag", () => {
    const command = validateCommand(project().ports);
    expect(command.name).toBe("validate");
    expect(command.summary).toBe("check the manifest, bundle, accessibility and permission usage");
    expect(command.flags).toEqual({ "--json": "print the report as JSON, for CI" });
  });

  it("passes a good project", async () => {
    expect(await run()).toEqual({ code: EXIT.ok, out: ["notcho validate: no problems found"], err: [] });
  });

  it("reports every failure, not only the first, and fails", async () => {
    const result = await run({
      "notcho.json": JSON.stringify({ ...manifest, name: "", permissions: ["storage", "openUrl"] }),
      "dist/index.js": 'import x from "y";\nprocess.exit();',
      "src/index.tsx": 'import { notch as n, Button } from "@notcho/sdk";\nn.expand();\nexport const b = <Button icon="play" />;',
    });
    expect(result).toEqual({
      code: EXIT.failure,
      out: [
        "notcho.json: error: name: a name is 1 to 40 characters",
        'dist/index.js:1:1: error: import of "y": a bundle is one file with no imports, since the sandbox has no module loader',
        "dist/index.js:2:1: error: `process` is not available in the sandbox",
        "src/index.tsx:3:18: error: an icon-only Button needs an accessibilityLabel for VoiceOver",
        "src/index.tsx:2:1: error: `notch.expand` needs the `notch.alert` permission: add `notch.alert` to permissions in notcho.json",
        "notcho.json: warning: the `storage` permission is declared but never used",
        "notcho.json: warning: the `openUrl` permission is declared but never used",
        "notcho validate: 5 errors, 2 warnings",
      ],
      err: [],
    });
  });

  it("passes with warnings", async () => {
    const result = await run({ "src/index.tsx": "export {};" });
    expect(result).toEqual({
      code: EXIT.ok,
      out: ["notcho.json: warning: the `storage` permission is declared but never used", "notcho validate: 0 errors, 1 warning"],
      err: [],
    });
  });

  it("counts a permission @notcho/ui's Link uses for the plugin: needed where Link is used, else warned unused", async () => {
    const ui = {
      "node_modules/@notcho/ui/package.json": JSON.stringify({ exports: { ".": "./index.tsx" }, peerDependencies: { "@notcho/sdk": "*" } }),
      "node_modules/@notcho/ui/index.tsx": [
        'import { openUrl, Text } from "@notcho/sdk";',
        'export { Badge } from "./badge.tsx";',
        "export const Link = ({ href }) => <Text value={href} onPress={() => openUrl(href)} />;",
      ].join("\n"),
      "node_modules/@notcho/ui/badge.tsx": "// openUrl\nexport const Badge = () => null;",
      "notcho.json": JSON.stringify({ ...manifest, permissions: ["openUrl"] }),
    };
    const link = 'import { Link } from "@notcho/ui";\nexport const a = <Link href="https://x.dev" />;';
    expect(await run({ ...ui, "src/index.tsx": link })).toEqual({ code: EXIT.ok, out: ["notcho validate: no problems found"], err: [] });
    const badge = 'import { Badge } from "@notcho/ui";\nexport const a = <Badge />;';
    expect((await run({ ...ui, "src/index.tsx": badge })).out).toEqual([
      "notcho.json: warning: the `openUrl` permission is declared but never used",
      "notcho validate: 0 errors, 1 warning",
    ]);
    const undeclared = await run({ ...ui, "notcho.json": JSON.stringify({ ...manifest, permissions: [] }), "src/index.tsx": link });
    expect(undeclared.out).toEqual([
      "src/index.tsx:2:19: error: `openUrl` needs the `openUrl` permission: add `openUrl` to permissions in notcho.json",
      "notcho validate: 1 error, 0 warnings",
    ]);
  });

  it("counts network as used when the bundle calls fetch, as an npm package's API client does, not when it only tests for it", async () => {
    const files = {
      "notcho.json": JSON.stringify({ ...manifest, permissions: ["network"], network: { hosts: ["api.example.com"] } }),
      "src/index.tsx": 'import { quote } from "quotes-client";\nexport const q = quote;',
    };
    const client = 'const quote = () => fetch("https://api.example.com/quote");\nexport default { quote };';
    expect(await run({ ...files, "dist/index.js": client })).toEqual({
      code: EXIT.ok,
      out: ["notcho validate: no problems found"],
      err: [],
    });
    const tested = 'export default { ok: typeof fetch === "function" };';
    expect((await run({ ...files, "dist/index.js": tested })).out).toEqual([
      "notcho.json: warning: the `network` permission is declared but never used",
      "notcho validate: 0 errors, 1 warning",
    ]);
  });

  it("prints a JSON report for CI with --json", async () => {
    const result = await run({ "src/index.tsx": 'import { openUrl } from "@notcho/sdk";\nopenUrl("x");' }, ["--json"]);
    expect(result.code).toBe(EXIT.failure);
    expect(result.out).toHaveLength(1);
    expect(JSON.parse(result.out[0] as string)).toEqual({
      ok: false,
      errors: 1,
      warnings: 1,
      findings: [
        {
          level: "error",
          file: "src/index.tsx",
          line: 2,
          column: 1,
          message: "`openUrl` needs the `openUrl` permission: add `openUrl` to permissions in notcho.json",
        },
        { level: "warning", file: "notcho.json", message: "the `storage` permission is declared but never used" },
      ],
    });
    const good = await run({}, ["--json"]);
    expect(good.code).toBe(EXIT.ok);
    expect(JSON.parse(good.out[0] as string)).toEqual({ ok: true, errors: 0, warnings: 0, findings: [] });
  });

  it("asks for a build when there is no bundle", async () => {
    expect((await run({ "dist/index.js": undefined })).out).toEqual([
      "dist/index.js: error: no bundle: run notcho build first",
      "notcho validate: 1 error, 0 warnings",
    ]);
  });

  it("asks for an entry point when there is none, and finds the other entry names", async () => {
    expect((await run({ "src/index.tsx": undefined })).out).toEqual([
      "src/index.tsx: error: no entry point: add src/index.tsx (or .ts, .jsx, .js)",
      "notcho validate: 1 error, 0 warnings",
    ]);
    for (const entry of ["src/index.ts", "src/index.jsx", "src/index.js"]) {
      const source = 'import { storage } from "@notcho/sdk";\nstorage.keys();';
      expect((await run({ "src/index.tsx": undefined, [entry]: source })).code, entry).toBe(EXIT.ok);
    }
  });

  it("refuses images the package doesn't have", async () => {
    const source = `${goodSource}\nimport { Image } from "@notcho/sdk";\nexport const i = <><Image accessibilityHidden src="assets/logo.png" /><Image accessibilityHidden src="assets/sub/a b.png" /></>;`;
    expect((await run({ "src/index.tsx": source, "assets/sub/a b.png": "png" })).out).toEqual([
      "src/index.tsx:5:20: error: assets/logo.png is missing: an Image shows it",
      "notcho validate: 1 error, 0 warnings",
    ]);
    expect((await run({ "src/index.tsx": source, "assets/sub/a b.png": "png", "assets/logo.png": "png" })).code).toBe(EXIT.ok);
  });

  it("refuses images notcho pack would leave out", async () => {
    const images = ["assets", "logo.png", "assets/logo.svg", "assets/con.png", "./assets/a.png", "assets//a.png", "assets/sub./a.png"];
    const source = `${goodSource}\nimport { Image } from "@notcho/sdk";\nexport const i = <>${images.map((src) => `<Image accessibilityHidden src="${src}" />`).join("")}</>;`;
    const files = Object.fromEntries(images.map((src) => [src, "png"]));
    expect((await run({ "src/index.tsx": source, ...files })).out).toEqual([
      "src/index.tsx:5:20: error: assets won't be packed: an Image shows files under assets/ only",
      "src/index.tsx:5:62: error: logo.png won't be packed: an Image shows files under assets/ only",
      "src/index.tsx:5:106: error: assets/logo.svg won't be packed: assets/ holds PNG, JPEG, GIF and WebP images only",
      "src/index.tsx:5:157: error: assets/con.png won't be packed: a reserved file name on Windows",
      "src/index.tsx:5:207: error: ./assets/a.png won't be packed: an Image shows files under assets/ only",
      "src/index.tsx:5:257: error: assets//a.png won't be packed: a package path has no empty, `.` or `..` segment",
      "src/index.tsx:5:306: error: assets/sub./a.png won't be packed: a reserved file name on Windows",
      "notcho validate: 7 errors, 0 warnings",
    ]);
  });

  it("skips the permission checks when the manifest can't be read", async () => {
    expect((await run({ "notcho.json": "{" })).out).toEqual([
      expect.stringMatching(/^notcho\.json:1:2: error: not valid JSON: /),
      "notcho validate: 1 error, 0 warnings",
    ]);
    expect((await run({ "notcho.json": undefined })).out[0]).toBe("notcho.json:1:1: error: not valid JSON: Unexpected end of JSON input");
  });
});
