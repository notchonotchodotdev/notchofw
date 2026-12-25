import { preferences } from "./apis.ts";
import { loaded } from "./host.ts";
import { formatMessage, type MessageArgs, parseMessage } from "./messages.ts";

const warned = new Set<string>();

/** The primary language of a BCP 47 tag, lowercase: `fr` of `fr-CA`. */
const base = (tag: string) => (tag.split("-")[0] as string).toLowerCase();

/**
 * The message `id` in the first of the user's languages the plugin's catalogs (`locales/<tag>.json`) have, by tag
 * then by language, else in the manifest's `defaultLocale`, else in English, with `args` put in (spec §11.2). A plural
 * picks its branch by the host's category for the catalog's language. A message no catalog has, or one that can't be
 * read, shows as its id, with a warning once in the simulator and tests. Every slot re-renders when the user's
 * languages change.
 */
export function t(id: string, args: MessageArgs = {}): string {
  const host = loaded("t");
  const catalogs = host.locales ?? {};
  const tags = Object.keys(catalogs);
  const wanted = [...preferences.get().languages, host.defaultLocale, "en"].filter((tag) => tag !== undefined);
  const order = wanted.flatMap((language) => [
    ...tags.filter((tag) => tag.toLowerCase() === language.toLowerCase()),
    ...tags.filter((tag) => base(tag) === base(language)),
  ]);
  const language = order.find((tag) => (catalogs[tag] as Record<string, string>)[id] !== undefined);
  const warn = (why: string) => {
    if (host.environment !== "app" && !warned.has(id)) console.warn(`t("${id}"): ${why}; showing the id`);
    warned.add(id);
    return id;
  };
  if (language === undefined) return warn(`no message has this id in ${[...new Set(order)].join(", ")}`);
  try {
    const parts = parseMessage((catalogs[language] as Record<string, string>)[id] as string);
    return formatMessage(parts, args, (n) => host.plural(language, n));
  } catch (error) {
    return warn(`the ${language} message can't be read (${(error as Error).message})`);
  }
}
