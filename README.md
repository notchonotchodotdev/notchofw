<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/notcho-lockup.svg" />
  <source media="(prefers-color-scheme: light)" srcset="assets/brand/notcho-lockup-light.svg" />
  <img src="assets/brand/notcho-lockup-light.svg" alt="notcho" height="64" />
</picture>

**Little apps for the top of your screen. notcho runs them sandboxed and draws them natively.**

Small, live, glanceable apps that sit at the top of your screen: timers, now playing, build status,
downloads. Where the screen has a notch they live in it; everywhere else notcho draws a faux notch, an
island at the top centre. You write the plugin in JSX once; notcho draws it with real native UI, runs it
in a sandbox, and handles the window, the notch, hover, animation and accessibility. 1.0 ships the
macOS app; the Windows and Linux hosts follow.

**[Try the interactive demo →](https://notchonotchodotdev.github.io/notchofw/#try-it)**

[![CI](https://github.com/notchonotchodotdev/notchofw/actions/workflows/ci.yml/badge.svg)](https://github.com/notchonotchodotdev/notchofw/actions/workflows/ci.yml)
[![Coverage: 100 %](https://img.shields.io/badge/coverage-100%25%20lines%20%2B%20branches-brightgreen)](#quality-bar)
[![Mutation score ≥ 90 %](https://img.shields.io/badge/mutation%20score-%E2%89%A590%25-brightgreen)](#quality-bar)
[![License: MIT or Apache-2.0](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-blue)](#license)
![Status: pre-alpha](https://img.shields.io/badge/status-pre--alpha-orange)

</div>

> [!IMPORTANT]
> **notcho is pre-alpha and not usable yet.** The foundations are being built test-first, one
> ticket at a time. There is no app, SDK or CLI to install today; watch the repo to follow along.
> Screenshots and a quick start arrive with the first runnable host.

## Every screen

You don't need a notch. Where there is a hardware notch, notcho uses it; everywhere else it draws a
faux notch, a black island at the top centre that behaves the same way.

| Screen                                        | What you get                                      | When       |
| --------------------------------------------- | ------------------------------------------------- | ---------- |
| MacBook with a notch (2021 and later)         | Plugins live in the hardware notch                | notcho 1.0 |
| MacBook without a notch, any external display | A faux notch at the top centre                    | notcho 1.0 |
| Several displays                              | One notch per display, or just the one you choose | notcho 1.0 |
| Windows                                       | The same floating island                          | notcho 1.1 |
| Linux (GTK 4, Wayland or X11)                 | The same floating island                          | notcho 1.2 |

A plugin is one package that runs unchanged on every one of them.

## What a plugin will look like

This is the target API from the [specification](spec.md). The SDK doesn't exist yet.

```tsx
/** @jsxImportSource @notcho/sdk */
import { definePlugin, Stack, Text, DateText, Icon } from "@notcho/sdk";

export default definePlugin({
  compact: {
    leading: () => <Icon name="clock" />,
    trailing: () => <DateText style="clock" />, // ticks on its own; no re-render
  },
  expanded: () => (
    <Stack padding={16}>
      <Text style="headline" value="Hello, notch" />
    </Stack>
  ),
  expandedSize: { width: 300, height: 80 },
});
```

## How it works

Plugins **describe** their UI as a tree of components. The host **draws** it with native controls
(SwiftUI on macOS). A plugin never touches the window or a native API, so every plugin looks
consistent, animates smoothly and can't harm your machine.

```mermaid
flowchart LR
    P["Your plugin<br/>(TSX)"] -->|component tree| S["Sandbox<br/>(QuickJS)"]
    S -->|validated tree| C["notcho-core<br/>(Rust)"]
    C -->|state and render frames| M["macOS host<br/>(SwiftUI)"]
    C -->|the same frames| W["Simulator<br/>(any OS)"]
    C -.->|the same frames| L["Windows and Linux hosts<br/>(planned, 1.1 and 1.2)"]
    M -->|pointer, keys, system events| C
    W -->|events| C
```

- **notcho-core** makes every decision: the notch state machine, geometry, which plugin is shown,
  permissions, storage and timers. It reaches the outside world only through small ports, so all
  of it runs under test without a Mac.
- **Hosts are thin.** They draw frames and report input. Their logic lives in `NotchoHostKit`, a
  pure Swift package with full test coverage; only the native glue stays outside it.
- **One package everywhere:** a `.notchoplugin` runs unchanged on every host.

## Where it stands

| Area                                           | State          | What's there                                                                                                                                         |
| ---------------------------------------------- | -------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| Quality gates                                  | ✅ done        | Coverage, mutation, lint, format, licence-notice and benchmark gates, with their own self-tests and git hooks                                        |
| Spikes                                         | ✅ done        | Click-through, full-screen detection, timers across sleep, QuickJS sandbox, Rust-to-Swift bindings, global hotkey ([ADRs](docs/adr/))                |
| Protocol (`notcho-protocol`)                   | ✅ done        | Geometry, host events, state and render frames, components, tree validation, manifest v1, wire protocol, generated TypeScript types and JSON Schemas |
| Core foundations (`notcho-core`)               | 🚧 in progress | Clock, timers, ids, logging, plugin storage, settings with migrations, host ports, the core actor with crash recovery. Next: the state machine (M4)  |
| State machine, presentation, sandbox, SDK, CLI | ⏳ planned     | Milestones M4 to M12                                                                                                                                 |
| macOS host and simulator                       | ⏳ planned     | Milestones M11 and M13 to M16                                                                                                                        |
| Focus sample app                               | ⏳ planned     | Milestone M17                                                                                                                                        |

### Platforms (planned)

|             | Run notcho.app            | Develop plugins |
| ----------- | ------------------------- | --------------- |
| macOS 14+   | 1.0 (notch or faux notch) | 1.0             |
| Windows 10+ | 1.1 (floating island)     | 1.0, simulator  |
| Linux       | 1.2 (floating island)     | 1.0, simulator  |

## Quality bar

Everything is written test-first, and CI enforces it on macOS, Windows and Linux:

- **100 % line and branch coverage** for Rust, TypeScript and Swift. An exception needs a written
  reason in [coverage-allowlist.md](coverage-allowlist.md).
- **Mutation testing** with cargo-mutants and Stryker, at a score of 90 % or more.
- **Ports and fakes:** core logic never calls the OS, the network or the clock directly, so tests
  are fast and deterministic.
- **Everything is formatted and linted**, with nothing excluded: Biome, rustfmt, clippy
  `-D warnings`, swift-format, taplo, shellcheck, shfmt and actionlint.
- **Benchmarks** fail CI when one regresses by more than 10 %.

## Building from source

Requirements: Rust (pinned in `rust-toolchain.toml`, plus nightly for branch coverage), Bun 1.1+,
Node LTS (runs Vitest), and Xcode 16+ on macOS 14+ for the Swift package. The lint gates also need
`taplo`, `shellcheck`, `shfmt` and `actionlint` on your `PATH` (macOS:
`brew install taplo shellcheck shfmt actionlint`). `bun run mutation` also needs
`cargo install --locked cargo-mutants`.

```bash
bun install                # also installs the git hooks (staged-file lint, commit-message check)
bun run test               # every test suite
bun run coverage           # fails below 100 % line + branch coverage
bun run check              # skipped tests, allowlist, types, lint, format, licence notices
bun run format             # fix formatting (Biome, rustfmt, swift-format)
bun run verify-gates       # self-tests for the gates and the git hooks
bun run mutation           # Stryker + cargo-mutants; fails below a 90 % score (nightly in CI)
bun run bench-compare      # fails if a criterion benchmark regressed over 10 % against its baseline
```

### Repository layout

```text
crates/notcho-protocol   shared types, wire protocol, generated TypeScript and JSON Schemas
crates/notcho-core       the core: ports and adapters today, the actor next
crates/notcho-sandbox    plugin sandbox (QuickJS), in M6
crates/notcho-ffi        Swift bindings, with the macOS host
crates/notcho-devserver  simulator server, in M11
hosts/macos              NotchoHostKit (pure Swift logic) and notcho.app; see docs/developing.md
tooling/gates            the gates behind bun run test, coverage, check and mutation
docs/adr                 architecture decisions
```

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) and spec §3 before your first change. Work follows the
OpenBoard project `NOT`, one ticket at a time. Every ticket ends with a completion check: all tests
written and passing, 100 % coverage, checks and mutation passing, then a review for gaps
([AGENTS.md](AGENTS.md), [todo.md](todo.md)). Commits follow Conventional Commits.

## Documentation

- [Specification](spec.md): the full design
- [Architecture decisions](docs/adr/)
- [Contributing](CONTRIBUTING.md)

Guides for plugin authors: [Getting started](docs/getting-started.md), [SDK](docs/sdk.md),
[Components](docs/components.md), [Manifest](docs/manifest.md) and [Permissions](docs/permissions.md). A testing guide is written as part
of 1.0.0.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
notcho by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any
additional terms or conditions.

Third-party software that ships with notcho is listed, with its licences, in
[THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES). `bun run format` regenerates it, and `bun run check`
fails when it is stale or a shipped dependency has no licence or a copyleft one.
