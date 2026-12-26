import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { analyseSources } from "../src/sources.ts";

const project = join("/", "my plugin");
const src = (name: string) => join(project, "src", name);

/** Analyses a project of `files` (names under src/) from src/index.tsx; uses read as "file:line:col api→permission". */
function analyse(files: Record<string, string>) {
  const contents = new Map(Object.entries(files).map(([name, code]) => [src(name), code]));
  const result = analyseSources(project, src("index.tsx"), (path) => contents.get(path));
  return {
    uses: result.uses.map((u) => `${u.file}:${u.line}:${u.column} ${u.api}→${u.permission}`),
    findings: result.findings.map((f) => `${f.level} ${f.file}:${f.line}:${f.column} ${f.message}`),
  };
}
const uses = (files: Record<string, string>) => analyse(files).uses;

describe("permission usage in the sources (spec §18)", () => {
  it("finds each permissioned API, at its location", () => {
    const code = [
      'import { notch, storage, clipboard, openUrl, persistedStore } from "@notcho/sdk";',
      "notch.expand();",
      "notch.setActive(true);",
      "storage.set('k', 1);",
      "storage.get('k');",
      "clipboard.readText();",
      "clipboard.writeText('x');",
      "openUrl('https://example.com');",
      "persistedStore('k', 0);",
      "fetch('https://example.com');",
    ].join("\n");
    expect(uses({ "index.tsx": code })).toEqual([
      "src/index.tsx:2:1 notch.expand→notch.alert",
      "src/index.tsx:4:1 storage.set→storage",
      "src/index.tsx:5:1 storage.get→storage",
      "src/index.tsx:6:1 clipboard.readText→clipboard.read",
      "src/index.tsx:7:1 clipboard.writeText→clipboard.write",
      "src/index.tsx:8:1 openUrl→openUrl",
      "src/index.tsx:9:1 persistedStore→storage",
      "src/index.tsx:10:1 fetch→network",
    ]);
  });

  it("follows alias and namespace imports, and string-keyed members", () => {
    const code = [
      'import { notch as n, clipboard as c } from "@notcho/sdk";',
      'import * as sdk from "@notcho/sdk";',
      "n.expand();",
      "sdk.clipboard.writeText('x');",
      "c['readText']();",
      "sdk.storage;",
      "sdk.notch.collapse();",
    ].join("\n");
    expect(uses({ "index.tsx": code })).toEqual([
      "src/index.tsx:3:1 notch.expand→notch.alert",
      "src/index.tsx:4:1 clipboard.writeText→clipboard.write",
      "src/index.tsx:5:1 clipboard.readText→clipboard.read",
      "src/index.tsx:6:1 storage→storage",
    ]);
  });

  it("follows re-exports through the project's own modules", () => {
    const files = {
      "index.tsx": [
        'import { n, clip, everything, local, Store } from "./api";',
        'import * as api from "./api.ts";',
        'import { openUrl as open } from "./deep";',
        "n.expand();",
        "clip.readText();",
        "everything.storage.keys();",
        "local.writeText('x');",
        "open('https://x.dev');",
        "api.persistedStore('k', 1);",
        "Store;",
        'import { j } from "./j";',
        'import { k } from "./k";',
        'import { second } from "./stars";',
        "j.expand(); k.expand(); second.expand();",
        "n?.expand();",
      ].join("\n"),
      "api.ts": [
        'export { notch as n } from "@notcho/sdk";',
        'export { clipboard as clip } from "@notcho/sdk";',
        'export * as everything from "@notcho/sdk";',
        'import { clipboard } from "@notcho/sdk";',
        "export { clipboard as local };",
        'export * from "./more.js";',
        "export const Store = 1;",
      ].join("\n"),
      "more.ts": 'export { persistedStore } from "@notcho/sdk";',
      "deep/index.ts": 'export * from "@notcho/sdk";',
      "j.jsx": 'export { notch as j } from "@notcho/sdk";',
      "k.js": 'export { notch as k } from "@notcho/sdk";',
      "stars.ts": 'export * from "./k";\nexport { notch as second } from "@notcho/sdk";\nexport * from "./empty";',
      "empty.ts": "export {};",
    };
    expect(uses(files)).toEqual([
      "src/index.tsx:4:1 notch.expand→notch.alert",
      "src/index.tsx:5:1 clipboard.readText→clipboard.read",
      "src/index.tsx:6:1 storage.keys→storage",
      "src/index.tsx:7:1 clipboard.writeText→clipboard.write",
      "src/index.tsx:8:1 openUrl→openUrl",
      "src/index.tsx:9:1 persistedStore→storage",
      "src/index.tsx:14:1 notch.expand→notch.alert",
      "src/index.tsx:14:13 notch.expand→notch.alert",
      "src/index.tsx:14:25 notch.expand→notch.alert",
      "src/index.tsx:15:1 notch.expand→notch.alert",
    ]);
  });

  it("does not count a re-export, a shadowing local, a type or a property name as a use", () => {
    const files = {
      "index.tsx": [
        'import { notch, storage, clipboard } from "@notcho/sdk";',
        'import type { Display } from "@notcho/sdk";',
        'export { storage } from "@notcho/sdk";',
        "export { clipboard };",
        "function f(notch: { expand(): void }) { notch.expand(); }",
        "const fetch = (u: string) => u;",
        "fetch('x');",
        "const o = { openUrl: 1, storage: 2 };",
        "o.storage;",
        "let d: Display | undefined;",
        "if (typeof globalThis.fetch === 'function') {}",
        "notch.setActive(true);",
        'import { persistedStore } from "@notcho/sdk";',
        "export { persistedStore as keep };",
        'import type { openUrl } from "@notcho/sdk";',
        "type Open = typeof openUrl;",
        'const readText = "writeText";',
        "clipboard[readText]();",
      ].join("\n"),
    };
    expect(uses(files)).toEqual([]);
  });

  it("reads string-named imports and ignores computed members and default imports it can't follow", () => {
    const files = {
      "index.tsx": [
        'import { "notch" as n } from "@notcho/sdk";',
        'import d, { x, y, z } from "./m";',
        "n[key]();",
        "d.expand();",
        "x.expand(); y.expand(); z.expand();",
      ].join("\n"),
      "m.ts":
        'export default 1;\nexport * from "lib";\nexport * as x from "lib";\nexport { y } from "lib";\nexport { notch as "z" } from "@notcho/sdk";',
    };
    expect(uses(files)).toEqual(["src/index.tsx:5:25 notch.expand→notch.alert"]);
  });

  it("ignores modules outside the entry's imports, cycles, and imports it can't resolve", () => {
    const files = {
      "index.tsx":
        'import { a } from "./a";\nimport { gone } from "./missing";\nimport lib from "some-lib";\nimport { x } from "lib";\na.expand();\ngone.expand();\nlib.fetch();\nx.expand();',
      "lib.ts": 'export { notch as x } from "@notcho/sdk";',
      "a.ts": 'export { a } from "./b";',
      "b.ts": 'export { a } from "./a";\nexport { b } from "./b";',
      "index.test.tsx": 'import { notch } from "@notcho/sdk";\nnotch.expand();',
    };
    expect(analyse(files)).toEqual({ uses: [], findings: [] });
  });

  it("reports a source file that doesn't parse, and still analyses the others", () => {
    const files = {
      "index.tsx": 'import "./broken";\nimport "./other";\nimport { openUrl } from "@notcho/sdk";\nopenUrl("x");',
      "other.ts": 'import "./broken.ts";',
      "broken.ts": "const = 1;",
    };
    expect(analyse(files)).toEqual({
      uses: ["src/index.tsx:4:1 openUrl→openUrl"],
      findings: [expect.stringMatching(/^error src\/broken\.ts:1:7 not valid JavaScript: /)],
    });
  });

  it("parses TypeScript without JSX in .ts files", () => {
    const files = { "index.tsx": 'import { x } from "./cast";\nx;', "cast.ts": "export const x = <number>(1 as unknown);" };
    expect(analyse(files)).toEqual({ uses: [], findings: [] });
  });
});

