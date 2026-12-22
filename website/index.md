<div class="notch-section">

::: warning PRE-ALPHA
Notcho is **pre-alpha and not usable yet**. The foundations are being built test-first, one ticket at a time. There is no app, SDK or
CLI to install today; [watch the repo](https://github.com/notchonotchodotdev/notchofw) to follow along.
:::

## Try it

Pick a screen and a plugin, then hover or click the notch.

<NotchDemo />

## What Notcho is

Notcho is a framework for small, live apps that sit at the top of your screen: timers, now playing, build status, downloads. You write the
plugin; Notcho handles the window, the notch, hover, animation and accessibility.

**You don't need a MacBook with a notch.** Where there is a hardware notch, Notcho uses it. Everywhere else it draws a faux notch, a black
island at the top centre that behaves the same way:

| Screen                                        | What you get                                      | When       |
| --------------------------------------------- | ------------------------------------------------- | ---------- |
| MacBook with a notch (2021 and later)         | Plugins live in the hardware notch                | Notcho 1.0 |
| MacBook without a notch, any external display | A faux notch at the top centre                    | Notcho 1.0 |
| Several displays                              | One notch per display, or just the one you choose | Notcho 1.0 |
| Windows                                       | The same floating island                          | Notcho 1.1 |
| Linux (GTK 4, Wayland or X11)                 | The same floating island                          | Notcho 1.2 |

A plugin is one package that runs unchanged on every one of them.

## How it works

Plugins **describe** their UI as a tree of components. The host **draws** it with native controls. A plugin never touches the window or a
native API, so every plugin looks consistent and can't harm your machine.

<div class="flow">
  <span>Your plugin (TSX)</span><b>→</b><span>Sandbox (QuickJS)</span><b>→</b><span>notcho-core (Rust)</span><b>→</b><span>macOS, Windows or Linux host, or the simulator</span>
</div>

- **notcho-core** makes every decision: the notch state machine, geometry, which plugin is shown, permissions, storage and timers. It
  reaches the outside world only through small ports, so all of it runs under test without a Mac.
- **Hosts are thin.** They draw frames and report input. Their logic lives in `NotchoHostKit`, a pure Swift package with full test
  coverage.
- **One package everywhere:** a `.notchoplugin` runs unchanged on every host.

## What a plugin will look like

::: info Planned API
This is the target API from the [specification](/spec). The SDK doesn't exist yet.
:::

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

## Where it stands

| Area                                           | State          | What's there                                                                                                                                        |
| ---------------------------------------------- | -------------- | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| Quality gates                                  | ✅ done        | Coverage, mutation, lint, format, licence-notice and benchmark gates, with their own self-tests and git hooks                                       |
| Spikes                                         | ✅ done        | Click-through, full-screen detection, timers across sleep, QuickJS sandbox, Rust-to-Swift bindings, global hotkey                                   |
| Protocol (`notcho-protocol`)                   | ✅ done        | Geometry, events, frames, components, tree validation, manifest v1, wire protocol, generated types and schemas                                      |
| Core foundations (`notcho-core`)               | 🚧 in progress | Clock, timers, ids, logging, plugin storage, settings with migrations, host ports, the core actor with crash recovery. Next: the state machine (M4) |
| State machine, presentation, sandbox, SDK, CLI | ⏳ planned     | Milestones M4 to M12                                                                                                                                |
| macOS host and simulator                       | ⏳ planned     | Milestones M11 and M13 to M16                                                                                                                       |

Planned platforms: Notcho.app on macOS 14+ at 1.0, on any Mac display, with or without a notch. Windows and Linux get the same faux notch in
1.1 and 1.2. Plugin development works on all three from 1.0, with the simulator.

## Quality bar

- **100 % line and branch coverage** for Rust, TypeScript and Swift.
- **Mutation testing** with cargo-mutants and Stryker, at a score of 90 % or more.
- **Ports and fakes:** core logic never calls the OS, the network or the clock directly, so tests are fast and deterministic.
- **Everything is formatted and linted**, with nothing excluded.
- **Benchmarks** fail CI when one regresses by more than 10 %.

## Learn more

- [Specification](/spec): the full design
- [Architecture decisions](/docs/adr/0001-record-architecture-decisions)
- [Source on GitHub](https://github.com/notchonotchodotdev/notchofw) · [Contributing](https://github.com/notchonotchodotdev/notchofw/blob/main/CONTRIBUTING.md)

</div>
