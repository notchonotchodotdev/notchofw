import { afterEach, describe, expect, it, vi } from "vitest";
import { Text } from "../src/components.ts";
import { useEffect } from "../src/hooks.ts";
import { createPlugin } from "../src/plugin.ts";
import { memo } from "../src/reconciler.ts";
import { t } from "../src/translate.ts";
import { english, fakeHost, fakeTimers } from "./fake-host.ts";

const locales = {
  en: { hello: "Hello, {name}", files: "{count, plural, one {# file} other {# files}}", only: "English only" },
  fr: { hello: "Bonjour, {name}", files: "{count, plural, one {# fichier} other {# fichiers}}" },
  ar: { hello: "مرحبا {name}" },
  de: { broken: "{oops" },
};

/** Loads a plugin whose expanded slot shows `t(id, args)`, with `languages`, the catalogs and `defaultLocale`. */
async function load(
  text: () => string,
  languages: string[],
  options: { defaultLocale?: string; environment?: string; locales?: Record<string, Record<string, string>> } = {},
) {
  const timers = fakeTimers();
  const { host, frames, plurals } = fakeHost();
  let mounts = 0;
  const Shown = () => {
    useEffect(() => {
      mounts += 1;
    }, []);
    return <Text value={text()} />;
  };
  Object.assign(host, { locales, preferences: { ...english, languages }, environment: "simulator", ...options });
  const plugin = createPlugin({ expanded: Shown }, timers.timers);
  await plugin.onLoad(host);
  const shown = () => frames.at(-1)?.slots.expanded?.props;
  return { plugin, timers, shown, mounts: () => mounts, plurals };
}

afterEach(() => vi.restoreAllMocks());

describe("t(): translations (spec §11.2)", () => {
  it("picks the first of the user's languages the plugin has, by tag then by language", async () => {
    expect((await load(() => t("hello", { name: "Ada" }), ["fr-CA", "en"])).shown()).toEqual({ value: "Bonjour, Ada" });
    expect((await load(() => t("hello", { name: "Ada" }), ["ja", "AR"])).shown()).toEqual({ value: "مرحبا Ada" });
    const regional = { "pt-PT": { hi: "Olá (PT)" }, "pt-BR": { hi: "Olá (BR)" } };
    expect((await load(() => t("hi"), ["PT-br"], { locales: regional })).shown()).toEqual({ value: "Olá (BR)" });
    expect((await load(() => t("hi"), ["pt"], { locales: regional })).shown()).toEqual({ value: "Olá (PT)" });
  });

  it("falls back for a key to the default locale, then English, else shows the id and warns once in development", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    expect((await load(() => t("only"), ["fr"])).shown()).toEqual({ value: "English only" });
    expect((await load(() => t("hello", { name: "A" }), ["ja"], { defaultLocale: "fr" })).shown()).toEqual({ value: "Bonjour, A" });
    const missing = await load(() => `${t("nope")} ${t("nope")}`, ["fr"]);
    expect(missing.shown()).toEqual({ value: "nope nope" });
    expect(warn.mock.calls).toEqual([['t("nope"): no message has this id in fr, en; showing the id']]);
    await load(() => t("nope2"), ["fr"], { environment: "app" });
    expect(warn).toHaveBeenCalledTimes(1);
  });

  it("asks the host for the plural category in the catalog's language", async () => {
    const { shown, plurals } = await load(() => `${t("files", { count: 1 })}; ${t("files", { count: 3 })}`, ["fr"]);
    expect(shown()).toEqual({ value: "1 fichier; 3 fichiers" });
    expect(plurals).toEqual([
      ["fr", 1],
      ["fr", 3],
    ]);
  });

  it("shows the id of a message it can't read, warning in development", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    expect((await load(() => t("broken"), ["de"])).shown()).toEqual({ value: "broken" });
    expect(warn.mock.calls[0]?.[0]).toBe('t("broken"): the de message can\'t be read (at 5: a `{` without its `}`); showing the id');
  });

  it("re-renders every slot in the new language without remounting when the user's languages change", async () => {
    const { plugin, timers, shown, mounts } = await load(() => t("hello", { name: "Ada" }), ["en"]);
    plugin.onPreferencesChange({ ...english, languages: ["fr"] });
    timers.nextTask();
    expect(shown()).toEqual({ value: "Bonjour, Ada" });
    expect(mounts()).toBe(1);
  });

  it("re-renders a memo component in the new language too, though its props are unchanged", async () => {
    const timers = fakeTimers();
    const { host, frames } = fakeHost();
    const Greeting = memo(({ name }: { name: string }) => <Text value={t("hello", { name })} />);
    Object.assign(host, { locales, preferences: { ...english, languages: ["en"] }, environment: "simulator" });
    const plugin = createPlugin({ expanded: () => <Greeting name="Ada" /> }, timers.timers);
    await plugin.onLoad(host);
    plugin.onPreferencesChange({ ...english, languages: ["fr"] });
    timers.nextTask();
    expect(frames.at(-1)?.slots.expanded?.props).toEqual({ value: "Bonjour, Ada" });
  });

  it("works without catalogs, showing ids", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const timers = fakeTimers();
    const { host, frames } = fakeHost();
    await createPlugin({ expanded: () => <Text value={t("x")} /> }, timers.timers).onLoad(host);
    expect(frames[0]?.slots.expanded?.props).toEqual({ value: "x" });
  });
});