describe("accessibility in the sources", () => {
  const button = (jsx: string) =>
    analyse({
      "index.tsx": `import { Button, Icon, Menu } from "@notcho/sdk";\nimport * as sdk from "@notcho/sdk";\nexport const x = ${jsx};`,
    }).findings;

  it("refuses an icon-only Button without an accessibilityLabel", () => {
    expect(button('<Button icon="play" />')).toEqual([
      "error src/index.tsx:3:18 an icon-only Button needs an accessibilityLabel for VoiceOver",
    ]);
    expect(button('<Button icon="play" label="" accessibilityLabel=" " />')).toHaveLength(1);
    expect(button('<Button icon="play" accessibilityLabel={""} />')).toHaveLength(1);
    expect(button('<sdk.Button icon="play"></sdk.Button>')).toHaveLength(1);
    expect(button('<Button icon="play" xlink:label="Start" />')).toHaveLength(1);
  });

  it("refuses an icon-only Menu without a label, as a Button", () => {
    expect(button('<Menu icon="more"><MenuItem label="Share" /></Menu>')).toEqual([
      "error src/index.tsx:3:18 an icon-only Menu needs an accessibilityLabel for VoiceOver",
    ]);
    expect(button('<sdk.Menu icon="more" accessibilityLabel="" />')).toHaveLength(1);
    expect(button('<Menu icon="more" accessibilityLabel="More" />')).toEqual([]);
    expect(button('<Menu label="More" />')).toEqual([]);
  });

  it("accepts a labelled Button, a Button with an accessibilityLabel, and props it can't see", () => {
    for (const jsx of [
      '<Button icon="play" accessibilityLabel="Start" />',
      '<Button icon="play" accessibilityLabel={label} />',
      '<Button label="Start" icon="play" />',
      '<Button label={"Start"} />',
      "<Button label />",
      '<Button icon="play" label />',
      '<Icon icon="play" />',
      '<Button icon="play" {...props} />',
      "<Button />",
      '<button icon="play" />',
      '<Other icon="play" />',
    ]) {
      expect(button(jsx), jsx).toEqual([]);
    }
  });

  const element = (jsx: string) =>
    analyse({ "index.tsx": `import { Image, Pressable, Stack, Overlay, Text, Icon } from "@notcho/sdk";\nexport const x = ${jsx};` })
      .findings;
  const PRESSABLE = "error src/index.tsx:2:18 a Pressable needs an accessibilityLabel for VoiceOver, or accessibilityHidden";
  const IMAGE =
    "error src/index.tsx:2:18 an Image needs an accessibilityValue saying what it shows, for VoiceOver, or accessibilityHidden if it is decoration";

  it("refuses a Pressable or an Image VoiceOver can't name", () => {
    expect(element('<Pressable onPress={go}><Text value="Go" /></Pressable>')).toEqual([PRESSABLE]);
    expect(element('<Pressable accessibilityLabel=" " />')).toEqual([PRESSABLE]);
    expect(element('<Image src="assets/a.png" />')).toEqual([IMAGE]);
    expect(element('<Image src="assets/a.png" accessibilityValue="" />')).toEqual([IMAGE]);
    // `{false}` shows it to VoiceOver, so it still needs its name.
    expect(element('<Image src="assets/a.png" accessibilityHidden={false} />')).toEqual([IMAGE]);
    expect(element("<Pressable accessibilityHidden={false} />")).toEqual([PRESSABLE]);
  });

  it("accepts a labelled Pressable, a described Image, hidden ones and props it can't see", () => {
    for (const jsx of [
      '<Pressable accessibilityLabel="Go" />',
      "<Pressable accessibilityLabel={label} />",
      "<Pressable accessibilityHidden />",
      "<Pressable {...props} />",
      '<Image src="assets/a.png" accessibilityValue="The logo" accessibilityRole="image" />',
      '<Image src="assets/a.png" accessibilityHidden />',
      '<Image src="assets/a.png" accessibilityHidden={true} />',
      '<Image src="assets/a.png" accessibilityHidden={decorative} />',
      "<Image {...props} />",
    ]) {
      expect(element(jsx), jsx).toEqual([]);
    }
  });

  it("warns on hex text or icon colours under WCAG AA contrast on a hex background that is known", () => {
    expect(element('<Stack background="#777777"><Text value="a" color="#888" /></Stack>')).toEqual([
      "warning src/index.tsx:2:46 #888 on #777777 has a contrast of 1.26:1; WCAG AA needs 4.5:1 for text",
    ]);
    expect(element('<Overlay background="#000000ff"><Stack><Icon name="play" color="#333" /></Stack></Overlay>')).toEqual([
      "warning src/index.tsx:2:57 #333 on #000000ff has a contrast of 1.66:1; WCAG AA needs 3:1 for icons",
    ]);
    expect(element('<Stack background="#fff"><Text value="a" color="#767676" /></Stack>'), "4.54:1 passes").toEqual([]);
    expect(element('<Stack background="#000"><Icon name="play" color="#5a5a5a" /></Stack>'), "3:1 passes").toEqual([]);
  });

  it("checks contrast only where both colours are known, opaque hex", () => {
    for (const jsx of [
      '<Text value="a" color="#111" />',
      '<Stack background="#000"><Text value="a" color="secondary" /></Stack>',
      '<Stack background="black"><Text value="a" color="#111" /></Stack>',
      '<Stack background={bg}><Text value="a" color="#111" /></Stack>',
      '<Stack background="#00000080"><Text value="a" color="#111" /></Stack>',
      '<Stack background="#000"><Text value="a" color="#11111180" /></Stack>',
      '<Stack background="#000"><Stack background={bg}><Text value="a" color="#111" /></Stack></Stack>',
      '<Stack {...box}><Text value="a" color="#111" /></Stack>',
      '<Stack background="#000"><Text {...props} color="#111" /></Stack>',
      '<Card background="#000"><Text value="a" color="#111" /></Card>',
      '<svg:g background="#000"><Text value="a" color="#111" /></svg:g>',
      '<Stack background="#000"><Text value="a" color={fg} /></Stack>',
      '<Stack background="#000"><Text value="a" color="#zzz" /></Stack>',
    ]) {
      expect(element(jsx), jsx).toEqual([]);
    }
  });

  it("finds a Button imported under another name or through a re-export", () => {
    const files = {
      "index.tsx": 'import { Btn } from "./ui";\nexport const x = <Btn icon="play" />;',
      "ui.tsx": 'export { Button as Btn } from "@notcho/sdk";',
    };
    expect(analyse(files).findings).toEqual(["error src/index.tsx:2:18 an icon-only Button needs an accessibilityLabel for VoiceOver"]);
  });
});

