import { readFileSync } from "node:fs";
import * as sdk from "@notcho/sdk";
import * as runtime from "@notcho/sdk/jsx-runtime";
import { expect, it } from "vitest";

// Every symbol a plugin can import from `@notcho/sdk` or `@notcho/sdk/jsx-runtime` carries a TSDoc comment (T-1909):
// editors show it on hover, so the SDK documents itself. A lint over the entry points' sources.
const source = (file: string) => readFileSync(new URL(`../src/${file}`, import.meta.url), "utf8");

const DECLARATION = /^export (?:declare )?(?:async )?(?:function\*?|const|let|class|interface|type|enum|namespace) (\w+)/;

/** The names `file` declares with `export`. */
function declared(file: string): string[] {
  return source(file)
    .split("\n")
    .flatMap((line) => line.match(DECLARATION)?.[1] ?? []);
}

/** The public symbols of an entry point, as `[file that declares it, name]`: its re-exports and its own declarations. */
function publicSymbols(entry: string): [string, string][] {
  const text = source(entry);
  const reexports = [...text.matchAll(/^export (\*|\{[^}]*\}) from "\.\/([\w-]+\.ts)";$/gm)].flatMap(([, what = "", file = ""]) =>
    what === "*"
      ? declared(file).map((name): [string, string] => [file, name])
      : what
          .slice(1, -1)
          .split(",")
          // `type X` and `x as y` re-export the declaration named X or x.
          .map(
            (item) =>
              item
                .trim()
                .replace(/^type /, "")
                .split(" as ")[0] ?? "",
          )
          .filter((name) => name !== "")
          .map((name): [string, string] => [file, name]),
  );
  return [...reexports, ...declared(entry).map((name): [string, string] => [entry, name])];
}

/** Whether `name`'s first `export` declaration in `file` sits right under a `/** … *\/` comment. */
function documented(file: string, name: string): boolean {
  const lines = source(file).split("\n");
  const at = lines.findIndex((line) => line.match(DECLARATION)?.[1] === name);
  if (at < 1 || !lines[at - 1]?.trimEnd().endsWith("*/")) return false;
  const start = lines.slice(0, at).findLastIndex((line) => line.includes("/*"));
  return lines[start]?.trimStart().startsWith("/**") === true;
}

const symbols = [...publicSymbols("index.ts"), ...publicSymbols("jsx-runtime.ts")];

it("finds the public symbols of both entry points", () => {
  expect(symbols.length).toBeGreaterThan(60);
  expect(symbols).toContainEqual(["components.ts", "Stack"]);
  expect(symbols).toContainEqual(["element.ts", "jsxs"]);
  expect(symbols).toContainEqual(["jsx-runtime.ts", "JSX"]);
});

it("covers every value either entry point exports", () => {
  const names = symbols.map(([, name]) => name);
  // `jsxDEV` is `jsx` re-exported under another name, so the declaration it shows is `jsx`'s.
  expect([...Object.keys(sdk), ...Object.keys(runtime)].filter((key) => key !== "jsxDEV" && !names.includes(key))).toEqual([]);
});

it.each(symbols)("%s documents %s with TSDoc", (file, name) => {
  expect(documented(file, name)).toBe(true);
});
