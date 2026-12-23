import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const root = fileURLToPath(new URL("../../..", import.meta.url));
const lib = join(root, "packages/sdk/sandbox.d.ts");

// The sandbox's source of truth (spec §11.6), read as text so the two can't drift apart.
const quickjs = readFileSync(join(root, "crates/notcho-sandbox/src/quickjs.rs"), "utf8");
const allowedGlobals = [...(quickjs.match(/const ALLOWED_GLOBALS[^;]*;/)?.[0] ?? "").matchAll(/"(\w+)"/g)].map(([, name]) => name);

const require = createRequire(import.meta.url);
const tscPackage = require.resolve("typescript/package.json");
const tsc = join(dirname(tscPackage), (require(tscPackage) as { bin: { tsc: string } }).bin.tsc);

/** tsc's diagnostics for `source`, compiled as a plugin is: ES2023 plus the sandbox lib, no Node or DOM types. */
function typecheck(source: string): string {
  const dir = mkdtempSync(join(tmpdir(), "notcho sandbox-lib "));
  try {
    writeFileSync(join(dir, "plugin.ts"), source);
    const compilerOptions = { target: "ES2023", lib: ["ES2023"], types: [], module: "ESNext", strict: true, noEmit: true };
    writeFileSync(join(dir, "tsconfig.json"), JSON.stringify({ compilerOptions, files: [lib, "plugin.ts"] }));
    const result = spawnSync(process.execPath, [tsc, "-p", dir], { encoding: "utf8" });
    return result.stdout + result.stderr;
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const declaredGlobals = () =>
  [...readFileSync(lib, "utf8").matchAll(/^declare (?:var|const|let|function|class|namespace) (\w+)/gm)].map(([, name]) => name);

describe("the sandbox lib declaration (spec §11.6)", () => {
  it("reads the sandbox's allowed globals", () => {
    expect(allowedGlobals).toContain("Array");
    expect(allowedGlobals).toContain("structuredClone");
  });

  it("type-checks every global the sandbox allows", { timeout: 30_000 }, () => {
    expect(typecheck(allowedGlobals.map((name) => `void ${name};`).join("\n"))).toBe("");
  });

  it("declares only globals the sandbox allows", () => {
    const declared = declaredGlobals();
    expect(declared.length).toBeGreaterThan(0);
    expect(declared.filter((name) => !allowedGlobals.includes(name))).toEqual([]);
  });

  it("makes DOM, Node and Bun globals compile errors", { timeout: 30_000 }, () => {
    const unavailable = ["document", "window", "process", "require", "Buffer", "Bun", "navigator", "DOMException"];
    const source = unavailable.map((name) => `// @ts-expect-error: not in the sandbox\nvoid ${name};`).join("\n");
    expect(typecheck(source)).toBe("");
  });

  it("types the web globals as the sandbox provides them", { timeout: 30_000 }, () => {
    const source = `
      const url = new URL("/a?b=1", "https://example.com");
      const query: string | null = url.searchParams.get("b");
      const params = new URLSearchParams({ q: "x" });
      params.sort();
      const bytes: Uint8Array = new TextEncoder().encode("hé");
      const text: string = new TextDecoder("utf-8", { fatal: true }).decode(bytes, { stream: true });
      const base64: string = btoa(atob("aGk="));
      const copy: { a: number[] } = structuredClone({ a: [1] });
      const random: Uint32Array = crypto.getRandomValues(new Uint32Array(4));
      const id: string = crypto.randomUUID();
      const controller = new AbortController();
      controller.signal.addEventListener("abort", () => {});
      controller.abort(new Error("stop"));
      const timeout: AbortSignal = AbortSignal.any([AbortSignal.timeout(10), controller.signal]);
      const headers = new Headers([["accept", "text/plain"]]);
      headers.forEach((value: string, name: string) => console.log(name, value));
      console.debug(query, text, base64, copy, random, id, timeout);
      console.info(); console.warn(1); console.error(new Error("x"));
      const timer = setTimeout((a: number) => a, 0, 1);
      clearTimeout(timer);
      clearInterval(setInterval(() => {}, 10));
      queueMicrotask(() => {});
      void fetch(new Request(url, { method: "POST", headers, body: "x", signal: controller.signal }))
        .then(async (response: Response) => [response.ok, response.status, await response.text(), await response.json()]);
      // @ts-expect-error: console has only debug, log, info, warn and error
      console.table([]);
      // @ts-expect-error: crypto has only getRandomValues and randomUUID
      void crypto.subtle;
      // @ts-expect-error: structuredClone doesn't transfer
      structuredClone(bytes, { transfer: [bytes.buffer] });
      // @ts-expect-error: AbortSignal is not constructible
      new AbortSignal();
      // @ts-expect-error: timers take a function, not code to compile
      setTimeout("tick()", 0);
    `;
    expect(typecheck(source)).toBe("");
  });
});