describe("what the sandbox can't load, in the sources", () => {
  it("refuses imports of Node built-ins, which the bundler would silently replace", () => {
    const code = [
      'import fs from "node:fs";',
      'import { join } from "path";',
      'import "fs/promises";',
      'export * from "node:os";',
      'export { EventEmitter } from "events";',
      'import type { Stats } from "node:fs";',
      'import lib from "pathlib";',
    ].join("\n");
    expect(analyse({ "index.tsx": code }).findings).toEqual([
      "error src/index.tsx:1:1 `node:fs` is a Node built-in; plugins can't use Node APIs",
      "error src/index.tsx:2:1 `path` is a Node built-in; plugins can't use Node APIs",
      "error src/index.tsx:3:1 `fs/promises` is a Node built-in; plugins can't use Node APIs",
      "error src/index.tsx:4:1 `node:os` is a Node built-in; plugins can't use Node APIs",
      "error src/index.tsx:5:1 `events` is a Node built-in; plugins can't use Node APIs",
    ]);
  });

  it("refuses a dynamic import() the bundler can't inline, and accepts one it can", () => {
    const files = {
      "index.tsx": 'const a = await import("./a");\nconst b = await import("./" + name);\nconst c = await import(name);',
      "a.ts": "export const a = 1;",
    };
    expect(analyse(files).findings).toEqual([
      "error src/index.tsx:2:17 import() needs a string literal, so the bundler can include the module; the sandbox has no module loader",
      "error src/index.tsx:3:17 import() needs a string literal, so the bundler can include the module; the sandbox has no module loader",
    ]);
  });
});

