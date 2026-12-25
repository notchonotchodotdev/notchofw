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
> **notcho is pre-alpha.** The macOS app, the core, the SDK, the CLI, the simulator and the test kit
> work from a checkout of this repository, but nothing is released yet: the packages aren't on npm
> and notcho.app isn't signed or notarized. [Getting started](docs/getting-started.md) runs a plugin
> from a checkout today.

## See it

A plugin draws into the notch's slots: the compact ones beside the notch, and the panel it opens
into. These are the `hello-notch` example in the simulator, which runs the real core and sandbox in
a browser:

| Nothing active                                                                                                                    | Expanded                                                                                                                                                        | Pinned beside the notch                                                                                                                                  |
| --------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| <img src="docs/images/simulator-compact-idle.png" width="268" alt="The simulator's notch, plain black, with no plugin active." /> | <img src="docs/images/simulator-expanded.png" width="420" alt="The expanded panel: the headline Hello from the notch, the time, and a Pin the clock button." /> | <img src="docs/images/simulator-compact-active.png" width="428" alt="The compact notch with a yellow sun icon on the left and the time on the right." /> |

Components drawn by the macOS app's SwiftUI renderer, from its snapshot tests:

<p>
  <img src="docs/images/macos-renderer-components.png" width="320" alt="Count badges in red, blue, green and orange, a Tag chip with a star icon, and a blue Filter chip, on black." />
  <img src="docs/images/macos-renderer-controls.png" width="320" alt="An orange Start button with a play icon, a teal Skip label, and an orange slider, on black." />
</p>

## Write a plugin

This is the whole of hello-notch's [`src/index.tsx`](examples/hello-notch/src/index.tsx), the plugin in
the screenshots above:

```tsx
import { Button, DateText, definePlugin, Icon, notch, Stack, store, Text, useStore } from "@notcho/sdk";

// A store, not useState: the compact and expanded slots are separate components, and both read it.
const pinned = store(false);

function Expanded() {
  const isPinned = useStore(pinned);
  const togglePin = () => {
    pinned.set(!isPinned);
    // An active plugin owns the compact slots beside the notch (spec §9.3).
    void notch.setActive(!isPinned);
  };
  return (
    <Stack spacing={8} padding={16}>
      <Text style="headline">Hello from the notch</Text>
      <DateText style="clock" />
      <Button label={isPinned ? "Unpin the clock" : "Pin the clock"} onPress={togglePin} />
    </Stack>
  );
}

export default definePlugin({
  compact: { leading: () => <Icon name="sun" color="yellow" />, trailing: () => <DateText style="clock" /> },
  expanded: Expanded,
});
```

`DateText` ticks on its own: the host redraws it, so the plugin doesn't render once a second.

## Quick start

