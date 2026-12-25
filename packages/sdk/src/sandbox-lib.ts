// What notcho build needs from the SDK at build time.
export { REFRESH_BANNER } from "./hot.ts";

/**
 * The ES2023 library as the sandbox provides it (spec §11.6): TypeScript's own `lib.es2023.d.ts` and every lib it
 * references, in one file, without the `Intl` values, `eval` or the `Function` constructor. A declaration file can't
 * remove globals, so plugins compile with `noLib` against this plus `@notcho/sdk/sandbox`. It is built from the
 * project's TypeScript (`read` gets a lib file's text by name, e.g. `lib.es5.d.ts`), so its types match that compiler.
 */
export function sandboxLib(read: (file: string) => string): string {
  const done = new Set<string>();
  const out: string[] = [];
  const visit = (name: string) => {
    if (done.has(name)) return;
    done.add(name);
    const text = read(`lib.${name}.d.ts`);
    for (const [, referenced] of text.matchAll(/<reference lib="([^"]+)"/g)) visit(referenced as string);
    out.push(...strip(text.split(/\r?\n/)));
  };
  visit("es2023");
  return `${out.join("\n")}\n`;
}

// Inside `declare namespace Intl`, a value is a 4-space-indented `var`, `const` or `function`; types are kept, since
// `toLocaleString` and friends take Intl's option types.
const INTL_VALUE = /^ {4}(?:var|const|function) /;
const STATEMENT_END = /^ {4}\S.*;$/;

function strip(lines: string[]): string[] {
  const kept: string[] = [];
  let inIntl = false;
  let skipping = false;
  for (const line of lines) {
    if (skipping) {
      skipping = !STATEMENT_END.test(line);
    } else if (line.startsWith("/// <reference") || line === "declare function eval(x: string): any;") {
      // The libs are inlined, and the sandbox has no eval.
    } else if (line === "declare var Function: FunctionConstructor;") {
      // `instanceof Function` still works; `Function("…")` and `new Function("…")` don't compile.
      kept.push("declare var Function: { readonly prototype: Function; [Symbol.hasInstance](value: unknown): boolean };");
    } else if (inIntl && INTL_VALUE.test(line)) {
      skipping = !line.endsWith(";");
    } else {
      if (line === "declare namespace Intl {") inIntl = true;
      else if (line === "}") inIntl = false;
      kept.push(line);
    }
  }
  return kept;
}