describe("images in the sources (spec §10.5)", () => {
  const images = (jsx: string) => {
    const code = `import { Image } from "@notcho/sdk";\nexport const x = ${jsx.replace("<Image", "<Image accessibilityHidden")};`;
    const result = analyseSources(project, src("index.tsx"), (path) => (path === src("index.tsx") ? code : undefined));
    return {
      assets: result.assets.map((a) => `${a.file}:${a.line}:${a.column} ${a.src}`),
      findings: result.findings.map((f) => f.message),
    };
  };

  it("lists the package assets an Image names", () => {
    expect(images('<Image src="assets/logo.png" />')).toEqual({ assets: ["src/index.tsx:2:18 assets/logo.png"], findings: [] });
    expect(images('<Image src={"assets/a b.png"} width={4} />').assets).toEqual(["src/index.tsx:2:18 assets/a b.png"]);
  });

  it("ignores remote images and sources it can't see", () => {
    for (const jsx of ['<Image src="https://example.com/a.png" />', "<Image src={url} />", "<Image {...props} />", "<Image />"]) {
      expect(images(jsx), jsx).toEqual({ assets: [], findings: [] });
    }
  });

  it("refuses an image path outside the package", () => {
    for (const src of ["../logo.png", "assets/../../logo.png", "/logo.png", "C:\\\\logo.png", "assets\\\\..\\\\..\\\\x.png"]) {
      expect(images(`<Image src="${src}" />`), src).toEqual({
        assets: [],
        findings: ["an Image src is a path inside the package (no `..`, not absolute) or an https: URL"],
      });
    }
  });
});

