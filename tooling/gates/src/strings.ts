import { isObject, parseJson } from "./json.ts";
import type { Linter } from "./lint.ts";
import type { Context } from "./suites.ts";

/**
 * Keeps the macOS host's user-facing text in String Catalogs (spec §15.6). A static scan of the host's Swift
 * sources, cheap enough for every commit: a literal that reads as prose must be one that SwiftUI or
 * `String(localized:)` localizes, and each localized literal and each `Localizable.xcstrings` key match one to
 * one, every key with an English value; and the app's Info.plist text in project.yml and the keys of
 * `InfoPlist.xcstrings` match one to one too. Text that is not UI (logs, ids) is marked `// not localized: <why>`, on
 * its line or the one above.
 */

/** A string literal in Swift source, as its catalog key: each interpolation is `%@`. */
export interface SwiftLiteral {
  key: string;
  line: number;
  /** The first argument of a call that localizes it. */
  localized: boolean;
  /** A switch pattern, or on a line marked `// not localized:` or just below one. */
  exempt: boolean;
}

/** Calls whose first argument, a literal, SwiftUI or Foundation look up in the String Catalog. */
const LOCALIZING_CALL =
  /(?:\bString\(\s*localized:|\b(?:Text|Button|Toggle|Label|Section|Picker|LabeledContent|alert|confirmationDialog|help|accessibilityLabel)\()\s*$/;
const PATTERN = /\bcase\s+$/;
const MARKER = "// not localized:";
const ESCAPES: Record<string, string> = { n: "\n", t: "\t", r: "\r", "0": "\0" };

/** Every string literal in `text`, those nested in interpolations included, in source order of their ends. */
export function scanSwift(text: string): SwiftLiteral[] {
  const literals: SwiftLiteral[] = [];
  const lines = text.split("\n");
  const lineAt = (at: number) => text.slice(0, at).split("\n").length;

  // shortcut: a literal's escapes and interpolations are read, not checked; the compiler has checked them.
  const literal = (start: number): number => {
    let at = start + 1;
    let key = "";
    while (at < text.length && text[at] !== '"' && text[at] !== "\n") {
      if (text[at] !== "\\") {
        key += text[at++];
        continue;
      }
      const next = text[at + 1] ?? "";
      if (next === "(") {
        at = interpolation(at + 2);
        key += "%@";
      } else if (next === "u") {
        const close = text.indexOf("}", at);
        key += String.fromCodePoint(Number.parseInt(text.slice(at + 3, close), 16));
        at = close + 1;
      } else {
        key += ESCAPES[next] ?? next;
        at += 2;
      }
    }
    const line = lineAt(start);
    const before = text.slice(Math.max(0, start - 80), start);
    literals.push({
      key,
      line,
      localized: LOCALIZING_CALL.test(before),
      exempt: PATTERN.test(before) || [lines[line - 2], lines[line - 1]].some((code) => code?.includes(MARKER)),
    });
    return at + 1;
  };

  /** Skips an interpolation's code, reading its literals; returns where it ends. */
  const interpolation = (from: number): number => {
    let at = from;
    let depth = 1;
    while (at < text.length && depth > 0) {
      if (text[at] === '"') {
        at = literal(at);
        continue;
      }
      if (text[at] === "(") depth++;
      if (text[at] === ")") depth--;
      at++;
    }
    return at;
  };

  let at = 0;
  while (at < text.length) {
    if (text.startsWith("//", at)) at = endOf(text, "\n", at);
    else if (text.startsWith("/*", at)) at = endOf(text, "*/", at);
    else if (text.startsWith('"""', at)) at = endOf(text, '"""', at + 3);
    // shortcut: raw strings (`#"…"#`) are skipped, as the host only uses them for JSON; scan them if UI text moves there.
    else if (text.startsWith('#"', at)) at = endOf(text, '"#', at + 2);
    else if (text[at] === '"') at = literal(at);
    else at++;
  }
  return literals;
}

const endOf = (text: string, close: string, from: number) => {
  const at = text.indexOf(close, from);
  return at === -1 ? text.length : at + close.length;
};

/** Text a user reads: a capitalized word (after an opening quote), or two words. */
const isProse = (key: string) => {
  const text = key.replaceAll("%@", " ");
  return /^[“‘(`]?[A-Z][a-z]/.test(text) || /[A-Za-z]{2,}\s+[A-Za-z“]/.test(text);
};

/** Any printf-style specifier, as the compiler writes an interpolation into a key. */
const SPECIFIER = /%(?:\d+\$)?(?:ll|l|h|hh|q|z|t|j)?[@dDiuUxXoOfFeEgGcCsSaAp]/g;

/** A String Catalog's keys, each specifier written as `%@`, and what is wrong with it. */
export function catalogKeys(text: string): { keys: string[]; problems: string[] } {
  const catalog = parseJson(text);
  if (!isObject(catalog) || !isObject(catalog.strings))
    return { keys: [], problems: ["isn't a String Catalog (JSON with a strings object)"] };
  if (catalog.sourceLanguage !== "en") return { keys: [], problems: [`has source language ${String(catalog.sourceLanguage)}, not en`] };
  const keys = Object.keys(catalog.strings);
  const problems = keys
    .filter((key) => {
      const entry = (catalog.strings as Record<string, unknown>)[key];
      const value = isObject(entry) && isObject(entry.localizations) && isObject(entry.localizations.en) ? entry.localizations.en : {};
      return !(isObject(value.stringUnit) && typeof value.stringUnit.value === "string" && value.stringUnit.value !== "");
    })
    .map((key) => `“${key}” has no English value`);
  return { keys: keys.map((key) => key.replaceAll(SPECIFIER, "%@")), problems };
}

const isHostSource = (path: string) =>
  /^hosts\/macos\/.+\.swift$/.test(path) && !/\/(?:Tests|generated|build)\/|\/Package\.swift$/.test(path);
const isCatalog = (path: string) => /^hosts\/macos\/(?:.+\/)?Localizable\.xcstrings$/.test(path);
/** The folder whose sources a catalog serves: its own, or its parent for a package's `Resources`. */
const servedFolder = (catalog: string) => catalog.replace(/(?:Resources\/)?Localizable\.xcstrings$/, "");

const PROJECT = "hosts/macos/project.yml";
const INFO_PLIST_CATALOG = "hosts/macos/NotchoHost/InfoPlist.xcstrings";
/** Info.plist keys whose text the user reads (`INFOPLIST_KEY_` build settings), as Xcode extracts them. */
const PLIST_TEXT =
  /^\s*(?:-\s*)?(?:INFOPLIST_KEY_(CFBundleDisplayName|CFBundleName|NSHumanReadableCopyright|NS\w+UsageDescription)|UTTypeDescription|CFBundleTypeName):(.+)$/gm;

/**
 * The app's Info.plist text in project.yml, as `InfoPlist.xcstrings` keys it: a bundle key by its name, a
 * document or file type's name by its English text.
 */
export function infoPlistKeys(yml: string): string[] {
  return [...new Set([...yml.matchAll(PLIST_TEXT)].map(([, key, text]) => key ?? (text as string).trim()))];
}

/** What keeps the app's Info.plist text out of `InfoPlist.xcstrings`, one line each. */
function checkInfoPlist(ctx: Context): string[] {
  const yml = ctx.ports.readText(`${ctx.root}/${PROJECT}`);
  if (yml === undefined) return [];
  const text = ctx.ports.readText(`${ctx.root}/${INFO_PLIST_CATALOG}`);
  if (text === undefined) return [`${INFO_PLIST_CATALOG}: could not be read`];
  const wanted = infoPlistKeys(yml);
  const { keys, problems } = catalogKeys(text);
  return [
    ...problems.map((problem) => `${INFO_PLIST_CATALOG}: ${problem}`),
    ...wanted
      .filter((key) => !keys.includes(key))
      .map((key) => `${INFO_PLIST_CATALOG} lacks “${key}”, which ${PROJECT} puts in the Info.plist`),
    ...keys
      .filter((key) => !wanted.includes(key))
      .map((key) => `${INFO_PLIST_CATALOG} has “${key}”, which ${PROJECT} doesn't put in the Info.plist`),
  ];
}

/** What keeps the host's text out of its catalogs, one line each. */
export function checkStrings(ctx: Context): string[] {
  const files = ctx.ports.listFiles(ctx.root);
  const problems: string[] = [];
  const catalogs = files.filter(isCatalog).map((path) => {
    const text = ctx.ports.readText(`${ctx.root}/${path}`);
    const read = text === undefined ? { keys: [], problems: ["could not be read"] } : catalogKeys(text);
    problems.push(...read.problems.map((problem) => `${path}: ${problem}`));
    return { path, folder: servedFolder(path), keys: new Set(read.keys), used: new Set<string>() };
  });
  for (const path of files.filter(isHostSource)) {
    const text = ctx.ports.readText(`${ctx.root}/${path}`);
    if (text === undefined) {
      problems.push(`${path}: could not be read`);
      continue;
    }
    for (const { key, line, localized, exempt } of scanSwift(text)) {
      if (!localized) {
        if (!exempt && isProse(key)) problems.push(`${path}:${line} hard-codes “${key}”: localize it, or mark the line ${MARKER} <why>`);
        continue;
      }
      const catalog = catalogs.find(({ folder }) => path.startsWith(folder));
      if (catalog === undefined) problems.push(`${path}:${line} localizes “${key}”, but no Localizable.xcstrings serves it`);
      else if (catalog.keys.has(key)) catalog.used.add(key);
      else problems.push(`${path}:${line} localizes “${key}”, which ${catalog.path} lacks`);
    }
  }
  for (const { path, keys, used } of catalogs) {
    for (const key of keys) if (!used.has(key)) problems.push(`${path} has “${key}”, which no source uses`);
  }
  return [...problems, ...checkInfoPlist(ctx)];
}

export const stringsLinter: Linter = {
  name: "strings",
  matches: (path) => isHostSource(path) || isCatalog(path) || path === PROJECT || path === INFO_PLIST_CATALOG,
  skipReason: (ctx) => (ctx.ports.listFiles(ctx.root).some(isHostSource) ? null : "no macOS host sources"),
  // A key's use and its catalog entry can be in different files, so staged files only decide whether this runs.
  check: () => [
    (ctx) => {
      const problems = checkStrings(ctx);
      for (const problem of problems) ctx.ports.log(`✗ ${problem}`);
      return problems.length === 0;
    },
  ],
  fix: () => [],
};
