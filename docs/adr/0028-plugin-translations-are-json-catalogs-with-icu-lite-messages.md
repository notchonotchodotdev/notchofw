# 0028. Plugin translations are JSON catalogs of ICU-lite messages

- **Status:** Accepted
- **Date:** 2026-12-25
- **Ticket:** NOT-459 (T-1223)

## Context

Plugins draw text, and users read notcho in many languages. A plugin learns the user's languages from its preferences (T-1222, spec §11.2), but had no way to ship its text in more than one. The sandbox has no `Intl` (§11.6), so a plugin can't pick a plural form itself. The core localizes its own messages with Fluent (ADR 0021), which plugin developers and their translators rarely know. This is before the 1.0 freeze, so the package format and the manifest may still change.

## Decision

We will let a plugin ship message catalogs, one per language, and translate through the SDK:

- **Format.** `locales/<BCP 47 tag>.json` in the project and the package (§12.1): a JSON object of messages by id. A message is ICU-lite: text, `{name}` arguments, and `{name, plural, =0 {…} one {…} other {…}}` with `#` for the number, branches by exact value or CLDR category, `other` required, plurals nesting. No `select`, no number or date skeletons, no quoting (a message can't show `{` or `}`). The parser is the SDK's (`@notcho/sdk/messages`), which `notcho validate` uses too.
- **Lookup.** `t(id, args)` takes the message from the first of the user's languages the plugin has a catalog for (by tag, then by primary language), then the manifest's `defaultLocale`, then `en`, per id. An id no catalog has shows as itself, with a warning once in the simulator and tests; so does a message that can't be read.
- **Plurals.** The host resolves the category: the bridge gives `host.plural(locale, n)`, a synchronous call into the core's CLDR rules (`intl_pluralrules`, which Fluent already uses).
- **Delivery.** The core reads the catalogs with the package (installed, or side-loaded in `dev.load`'s files) and hands them to the plugin in its load info (`locales`, with `defaultLocale`), so `t()` is synchronous and the bundle stays the code. The core refuses a package whose catalog isn't a JSON object of strings; the catalogs count toward the package's limits.
- **Re-rendering.** A change of preferences re-renders every mounted slot, so `t()` needs no hook and shows the new language at once, without remounting.
- **Manifest.** `defaultLocale` and `localized: { "<tag>": { name?, description? } }` name the plugin in the user's language in the install prompt and the plugin list; the marketplace will read the same fields.
- **Checks.** `notcho validate` fails a catalog that doesn't parse, a message it can't read, a missing default catalog, a `t()` id the default catalog lacks, a `t()` argument or a translation's argument its default message doesn't take; it warns on an id another catalog lacks. `notcho pack` packs `locales/`.

## Alternatives considered

- **Fluent (`.ftl`), as the core.** One format for notcho, but a new syntax for most plugin developers and their translation tools; JSON catalogs with ICU plurals are what their tools already read.
- **Full ICU MessageFormat.** `select`, ordinals and number skeletons need more parser in every plugin's bundle (the SDK runtime is capped at 30 KB, §11.7) and formatting the sandbox can't do without `Intl`.
- **Bundling the catalogs into `index.js`.** No core change, but the build would rewrite the bundle (and its source map), the package would hide its translations from tools and the marketplace, and the host couldn't read the localized name.
- **Plural rules shipped to the SDK as data.** Evaluating CLDR rule strings in every bundle duplicates what the core already has.

## Consequences

- `LoadInfo` gains `locales` and `defaultLocale`; the bridge's host object gains `plural`. Older bundles ignore them.
- The package rules allow `locales/<tag>.json`; `PluginFiles` reads an installed plugin's catalogs.
- `create-notcho-app` templates show their text through `t()` and ship `locales/en.json`.
- Spec §11.2, §12.1, §12.2, §13.2, §14.2, §16, §17 and §18 change.