/** Analyses `files` named from the project folder ("../" for above it), from src/index.tsx; uses as in `analyse`. */
function analyseInstalled(files: Record<string, string>) {
  const contents = new Map(Object.entries(files).map(([name, code]) => [join(project, ...name.split("/")), code]));
  const result = analyseSources(project, src("index.tsx"), (path) => contents.get(path));
  return {
    uses: result.uses.map((u) => `${u.file}:${u.line}:${u.column} ${u.api}→${u.permission}`),
    findings: result.findings.map((f) => `${f.level} ${f.file}:${f.line}:${f.column} ${f.message}`),
  };
}
const UI = "node_modules/@notcho/ui";
const uiPackage = JSON.stringify({ name: "@notcho/ui", exports: { ".": "./src/index.ts" }, peerDependencies: { "@notcho/sdk": "*" } });
/** An installed @notcho/ui whose Link opens URLs, and whose Badge and Card use nothing permissioned. */
const ui = {
  [`${UI}/package.json`]: uiPackage,
  [`${UI}/src/index.ts`]: [
    'export { Link } from "./link.tsx";',
    'export { Badge, Card } from "./badge.tsx";',
    'export * from "./promo.tsx";',
    'export * from "./copy.tsx";',
    'export { Promo as default } from "./promo.tsx";',
    'export * from "./net.ts";',
    'export * from "./broken.ts";',
  ].join("\n"),
  [`${UI}/src/net.ts`]: [
    'import { openUrl } from "@notcho/sdk";',
    'import { Copy } from "./copy.tsx";',
    "export const { unseen } = {};",
    'export const Net = () => fetch("https://x.dev").then(() => openUrl("https://x.dev"));',
    "export { Copy as Clip };",
  ].join("\n"),
  [`${UI}/src/broken.ts`]: "export const = ;",
  [`${UI}/src/link.tsx`]: [
    'import { openUrl, Pressable, Button } from "@notcho/sdk";',
    'import fs from "node:fs";',
    "// storage.set is only named in this comment",
    "export const Link = ({ href }) => <Pressable onPress={() => openUrl(href)}><Button icon='x' /></Pressable>;",
  ].join("\n"),
  [`${UI}/src/badge.tsx`]:
    'import { Text } from "@notcho/sdk";\nexport function Badge() { return <Text value="1" />; }\nexport class Card {}',
  [`${UI}/src/promo.tsx`]: 'import { Link } from "./link.tsx";\nexport const Promo = () => [<Link href="https://x.dev" />, <Link />];',
  [`${UI}/src/copy.tsx`]: [
    'import { clipboard } from "@notcho/sdk";',
    'import { Loop } from "./loop.tsx";',
    "export function Copy() { clipboard.writeText('x'); return Loop; }",
    "export { Loop };",
  ].join("\n"),
  [`${UI}/src/loop.tsx`]: 'import { Copy } from "./copy.tsx";\nexport const Loop = () => Copy;',
};

