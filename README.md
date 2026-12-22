# Notcho

Build native experiences for the MacBook notch, in TypeScript.

> **Status:** pre-release. Building towards 1.0.0. Tasks are tracked in OpenBoard (project `NOT`); see [todo.md](todo.md) for how and [spec.md](spec.md) for the design.

Notcho is a framework for small, live, glanceable apps that sit in the notch: timers, now playing, build status, downloads, anything you'd glance at. You write a plugin with JSX; Notcho draws it with real native UI, runs it in a sandbox, and handles the window, the hardware notch, hover, animation and accessibility.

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

Plugins **describe** their UI as a tree of components. The host **draws** it with native controls (SwiftUI on macOS). A plugin never touches the window or a native API, so every plugin looks consistent, animates smoothly and can't harm your machine.

```text
your plugin (TSX)  →  sandbox (QuickJS)  →  notcho-core (Rust)  →  native host (SwiftUI)
                                                               →  simulator (any OS)
```

## Platforms

|             | Run Notcho.app        | Develop plugins |
| ----------- | --------------------- | --------------- |
| macOS 14+   | ✅ 1.0                | ✅              |
| Windows 10+ | 1.1 (floating island) | ✅ simulator    |
| Linux       | 1.2 (floating island) | ✅ simulator    |

One `.notchoplugin` package runs on every host without changes.

## Quick start (plugin developers)

You need [Bun](https://bun.sh) 1.1 or later.

```bash
bunx create-notcho-app my-plugin
cd my-plugin
bun install
bun run dev        # notcho dev: opens the simulator with hot reload
bun run test       # notcho test: runs your plugin in the real Notcho core
bun run pack       # notcho pack: produces com.you.my-plugin-1.0.0.notchoplugin
```

Double-click the `.notchoplugin` file on a Mac with Notcho.app installed to install it.

To try your plugin on the real notch while you work, turn on **Developer Mode** in Notcho.app's menu and run `notcho dev --app`.

## Sample app: Focus

[`examples/focus`](examples/focus) is a Pomodoro timer that shows most of the SDK: compact countdown beside the notch, expanded controls, an alert when the session ends, and persisted settings. It ships with Notcho.app.

## Repository layout

```text
crates/      Rust: protocol, core, sandbox, Swift bindings, simulator server
hosts/macos  Notcho.app (Swift, SwiftUI, AppKit)
packages/    @notcho/sdk, @notcho/test, @notcho/cli, create-notcho-app
apps/        simulator UI
examples/    hello-notch, focus
docs/        guides and reference
```

## Building from source

Requirements: Rust (pinned in `rust-toolchain.toml`, plus nightly for branch coverage), Bun 1.1+, Node LTS (runs Vitest), and for the Mac app Xcode 16+ on macOS 14+. The lint gates also need `taplo`, `shellcheck`, `shfmt` and `actionlint` on your `PATH` (macOS: `brew install taplo shellcheck shfmt actionlint`). `bun run mutation` also needs `cargo install --locked cargo-mutants`.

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

Building the SDK, CLI, simulator and Notcho.app (`bun run build`, `bun run macos:build`) arrives with their milestones.

## Contributing

Everything is built test-first, with a 100 % line and branch coverage gate and SOLID rules (core logic depends on ports, never directly on the OS, QuickJS, the network or the clock). Read [CONTRIBUTING.md](CONTRIBUTING.md) and spec §3 before your first change. Work follows the OpenBoard project `NOT`, one ticket at a time (rules in [todo.md](todo.md)).

Task statuses are updated only in OpenBoard (project `notchofw`, key `NOT`), never in a file in this repository. After every ticket, before the next one starts, there is a mandatory completion check: all tests written and passing, 100 % line and branch coverage, then a re-analysis for gaps (spec §3.5, [AGENTS.md](AGENTS.md)).

## Documentation

- [Specification](spec.md)
- Getting started: `docs/getting-started.md`
- SDK reference: `docs/sdk.md`
- Components: `docs/components.md`
- Manifest and permissions: `docs/manifest.md`
- Testing plugins: `docs/testing.md`
- [Architecture decisions](docs/adr/)
- [Contributing](CONTRIBUTING.md)

The other `docs/` files don't exist yet. They're written as part of 1.0.0.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Notcho by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

Third-party software that ships with Notcho is listed, with its licences, in [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES). `bun run format` regenerates it, and `bun run check` fails when it is stale or a shipped dependency has no licence or a copyleft one.
