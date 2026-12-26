# 0013. Development builds identify as the version in development

- **Status:** Accepted
- **Date:** 2026-12-24
- **Ticket:** NOT-327 (T-1610)

## Context

The core checks a plugin's `engines.notcho` against the host's version at install and at every load (§12.2, §13.2). The macOS app reports its `CFBundleShortVersionString`, which `project.yml` set to `0.0.0`. A new project (`create-notcho-app`) asks for `^1.0.0`, as does every plugin written against the 1.0 SDK. So a plugin scaffolded and opened in an app built from the repository was refused; the refusal went to a user notification, which macOS drops when the app may not post them, so nothing at all was shown. `examples/hello-notch` worked around it with `0.0.0 || ^1.0.0`. The dev host (`notcho dev`) already reports `1.0.0`.

Pre-release versions such as `1.0.0-dev` don't help: both range checkers (the core's nodejs-semver and the CLI's npm `semver`) match a pre-release only against a range that names a pre-release of the same version, so `^1.0.0` excludes `1.0.0-dev` (§12.2). And `CFBundleShortVersionString` must be three period-separated integers.

## Decision

We will build the app with the version under development as its version: `MARKETING_VERSION` in `hosts/macos/project.yml` is `1.0.0` until 1.0 ships, then the next version being worked on. The release pipeline sets the released version. New projects keep `engines.notcho` `^1.0.0`, and so does `examples/hello-notch`.

Separately, a refusal is never silent: every host notice is written to the system log, and is shown in an alert when the user hasn't allowed notifications (`NotchoHostKit.Notices`, §15.6).

## Alternatives considered

- **Stamp development builds `1.0.0-dev`.** Excluded by `^1.0.0` in both checkers, and not a valid `CFBundleShortVersionString`.
- **Widen the template's range (`0.0.0 || ^1.0.0` or `>=0.0.0`).** Every plugin would carry a range meant only for our own builds, and a published plugin would claim to run on hosts it was never written for.
- **Skip the engines check in development builds.** A second code path for the check, and developers would never see the refusal their users would.
- **A warning from `notcho validate`/`pack`.** The CLI can't know which app the package will be opened in; with the app reporting `1.0.0` there is nothing to warn about.

## Consequences

- A plugin made with `create-notcho-app` installs in an app built from the repository, the dev host and the 1.0 release alike.
- A development build reports a version that hasn't shipped yet; that is the version the plugins it runs are written for.
- Starting work on 2.0 means bumping `MARKETING_VERSION` (and the dev host's and test host's `HOST_VERSION`, which a test in `notcho-dev-host` and in `notcho-test-host` holds equal to it) to `2.0.0`, at which point `^1.0.0` plugins are refused, as they would be by the 2.0 release.

## Amendment: the Windows and Linux apps too (NOT-524, T-2206d)

The Windows and Linux apps, the core and the native `notcho` report the crates' version (`CARGO_PKG_VERSION`), and the workspace's was `0.0.0`, which only the release pipeline replaced (`stamp-release`). So a Windows or Linux app built from the repository refused every plugin (`needs notcho ^1.0.0; this is notcho 0.0.0`), and two such builds compared runtimes in the handoff (ADR 0030) as `0.0.0`. The workspace's version (`[workspace.package]` in `Cargo.toml`) is now the version in development too, `1.0.0` until 1.0 ships; a test in `notcho-dev-host` holds it equal to the dev host's `HOST_VERSION`, and so to `MARKETING_VERSION`. A release still stamps the released version over it, so the engines check of a release is unchanged.

Treating an unstamped `0.0.0` as a development build that satisfies every `engines.notcho` was rejected for the reason above (a second path for the check), and because a build that reported `0.0.0` would still rank below every release in the handoff.