You need Git, [Bun](https://bun.sh) 1.2.0 or later and [Rust](https://rustup.rs). From a checkout:

```bash
git clone https://github.com/notchonotchodotdev/notchofw.git
cd notchofw
bun install
bun run --cwd apps/simulator build
cargo build --release -p notcho-dev-host -p notcho-test-host
export NOTCHO_DEV_HOST="$PWD/target/release/notcho-dev-host"
export NOTCHO_TEST_HOST="$PWD/target/release/notcho-test-host"

bun packages/create-notcho-app/src/bin.ts examples/my-plugin --template timer
bun install
cd examples/my-plugin
bun run dev    # notcho dev: builds the plugin and serves the simulator
bun run test   # notcho test: runs its tests against the real core
```

Open the address `notcho dev` prints, and hover or click the notch. On macOS, `bun run dev --app`
also streams the plugin to notcho.app ([build and run it](docs/developing.md)).

Read next: [Getting started](docs/getting-started.md) (Windows and outside the checkout too),
[SDK](docs/sdk.md), [Components](docs/components.md) and [Architecture](docs/architecture.md).

## Features

- **Sandboxed plugins.** Each plugin runs in its own QuickJS runtime with CPU and memory limits,
  no DOM and no Node.
- **Permissions.** A plugin declares what it needs (`network` with its hosts, `storage`,
  `clipboard.read`…) and the user grants it; anything else throws. See [Permissions](docs/permissions.md).
- **Native drawing.** A plugin describes a tree of components and the host draws them with native
  controls, SwiftUI on the Mac. No window code, no native API.
- **The simulator.** `notcho dev` runs the real core and sandbox in a browser on macOS, Windows or
  Linux, with displays, full screen, Reduce Motion, right-to-left and sleep to try.
- **The test kit.** [`@notcho/test`](docs/testing.md) renders a plugin in a headless host, so a
  test can open the notch, press buttons, let time pass and put the Mac to sleep.
- **Multi-display.** One notch per display, or only the one you choose; a faux notch on displays
  without one.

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

## How it works

Plugins **describe** their UI as a tree of components. The host **draws** it with native controls
(SwiftUI on macOS). A plugin never touches the window or a native API, so every plugin looks
consistent, animates smoothly and can't harm your machine.

```mermaid
flowchart LR
    P["Your plugin<br/>(TSX)"] -->|component tree| S["Sandbox<br/>(QuickJS)"]
    S -->|validated tree| C["notcho-core<br/>(Rust)"]
    C -->|state and render frames| M["macOS host<br/>(SwiftUI)"]
    C -->|the same frames| W["Simulator and test host<br/>(any OS)"]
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

| Area                                                | State        | What's there                                                                                                        |
| --------------------------------------------------- | ------------ | ------------------------------------------------------------------------------------------------------------------- |
| Quality gates, spikes, protocol                     | ✅ done      | Coverage, mutation, lint and benchmark gates; the de-risking spikes ([ADRs](docs/adr/)); the shared types           |
| Core: state machine, presentation, sandbox, plugins | ✅ done      | The notch state machine, which plugin shows where, the QuickJS sandbox, install, permissions, storage, services     |
| SDK, UI kit, CLI, simulator, test kit               | 🚧 finishing | `@notcho/sdk`, `@notcho/ui`, `notcho dev`/`build`/`test`/`pack`, `create-notcho-app`, the simulator, `@notcho/test` |
| macOS app                                           | 🚧 finishing | The notch panel and faux notch, animation, the native renderer, settings and the menu bar item; built from source   |
| Samples                                             | 🚧 finishing | `hello-notch`, Focus (a focus timer) and the component gallery, under [examples/](examples/)                        |
| Release 1.0                                         | ⏳ planned   | Signed and notarized app, packages on npm                                                                           |
| Windows and Linux apps                              | ⏳ planned   | 1.1 and 1.2; the CLI, simulator and test host already run there                                                     |

### Platforms

|             | Run notcho.app            | Develop plugins (CLI, simulator, test host) |
| ----------- | ------------------------- | ------------------------------------------- |
| macOS 14+   | 1.0 (notch or faux notch) | from a checkout today                       |
| Windows 10+ | 1.1 (floating island)     | from a checkout today                       |
| Linux       | 1.2 (floating island)     | from a checkout today                       |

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
bun run mutation stryker   # only one of them (stryker or cargo-mutants); CI shards cargo-mutants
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

Read [CONTRIBUTING.md](CONTRIBUTING.md) and spec §3 before your first change. Work is test-first:
a failing test for every edge case, then the code, then the refactor. Every change keeps 100 % line
and branch coverage and a mutation score of 90 % or more, and passes `bun run check`. Work follows
the OpenBoard project `NOT`, one ticket at a time, each ending with a review for gaps
([AGENTS.md](AGENTS.md), [todo.md](todo.md)). Commits follow Conventional Commits.

## Documentation

- Plugin authors: [Getting started](docs/getting-started.md), [SDK](docs/sdk.md),
  [Components](docs/components.md), [UI kit](docs/ui.md), [Testing plugins](docs/testing.md),
  [Manifest](docs/manifest.md), [Permissions](docs/permissions.md) and [Publishing](docs/publishing.md)
- Working on notcho: [Architecture](docs/architecture.md), [Run the app](docs/developing.md),
  the [specification](spec.md) and the [architecture decisions](docs/adr/)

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
