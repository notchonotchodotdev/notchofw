# 0018. The brand is written lowercase, notcho

- **Status:** Accepted
- **Date:** 2026-12-24
- **Ticket:** NOT-388 (T-1912)

## Context

The product's name was capitalized in the docs, the CLI's messages, the app's text and its bundle. For its branding the name is written lowercase, as the command, the packages and the domain already are, and that has to hold everywhere a user reads it, or it drifts back.

## Decision

We will write the brand “notcho”, lowercase, in every place a user reads it, even at the start of a sentence: the README, `docs/`, the spec and the ADRs, the CLI's and `create-notcho-app`'s messages and templates, the SDK's TSDoc, the simulator, the core's messages, and the app's String Catalogs. The app is `notcho.app`: the XcodeGen project, target and scheme are named `notcho`, so its product, `CFBundleName` and executable are `notcho`, its display name is “notcho” and its file type is a “notcho plugin”. The bundle id (`dev.notchonotcho.notcho`), the `@notcho` scope, crate names and environment variables (`NOTCHO_DEV_HOST`) don't change, nor do identifiers whose language capitalizes them (`NotchoHostKit`, `NotchoViews`, `NotchoCoreFFI`, Rust and Swift types).

The `brand` check in `bun run check` (and the pre-commit hook, on staged files) fails on the capitalized brand as a word of its own in any file git tracks, comments included. A CamelCase identifier that starts with it is a different word and passes. Binary files are skipped; only the check's own source and test are allowed to spell it.

## Alternatives considered

- **Checking only user-facing files** (docs, string literals, catalogs). Needs a parser per language to tell a literal from code, and comments and TSDoc reach users too. Lowercasing every file is simpler and nothing in code needs the capitalized word.
- **Keeping the Xcode target's capitalized name and setting `PRODUCT_NAME`.** Works, but leaves the capitalized word in `project.yml` for the check to allow; naming the target `notcho` needs no exception.

## Consequences

- An older build, under its capitalized name, and `notcho.app` are the same path on a case-insensitive disk; the bundle id, and so the data and log folders, don't change.
- New text that capitalizes the brand fails `bun run check`, so examples and docs written elsewhere are fixed before they merge.
- Spec §15.6 describes the check.
