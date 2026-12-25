# 0027. `platform` names the OS; `environment` says what runs the plugin

- **Status:** Accepted
- **Date:** 2026-12-25
- **Ticket:** NOT-457 (T-1221)

## Context

A plugin's context had `platform: "macos" | "windows" | "linux" | "simulator" | "test"` (spec §11.2), an open string (§21), plus `supports(feature)`. Plugins want Flutter-style checks (`Platform.isMacOS`) to follow an OS's conventions: labels, shortcuts, look. But in the simulator and under `@notcho/test` the platform was `"simulator"` or `"test"`, so a plugin's Windows or Linux branch could never run before a Windows or Linux host exists, and a test couldn't pin the OS. This is before the 1.0 freeze, so the load info may still change.

## Decision

We will split the field in two:

- `platform` is the OS the plugin runs as: `"macos" | "windows" | "linux"`, still an open string. The app sends its own OS; the simulator sends the OS the developer picked; the test host sends `"macos"` unless the test picks another.
- `environment` is what runs the plugin: `"app" | "simulator" | "test"`, also an open string.

`LoadInfo` carries both (`notcho-protocol::bridge::{Platform, Environment}`). The SDK adds `isMacOS`, `isWindows`, `isLinux`, `isSimulator` and `isTest` to `PluginContext` and gives components the same `PlatformInfo` through `usePlatform()`. Each check compares with one known value, so an OS or environment this SDK doesn't know makes every check false; `supports` is unchanged.

The simulator's Emulated OS control starts on the developer's OS (from the browser's user agent) and sends `platform.set { platform }`; the dev host starts on the OS it was built for, and a different choice reloads every running plugin with its latest code, as a storage edit does. The choice survives a core rebuild and is sent again on every `hello`, like the simulator's other settings. `@notcho/test`'s `render(plugin, { platform })` sends `test.setPlatform` before loading; the default is `"macos"` on every OS, so tests are deterministic.

## Alternatives considered

- **Keep one field and add `isSimulator`/`isTest` beside it.** A plugin still couldn't see which OS the simulator emulates; the field would mean two things.
- **Default the test host to the OS running the test.** Tests would pass on a Mac and fail in Windows CI.
- **Let the simulator pick the OS with `settings.set`.** Settings are the user's (§15.6) and persist in the core; the emulated OS is the simulator's, like its permission toggles and storage editor (ADR 0024).

## Consequences

- Docs say to use `supports(feature)` for capabilities and the platform checks for OS conventions; the generated `AGENTS.md` says so too.
- Hosts must send `environment`: the macOS app sends `"app"`, and so will the Windows and Linux hosts.
- Spec §11.2, §14.2 (`platform.set`), §16, §17 and §21 change.
