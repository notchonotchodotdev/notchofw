import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { checkBundle } from "../src/bundle.ts";
import { ALLOWED_GLOBALS } from "../src/globals.ts";

const check = (code: string) => checkBundle(code, "dist/index.js").findings;
const messages = (code: string) => check(code).map((f) => `${f.line}:${f.column} ${f.message}`);

describe("the sandbox's globals", () => {
  it("are exactly the ones the sandbox keeps (crates/notcho-sandbox/src/quickjs.rs)", () => {
    const quickjs = readFileSync(new URL("../../../crates/notcho-sandbox/src/quickjs.rs", import.meta.url), "utf8");
    const allowed = [...(quickjs.match(/const ALLOWED_GLOBALS[^;]*;/)?.[0] ?? "").matchAll(/"(\w+)"/g)].map(([, name]) => name);
    expect(allowed).toContain("structuredClone");
    expect([...ALLOWED_GLOBALS].sort()).toEqual(allowed.sort());
  });
});

describe("bundle checks (spec §11.6, §13.2)", () => {
  it("accepts a single-file module that uses only the sandbox's globals", () => {
    const code = `
      const url = new URL("https://example.com");
      function f(process) { return process.env; }
      const window = 1;
      let x = { document: 1, Bun: window }.document;
      try { f(x); } catch (require) { console.log(require, x.navigator); }
      if (typeof document !== "undefined") x = 2;
      setTimeout(() => fetch(url), 0);
      class Plugin { process() { return arguments; } }
      function Made() { return new.target; }
      export const made = Made;
      export { made as alsoMade };
      export default { plugin: new Plugin(), parse: JSON.parse, n: NaN + Infinity, u: undefined, g: globalThis };
    `;
    expect(check(code)).toEqual([]);
  });

  it("lists the globals it uses: called or read, not only feature-tested, nor shadowed", () => {
    const globals = (code: string) => [...checkBundle(code, "dist/index.js").globals].sort();
    expect(globals('fetch("https://x.dev"); JSON.parse("1"); const f = fetch;')).toEqual(["JSON", "fetch"]);
    expect(globals('if (typeof fetch === "function") console.log(1);')).toEqual(["console"]);
    expect(globals("function fetch() {}\nfetch();")).toEqual([]);
    expect(globals("process.exit();")).toEqual(["process"]);
    expect(globals("export const = ;")).toEqual([]);
  });

  it("refuses imports and re-exports, with their location", () => {
    expect(check('import x from "y";\nexport default x;')).toEqual([
      {
        level: "error",
        file: "dist/index.js",
        line: 1,
        column: 1,
        message: 'import of "y": a bundle is one file with no imports, since the sandbox has no module loader',
      },
    ]);
    expect(messages('export * from "a";\nexport { b } from "b";\nexport * as c from "c";\nexport default 1;')).toEqual([
      '1:1 import of "a": a bundle is one file with no imports, since the sandbox has no module loader',
      '2:1 import of "b": a bundle is one file with no imports, since the sandbox has no module loader',
      '3:1 import of "c": a bundle is one file with no imports, since the sandbox has no module loader',
    ]);
  });

  it("refuses dynamic import() and import.meta", () => {
    expect(messages('const m = await import("./m.js");\nconsole.log(import.meta.url);')).toEqual([
      "1:17 dynamic import() is not available in the sandbox",
      "2:13 import.meta is not available in the sandbox",
    ]);
  });

  it("refuses globals the sandbox doesn't have, once per name at its first use", () => {
    expect(
      messages("process.env.X;\nrequire('fs');\nwindow.x = document;\nIntl.DateTimeFormat;\nprocess.exit();\neval('1');\nBun.file;"),
    ).toEqual([
      "1:1 `process` is not available in the sandbox (spec §11.6)",
      "2:1 `require` is not available in the sandbox (spec §11.6)",
      "3:1 `window` is not available in the sandbox (spec §11.6)",
      "3:12 `document` is not available in the sandbox (spec §11.6)",
      "4:1 `Intl` is not available in the sandbox (spec §11.6)",
      "6:1 `eval` is not available in the sandbox (spec §11.6)",
      "7:1 `Bun` is not available in the sandbox (spec §11.6)",
    ]);
    expect(messages("void navigator;")).toEqual(["1:6 `navigator` is not available in the sandbox (spec §11.6)"]);
  });

  it("refuses compiling code with Function", () => {
    expect(messages('new Function("return 1");\nFunction("x", "return x");\nFunction.prototype.call;')).toEqual([
      "1:5 the Function constructor can't compile code in the sandbox",
      "2:1 the Function constructor can't compile code in the sandbox",
    ]);
    expect(messages("const Function = (s) => s;\nFunction('x');")).toEqual([]);
    expect(messages("const call = (f) => f;\ncall(Function);\nnew Promise(Function);")).toEqual([]);
  });

  it("reports a bundle that doesn't parse", () => {
    expect(check("export default {")).toEqual([
      { level: "error", file: "dist/index.js", line: 1, column: 17, message: "not valid JavaScript: Unexpected token" },
    ]);
    expect(messages("let a: number = 1;")).toEqual(["1:6 not valid JavaScript: Missing semicolon."]);
  });
});
