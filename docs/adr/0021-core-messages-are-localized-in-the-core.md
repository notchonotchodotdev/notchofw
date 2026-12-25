# 0021. The core's messages are localized in the core

- **Status:** Accepted; implemented in T-1609d
- **Date:** 2026-12-25
- **Ticket:** NOT-365 (T-1609c)

## Context

The macOS host's own text is in String Catalogs (spec §15.6), so it can be translated. The text the core writes for the user is not: notices (`HostNotice.message`: install results, crashes, a plugin disabled, a settings file that couldn't be read) and the `CoreError` messages a refused command carries (`InvalidCommand` above all) are English sentences built in Rust with `format!`, and every host shows them as they come. Many of them embed text the core doesn't own: a plugin's name or id, a JavaScript error's message, an I/O error, a path.

The core serves more than one host: the macOS app now, Windows and Linux hosts later, the simulator and the test host. They show the same messages.

## Decision

We will translate the core's messages in the core, from a catalog of its own:

- Every user-facing message the core makes has a stable id and named arguments, and is rendered from a catalog in Project Fluent's format (`crates/notcho-core/locales/<language>/core.ftl`, compiled in with `fluent-bundle`). English is the source and the fallback: a message missing from a language, or a language the core doesn't have, renders in English.
- The host tells the core the user's preferred languages when it starts it (`CoreConfig.languages`, BCP 47 tags, the first preferred first; the macOS app passes `Locale.preferredLanguages`). The core picks the first it has a catalog for. A language change applies from the next start, as macOS applies one to apps.
- The wire doesn't change: `HostNotice.message` and the `CoreError` messages carry the rendered text, so hosts, the simulator and the test host go on showing them as they come, and never look them up.
- Text the core doesn't own (names, ids, error messages from plugins or the OS, paths) is an argument, inserted as it is and isolated (Fluent's Unicode isolation marks), so it reads correctly in a right-to-left sentence and is never translated.
- Log lines stay in English (developers and support read them). A notice written to the log file goes there as the user saw it.
- A check keeps the catalog whole: every message id the core uses has an English entry, and no notice or `CoreError` message is built from a literal sentence outside the catalog.

## Alternatives considered

- **Stable ids and arguments on the wire, each host looking them up in its own catalog.** Each host's text would stay in its platform's tools (String Catalogs, `.resw`, gettext), but every host, the simulator and the test host would carry a copy of the same messages and their arguments' formatting, and a new core message would break each host's catalog check until every one caught up. The wire would also grow a second form of every notice.
- **Leave core messages in English.** Simplest, but a translated app would show some errors in English, often the most important ones.
- **A hand-rolled table of format strings.** No dependency, but no plurals or argument isolation, which Fluent gives.

## Consequences

- One catalog to translate for every platform's core text; the host catalogs keep only the hosts' own text.
- `notcho-core` gains `fluent-bundle` and its catalogs, and `CoreConfig` gains `languages`; the core's tests render English.
- Spec §15.6 (String Catalogs) says the core's messages come localized from the core. The work is filed as tickets: the catalog and `CoreConfig.languages`; moving notices to it; moving `CoreError` messages to it; the macOS host passing its languages; the catalog check.

## Implementation notes (T-1609d)

- `notcho_core::l10n` holds the catalog: a `Message` is an id and named arguments (text, a number, or another message rendered in the same language); `l10n::render` renders it for a notice or a `CoreError`, `l10n::english` in plain English for logs and `Display`. The core's error types (install, package, uninstall, side-load, registry, store, settings) each give their `Message`; their `Display` is its plain English.
- The language is process-wide, set by `CoreConfig.languages` as the FFI core starts. Before that, as in the developer tools that never set it, messages are plain English with no isolation marks.
- Details the core reports but didn't phrase for the user — a manifest field's problem, a refused frame, a setting value's problem, a JavaScript or OS error — are passed as text and stay English.
