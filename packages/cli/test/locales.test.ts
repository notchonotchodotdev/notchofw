import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { checkTranslations, localeOf } from "../src/locales.ts";
import { analyseSources } from "../src/sources.ts";
import { fakePorts } from "./fakes.ts";

const root = join("/", "my plugin");

/** The findings for `files` (project-relative), with `src/index.tsx`'s `t()` calls, as "level file[:line:col] message". */
function check(files: Record<string, string>) {
  const all = Object.fromEntries(Object.entries(files).map(([name, text]) => [join(root, ...name.split("/")), text]));
  const { ports } = fakePorts({ cwd: root, files: all });
  const source = files["src/index.tsx"] ?? "";
  const { translations } = analyseSources(root, join(root, "src", "index.tsx"), (path) =>
    path.endsWith("index.tsx") ? source : undefined,
  );
  return checkTranslations(root, ports, files["notcho.json"], translations).map(
    (f) => `${f.level} ${f.file}${f.line === undefined ? "" : `:${f.line}:${f.column}`} ${f.message}`,
  );
}
const uses = (code: string) => `import { t } from "@notcho/sdk";\nimport * as sdk from "@notcho/sdk";\n${code}`;

const en = JSON.stringify({ hello: "Hello, {name}", files: "{count, plural, one {# file} other {# files}}", bye: "Bye" });

describe("message catalogs (spec §11.2, §18)", () => {
  it("names a catalog by its language", () => {
    expect(["en.json", "pt-BR.json", "zh-Hant-TW.json"].map(localeOf)).toEqual(["en", "pt-BR", "zh-Hant-TW"]);
    expect(["en.txt", "english.json", ".json", "en_US.json"].map(localeOf)).toEqual([undefined, undefined, undefined, undefined]);
  });

  it("passes calls whose ids and arguments the default catalog has, and a project without catalogs or calls", () => {
    const code = uses('t("hello", { name: "Ada" }); sdk.t("files", { "count": 2 }); t("bye"); t("hello", props); t(id);');
    expect(check({ "locales/en.json": en, "src/index.tsx": code })).toEqual([]);
    expect(check({})).toEqual([]);
  });

  it("fails an id the default catalog lacks, and an argument its message doesn't take", () => {
    const code = uses(
      't("nope");\nt("hello", { name: "A", age: 3 });\nt("bye", { ...rest });\nt("bye", { [k]: 1 });\nt("bye", { 1: 2 });\nt("bye", { "x": 1 });\nlist.map(t);\nt();',
    );
    expect(check({ "locales/en.json": en, "src/index.tsx": code })).toEqual([
      "error src/index.tsx:3:1 `nope` is not in locales/en.json",
      "error src/index.tsx:4:1 `hello` takes no argument `age`",
      "error src/index.tsx:8:1 `bye` takes no argument `x`",
    ]);
  });

  it("reads the default locale from the manifest, and fails when its catalog is missing", () => {
    const manifest = JSON.stringify({ defaultLocale: "fr" });
    expect(check({ "notcho.json": manifest, "locales/fr.json": '{"hi":"Salut"}', "src/index.tsx": uses('t("hi");') })).toEqual([]);
    expect(check({ "notcho.json": manifest, "locales/en.json": en })).toEqual([
      "error locales/fr.json is missing: fr is the default locale, which every other catalog falls back to",
    ]);
  });

  it("fails a catalog that doesn't parse or isn't an object of strings, and a message it can't read", () => {
    expect(
      check({ "locales/en.json": "{", "locales/fr.json": "[]", "locales/de.json": '{"a":1}', "locales/es.json": '{"a":"{x"}' }),
    ).toEqual([
      expect.stringMatching(/^error locales\/en\.json doesn't parse: /),
      "error locales/fr.json a catalog is a JSON object of messages, each a string, by id",
      "error locales/de.json a catalog is a JSON object of messages, each a string, by id",
      "error locales/es.json `a` can't be read: at 2: a `{` without its `}`",
    ]);
  });

  it("fails a translation using an argument the default message doesn't take, and warns on ids it lacks", () => {
    const fr = JSON.stringify({ hello: "Bonjour, {nom}", files: "{count, plural, one {# fichier} other {# fichiers}}", extra: "{x}" });
    expect(check({ "locales/en.json": en, "locales/fr.json": fr, "locales/notes.txt": "", "locales/sub.json/x": "" })).toEqual([
      "error locales/fr.json `hello` uses `{nom}`, which locales/en.json's message doesn't take",
      "error locales/fr.json `extra` uses `{x}`, which locales/en.json's message doesn't take",
      "warning locales/fr.json has no `bye`, so it shows in en",
    ]);
  });
});