describe("permission usage through installed component packages (spec §18)", () => {
  it("counts the APIs a package's component uses where the plugin uses the component", () => {
    const code = [
      'import { Link, Badge } from "@notcho/ui";',
      "export const a = <Link href='https://x.dev' />;",
      "export const b = <Badge />;",
    ].join("\n");
    expect(analyseInstalled({ ...ui, "src/index.tsx": code })).toEqual({ uses: ["src/index.tsx:2:19 openUrl→openUrl"], findings: [] });
  });

  it("doesn't count what a package's other components use, nor report problems in the package's code", () => {
    const code = 'import { Badge, Card } from "@notcho/ui";\nexport const b = [<Badge />, Card];';
    expect(analyseInstalled({ ...ui, "src/index.tsx": code })).toEqual({ uses: [], findings: [] });
  });

  it("follows a component's own components and fetch, through namespaces, members, default exports and cycles", () => {
    const code = [
      'import * as ui from "@notcho/ui";',
      'import Promo from "@notcho/ui";',
      "export const a = <ui.Promo />;",
      "export const b = <Promo />;",
      "ui.Copy();",
      "ui.Loop;",
      "ui.Net(); ui.Link.displayName; ui;",
    ].join("\n");
    expect(analyseInstalled({ ...ui, "src/index.tsx": code }).uses).toEqual([
      "src/index.tsx:3:19 openUrl→openUrl",
      "src/index.tsx:4:19 openUrl→openUrl",
      "src/index.tsx:5:1 clipboard.writeText→clipboard.write",
      "src/index.tsx:6:1 clipboard.writeText→clipboard.write",
      "src/index.tsx:7:1 fetch→network",
      "src/index.tsx:7:1 openUrl→openUrl",
      "src/index.tsx:7:11 openUrl→openUrl",
    ]);
  });

  it("follows conditional exports as the browser bundler does: the first of browser, import and default, nested", () => {
    const sdk = { "@notcho/sdk": "*" };
    const pkg = (name: string, exports: unknown) => ({
      [`node_modules/${name}/package.json`]: JSON.stringify({ exports, dependencies: sdk }),
      [`node_modules/${name}/index.js`]: 'import { openUrl } from "@notcho/sdk";\nexport const Link = () => openUrl("https://x.dev");',
      [`node_modules/${name}/other.js`]: "export const Link = () => null;",
    });
    const code = [
      'import { Link as A } from "dotted";',
      'import { Link as B } from "bare";',
      'import { Link as C } from "nested";',
      'import { Link as D } from "fallback";',
      "export const all = [<A />, <B />, <C />, <D />];",
    ].join("\n");
    const files = {
      ...pkg("dotted", { ".": { require: "./other.js", import: "./index.js", default: "./other.js" } }),
      ...pkg("bare", { types: "./index.d.ts", browser: "./index.js", import: "./other.js" }),
      ...pkg("nested", { ".": { import: { types: "./index.d.ts", default: "./index.js" } } }),
      ...pkg("fallback", { ".": { import: { node: "./other.js" }, default: "./index.js" } }),
      "src/index.tsx": code,
    };
    expect(analyseInstalled(files).uses).toEqual([
      "src/index.tsx:5:22 openUrl→openUrl",
      "src/index.tsx:5:29 openUrl→openUrl",
      "src/index.tsx:5:36 openUrl→openUrl",
      "src/index.tsx:5:43 openUrl→openUrl",
    ]);
  });

  it("finds the package in a folder above the project, as Node does", () => {
    const above = Object.fromEntries(Object.entries(ui).map(([name, code]) => [`../${name}`, code]));
    const code = 'import { Link } from "@notcho/ui";\nexport const a = <Link href="https://x.dev" />;';
    expect(analyseInstalled({ ...above, "src/index.tsx": code }).uses).toEqual(["src/index.tsx:2:19 openUrl→openUrl"]);
  });

  it("doesn't follow packages that aren't built on the SDK, that it can't find the entry of, or subpaths", () => {
    const pkg = (name: string, manifest: object) => ({
      [`node_modules/${name}/package.json`]: JSON.stringify(manifest),
      [`node_modules/${name}/index.js`]: 'import { openUrl } from "@notcho/sdk";\nexport const Link = () => openUrl("https://x.dev");',
    });
    const code = [
      'import { Link as A } from "plain";',
      'import { Link as B } from "node-only";',
      'import { Link as G } from "nulled";',
      'import { Link as C } from "missing";',
      'import { Link as D } from "broken";',
      'import { Link as E } from "@notcho/ui/link";',
      'import { Link as F } from "whole";',
      "export const all = [A, B, C, D, E, F, G];",
    ].join("\n");
    const files = {
      ...pkg("plain", { exports: "./index.js" }),
      ...pkg("nulled", { exports: { ".": null }, dependencies: { "@notcho/sdk": "*" } }),
      ...pkg("node-only", { exports: { ".": { node: "./index.js", require: "./index.js" } }, dependencies: { "@notcho/sdk": "*" } }),
      ...pkg("missing", { exports: "./gone.js", dependencies: { "@notcho/sdk": "*" } }),
      "node_modules/broken/package.json": "{",
      ...pkg("whole", { exports: "./index.js", dependencies: { "@notcho/sdk": "*" } }),
      "src/index.tsx": code,
    };
    expect(analyseInstalled(files).uses).toEqual(["src/index.tsx:8:36 openUrl→openUrl"]);
  });
});
