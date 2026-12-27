# 0012. The developer connection's listener in Rust, beside the devserver

- **Status:** Accepted
- **Date:** 2026-12-24
- **Ticket:** NOT-321 (T-1604a)

## Context

`notcho dev --app` side-loads plugins into the running app over a socket on loopback (spec §13.4). The listener is security-sensitive: any local process or web page can reach `127.0.0.1`, so it must check a token, the `Host` header (DNS rebinding) and the `Origin` header (cross-site WebSocket hijacking), and ask the user before the first load. The simulator's devserver (`notcho-devserver`) already does the same checks for its tab, reads the same `dev.load` payload (§16) and speaks §14.2 with `tungstenite`. Windows and Linux hosts will need the same listener. The macOS app reaches the core through `notcho-ffi` (ADR 0006).

## Decision

We will build the listener in Rust, as `notcho-devserver::developer`, and expose it to the app through `notcho-ffi` as a `DeveloperListener` object that drives the core directly. The gate gains a `developer` route: `GET /developer?token=<token>`, a loopback `Host`, and no `Origin` at all, since the CLI is not a browser. The listener writes `developer.json` (mode 0600, written to a fresh file and renamed over the old one), polls its socket so a stop is noticed, and keeps one thread per session. A session is one connection: its first `dev.load` of each plugin id asks the app through a `DeveloperEvents` foreign trait, and that plugin's loads wait until the user answers through `DeveloperListener::answer` (per plugin since review 8, NOT-349: the id picks the storage and grants a side-load gets). The `dev.load` payload reader moves from `notcho-dev-host` into the same module, so both hosts read it the same way. The Swift side is a thin `DeveloperLink` adapter (NotchoHostPorts) behind the `DeveloperConnection` port that `DeveloperSettingsModel` already uses.

## Alternatives considered

- **`NWListener` (Network.framework) in Swift.** Native, but the checks, framing and session rules would be written again for macOS only, tested only on macOS, and again for each other host; and every bundle would cross the FFI as Swift values only to cross back for `Core.loadDev`.
- **A separate crate.** Clean, but it would copy the head parser, the constant-time token check, the upgrade and the `dev.load` reader the devserver already has.
- **A token in a header rather than the query.** Equal for a CLI client; the query keeps the gate's one token check for both sockets.

## Consequences

- Every rule is unit-tested in Rust on all three OSes, over real sockets with a fake app, and once through the bindings in Swift.
- `notcho-ffi` (and so the app's static library) now links `notcho-devserver`, `tungstenite` and `image`'s PNG encoder; the linker drops what the app doesn't call.
- NOT-111 (`notcho dev --app`) connects with the URL and messages spec §13.4 names.
- A `dev.load` is answered once the core has run it (NOT-351): the session's thread waits for the core's answer, so a load the core refuses is answered `load-refused` with its reason and gives the session no ownership of the plugin. What the plugin does after it starts reaches the CLI too (NOT-331): the core reports `plugin.loaded`, `plugin.unloaded`, `plugin.log` and its error notices as `plugin.error` through a `Reporter` that never blocks, and the listener's router thread sends each to the session that loaded the plugin last.

## Amendment (T-2108a, T-2206a: Windows and Linux)

The Windows and Linux hosts use the same `DeveloperListener` through notcho-ffi, as this decision expected: each host's adapter (in its `shell.rs`) starts it with `developer.json` in the app's data folder, `%LOCALAPPDATA%\<id>` and `$XDG_DATA_HOME/<id>`, and posts the `DeveloperEvents` to its UI thread. The pane's decisions are shared by both in `notcho-hostkit::developer_settings`, a port of `DeveloperSettingsModel` over the same `DeveloperConnection` port, tested with a fake on every OS. `notcho dev --app` and `notcho doctor` look for the file in those folders. On Windows the file gets no mode: `%LOCALAPPDATA%` is the user's own and other users can't read it by default.
