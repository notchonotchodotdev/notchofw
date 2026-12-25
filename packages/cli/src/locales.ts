import { argumentsOf, type Part, parseMessage } from "@notcho/sdk/messages";
import type { Finding } from "./findings.ts";
import { LANGUAGE_TAG } from "./manifest.ts";
import type { Ports } from "./ports.ts";
import { inProject, parseObject } from "./project.ts";

// A plugin's message catalogs (spec §11.2, §12.1, ADR 0028): `locales/<tag>.json`, a JSON object of ICU-lite
// messages by id, which `t(id, args)` reads.

export const LOCALES = "locales";

/** A `t()` call the sources make: its id, and the argument names when they can be read (an object literal). */
export interface Translation {
  id: string;
  args: string[] | undefined;
  file: string;
  line: number;
  column: number;
}

/** A catalog's language, from its file name (`pt-BR.json`); undefined for any other name. */
export function localeOf(name: string): string | undefined {
  const tag = /^(.+)\.json$/.exec(name)?.[1];
  return tag !== undefined && LANGUAGE_TAG.test(tag) ? tag : undefined;
}

/**
 * Checks the project's catalogs and the `t()` calls against them (§18): a catalog that doesn't parse, a message that
 * can't be read, an id or an argument the default locale's catalog (the manifest's `defaultLocale`, else `en`) lacks
 * are errors; an id another catalog lacks, which shows in the default locale, is a warning.
 */
export function checkTranslations(project: string, ports: Ports, manifest: string | undefined, uses: Translation[]): Finding[] {
  const findings: Finding[] = [];
  const error = (file: string, message: string) => void findings.push({ level: "error", file, message });
  const fallback = parseObject(manifest)?.defaultLocale;
  const defaultLocale = typeof fallback === "string" ? fallback : "en";
  const catalogs = new Map<string, Map<string, Part[]>>();
  const files = new Set<string>();
  for (const { name, kind } of ports.list(inProject(project, LOCALES))) {
    const language = localeOf(name);
    if (kind !== "file" || language === undefined) continue;
    files.add(language);
    const file = `${LOCALES}/${name}`;
    let read: unknown;
    try {
      read = JSON.parse(ports.readText(inProject(project, file)) as string);
    } catch (e) {
      error(file, `doesn't parse: ${(e as Error).message}`);
      continue;
    }
    const messages = typeof read === "object" && read !== null && !Array.isArray(read) ? (read as Record<string, unknown>) : undefined;
    if (messages === undefined || Object.values(messages).some((m) => typeof m !== "string")) {
      error(file, "a catalog is a JSON object of messages, each a string, by id");
      continue;
    }
    const parsed = new Map<string, Part[]>();
    for (const [id, message] of Object.entries(messages as Record<string, string>)) {
      try {
        parsed.set(id, parseMessage(message));
      } catch (e) {
        error(file, `\`${id}\` can't be read: ${(e as Error).message}`);
      }
    }
    catalogs.set(language, parsed);
  }
  const fallbackFile = `${LOCALES}/${defaultLocale}.json`;
  const defaults = catalogs.get(defaultLocale);
  if (files.size > 0 && !files.has(defaultLocale)) {
    error(fallbackFile, `is missing: ${defaultLocale} is the default locale, which every other catalog falls back to`);
  }
  for (const { id, args, ...where } of uses) {
    const parts = defaults?.get(id);
    const at = (message: string) => void findings.push({ level: "error", ...where, message });
    if (parts === undefined) at(`\`${id}\` is not in ${fallbackFile}`);
    else for (const arg of args ?? []) if (!argumentsOf(parts).includes(arg)) at(`\`${id}\` takes no argument \`${arg}\``);
  }
  // Without the default catalog, there is nothing to hold the others to.
  if (defaults === undefined) return findings;
  for (const [language, messages] of catalogs) {
    if (language === defaultLocale) continue;
    const file = `${LOCALES}/${language}.json`;
    for (const [id, parts] of messages) {
      const known = argumentsOf(defaults.get(id) ?? []);
      for (const arg of argumentsOf(parts)) {
        if (!known.includes(arg)) error(file, `\`${id}\` uses \`{${arg}}\`, which ${fallbackFile}'s message doesn't take`);
      }
    }
    for (const id of defaults.keys()) {
      if (!messages.has(id)) findings.push({ level: "warning", file, message: `has no \`${id}\`, so it shows in ${defaultLocale}` });
    }
  }
  return findings;
}
