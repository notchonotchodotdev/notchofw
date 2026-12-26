# Architecture

This page is for people who work on notcho itself, or who want to know how it fits together. You don't need it to write a plugin. The design is in the [specification](../spec.md): §3 (principles), §5 (architecture), §6 (host ports), §13 (security) and §14 (protocol).

## The big picture

notcho has three layers. The plugin describes its UI. The core decides everything. The host draws and reports input.

```text
        Plugin (TypeScript + JSX, @notcho/sdk bundled in)
                         │
   Plugin sandbox: one QuickJS runtime and one thread per plugin
                         │ messages
   notcho-core: one Rust actor that owns all state
                         │ host ports (fire-and-forget) and host events
        ┌────────────────┼──────────────────┬──────────────────┐
        ▼                ▼                  ▼                  ▼
   macOS host       Simulator           Test host        Windows / Linux
   (SwiftUI)        (browser)           (stdio)          (planned: 1.1, 1.2)
```

Four rules hold everywhere (spec §5.3):

1. The core never calls OS APIs, QuickJS, HTTP or the file system directly. It goes through ports.
2. A plugin never reaches a host. Every call goes through the core.
3. A host never decides state. It reports input and draws what the core says.
4. The simulator and the test host use the real core and the real sandbox.

## The core is an actor

The core owns all state and handles one message at a time from its inbox (spec §5.1). A message is a host event (a pointer move, a key, a display change), a plugin's message (a render, a host call), a timer that fell due, or a host command (install, enable, grant, a setting).

```text
inbox ─► one message ─► the logic (state machine, presentation, permissions, plugins)
                              │
                              └─► effects: frames to the host, calls to sandboxes, timers
```

What this buys:

- **No locks across calls.** Every public `Core` call only puts a message in the inbox and returns. The core never waits on a host or a sandbox, so a host's main thread can't deadlock with it.
- **Bounded input.** The inbox has a fixed size. A host event past it is refused (`Rejected::Full`) instead of blocking. A pointer move replaces the last queued move for the same display, so moves never fill it. Plugin messages are bounded per plugin instead.
- **Its own timers.** The actor thread waits for the next message or the next deadline, whichever comes first. Deadlines are on the monotonic clock, which counts sleep, so overdue timers fire once on wake ([ADR 0004](adr/0004-timers-across-sleep-and-app-nap.md)).
- **Contained panics.** A panic in the core loses only the message it was handling. The core's logic is rebuilt from the saved settings, and the host's latest state (displays, lock, sleep, focus, full screen) is replayed into it. A fourth crash within 60 s stops the core for good. No panic crosses the FFI boundary.
- **Ordered frames.** Every state frame and render frame carries a sequence number from one counter. A host drops a frame older than the last one it applied in the same stream (`FrameGate` in `notcho-protocol`).

Inside the actor, `notcho_core::driver::Driver` is the logic. It steps the notch state machines (spec §8), the presentation stage (§9) and the plugin manager (§12.3, §13.2) together for each message.

## Ports and fakes

The core depends on small interfaces, called ports. The real adapter is wired in at the edge, the composition root. Tests wire in a fake (spec §3.2). That is how the core is tested with no real clock, network, disk or window, and how it reaches 100 % coverage.

| Port                      | Real adapter                     | Fake for tests                       |
| ------------------------- | -------------------------------- | ------------------------------------ |
| `Clock`                   | the system clock                 | `VirtualClock`                       |
| `Scheduler`               | deadlines on the monotonic clock | a scheduler on the virtual clock     |
| `ScriptEngine`            | QuickJS (`notcho-sandbox`)       | `FakeEngine`, scripted               |
| `HttpClient` + `Resolver` | `reqwest` + a filtering resolver | `MemoryHttpClient`, `MemoryResolver` |
| `KvStore`                 | files, written atomically        | `MemoryKvStore`                      |
| `PackageArchive`          | a zip reader                     | `MemoryArchive`                      |
| `SettingsRepo`            | a JSON file                      | `MemorySettingsRepo`                 |
| `Logger`                  | `tracing`, the rotating log file | a capturing logger                   |
| Host ports (below)        | the macOS host, the simulator    | `RecordingHost`                      |

The rule: a service gets only the ports it uses, and a fake must behave like the real adapter. When you add a dependency on the outside world, add a port and a fake for it, not a direct call.

### The host ports

A host implements five small ports (spec §6). Every call is fire-and-forget and returns nothing. When an answer is needed, it comes back later as a host event.

| Port                 | What the core asks                                               | The answer                                    |
| -------------------- | ---------------------------------------------------------------- | --------------------------------------------- |
| `Presenter`          | Draw a state frame or a render frame; here are an image's pixels | none                                          |
| `ClipboardPort`      | Read or write clipboard text                                     | `ClipboardText` host event                    |
| `UrlOpener`          | Open this `https:` or `mailto:` link                             | none                                          |
| `PermissionPrompter` | Ask the user about an install; close a prompt the core cancelled | `PermissionDecision` or `PermissionCancelled` |
| `Notifier`           | Show this notice (info, warning or error)                        | none                                          |

Everything else the host pushes into the core as a `HostEvent`: displays, pointer, keys, the hotkey, focus, UI events (a handler fired), appearance (Reduce Motion, Increase Contrast, locale) and system events (sleep, wake, lock, clock changes, full screen).

## Humble native hosts

Code that can't be unit tested, such as AppKit windows, SwiftUI view bodies and event monitors, is kept as thin as possible (spec §3.3). On macOS:

- **`NotchoHostKit`**, a pure Swift package with no AppKit or SwiftUI, holds every decision: geometry, coordinate conversion, hit testing, click-through, focus, input routing, mapping trees to view models, colours and icons. It is covered 100 %.
- **`NotchoViews`** holds the SwiftUI views that draw each component. Snapshot tests cover them.
- **`NotchoHostPorts`** holds the port classes that the core calls. They hop to the main actor and leave the decisions to `NotchoHostKit`.
- **The app target** holds only thin adapters: the `NSPanel`, the event monitors, `NSScreen`, the pasteboard, the menu bar and Settings. They are on the coverage allowlist and checked by snapshots and a manual QA list.

If you find a decision in an adapter, move it into `NotchoHostKit` and test it there.

## The plugin sandbox

Each plugin runs in its own QuickJS runtime on its own thread, with no shared heap (spec §13.2, [ADR 0005](adr/0005-plugin-sandbox-on-rquickjs.md)). A slow or broken plugin can't stall the core or another plugin.

The sandbox has no ambient authority: no file system, no processes, no FFI, no `eval` or `new Function`. Its only way out is the bridge: `render(frame)` and `call(api, args)`. Every call goes to the core, which checks the permission (spec §13.1) before any service runs it.

The limits:

| Limit          | Value                                                  |
| -------------- | ------------------------------------------------------ |
| Heap           | 64 MB                                                  |
| Stack          | 512 KB (2.5 MB on Windows, for the same depth)         |
| CPU per job    | 50 ms, including the microtasks it queues              |
| CPU on average | 500 ms a second, from a 1 s bank the plugin earns back |
| Timers         | 100 live                                               |
| Fetches        | 4 at once, 64 waiting                                  |
| Tree           | 2,000 nodes, 256 KB of JSON per frame                  |
| Frames         | 60 a second per plugin                                 |
| Host calls     | 256 waiting, 16 MB of arguments together, 4 MB each    |
| Console        | 100 lines a second, each cut at 8 KB                   |

What happens when a plugin breaks a limit:

- **CPU.** The job is interrupted. Three interrupts within a minute suspend the plugin until it is next started.
- **Memory.** Running out counts as a crash.
- **Crashes.** A crashed plugin restarts after 1 s, 5 s, then 30 s. After 3 crashes in 5 minutes it is disabled, and Settings shows the error with a Re-enable button.
- **A throw** fails only the job it happened in. The plugin runs on, and a frame that failed to render keeps the last good tree.

At most 32 plugins can be enabled at once.

## The protocol

The core and every host speak one protocol, version 1 (spec §14). The Rust types in `notcho-protocol` are the source of truth. TypeScript types come from them through `ts-rs`, and JSON Schema through `schemars`.

Over a WebSocket or stdio, each message is an envelope:

```json
{ "v": 1, "id": "7", "type": "host.event", "payload": { "type": "focus", "value": true } }
```

The main message types:

| Type                                           | Direction   | What it carries                                                    |
| ---------------------------------------------- | ----------- | ------------------------------------------------------------------ |
| `hello`                                        | both        | The versions each side speaks. The highest common one wins.        |
| `host.event`                                   | host → core | Any `HostEvent`.                                                   |
| `state.frame`                                  | core → host | The notch's state, frame, spring, look and which plugins it shows. |
| `render.frame`                                 | core → host | A plugin's trees, by slot.                                         |
| `permission.prompt`                            | core → host | An install to ask the user about.                                  |
| `clipboard.read`, `url.open`, `host.notice`, … | core → host | The other host ports.                                              |
| `dev.load`                                     | tool → core | A plugin bundle to side-load.                                      |
| `test.*`                                       | test → core | Test control: time, clock, displays, grants, mocks.                |
| `error`                                        | either      | `{ code, message, requestId? }`                                    |

A few rules:

- Messages over 4 MB are refused. Malformed JSON closes the connection.
- A message type a side doesn't know is ignored. A request (a message with an `id`) of an unknown type is answered `unknown-type`, so a newer peer learns at once ([ADR 0016](adr/0016-answer-unknown-requests.md)).
- Geometry is in points, display-local, with the origin at the top left and y pointing down. Each host converts at its own edge.

## The FFI bridge

The macOS app runs the core in its own process. `notcho-ffi` exports the `Core` and the host port interfaces over UniFFI, as a static library in a universal XCFramework ([ADR 0006](adr/0006-core-to-swift-over-uniffi.md), spec §14.1).

- What the wire already carries crosses as its protocol JSON: `Core.send` takes a `host.event` payload, and `Presenter` gets state and render frames as JSON. So the Swift host reads exactly what the simulator reads.
- The rest crosses as UniFFI records: notices, prompts and log records.
- Besides the five host ports, the app implements `LogPort` (logs to the system log and the rotating file), `SettingsObserver` (the settings the host applies, such as the hotkey) and `PluginsObserver` (the installed plugins, for the menu bar and Settings).
- Host commands (`install`, `uninstall`, `enable`, `disable`, `grant`, `setSetting`, `loadDev`, `unload`) are queued on the actor in turn with events.
- There are no async ports or async exported methods. Port calls run on the core's thread and must not block.

`hosts/macos/NotchoCoreFFI/build.sh` builds the library and generates the Swift bindings.

## The dev host and the test host

Both run the real core and the real sandbox. Only the edges differ.

- **Dev host** (`notcho-dev-host`, run by `notcho dev`): the core behind the devserver, which serves the simulator page and speaks the protocol over a WebSocket on `127.0.0.1` only, with a token in the URL and `Origin` checks (spec §16). The CLI sends it `dev.load` lines on stdin for each build. The simulator grants every permission a plugin declares.
- **Test host** (`notcho test-host`, run by `@notcho/test`): the core on stdio, one envelope per line, on a virtual clock that starts at the Unix epoch (spec §17). Each request is answered only once every plugin it reached has settled, so tests are deterministic. [Testing plugins](testing.md) covers the API.

The web simulator in `apps/simulator` draws what the devserver sends. A shared fixture corpus keeps its renderer and the SwiftUI one in step ([Renderer parity](parity.md)).

## Crates and packages

Rust crates, in `crates/`:

| Crate              | What it is                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `notcho-protocol`  | The shared types: host events, frames, trees, manifest, permissions. No dependencies on the others.                                                                                                                                                                                                                                                                                                                                         |
| `notcho-core`      | The actor, state machine, presentation, permissions, plugin manager and services, behind ports.                                                                                                                                                                                                                                                                                                                                             |
| `notcho-sandbox`   | The real `ScriptEngine`: QuickJS through `rquickjs`.                                                                                                                                                                                                                                                                                                                                                                                        |
| `notcho-network`   | The real `HttpClient` and `Resolver`: `reqwest` and the OS resolver.                                                                                                                                                                                                                                                                                                                                                                        |
| `notcho-devserver` | The WebSocket transport for the simulator, and the app's developer connection.                                                                                                                                                                                                                                                                                                                                                              |
| `notcho-dev-host`  | What `notcho dev` runs: the core and sandbox behind the devserver.                                                                                                                                                                                                                                                                                                                                                                          |
| `notcho-test-host` | What `@notcho/test` drives: the core and sandbox on stdio, on a virtual clock.                                                                                                                                                                                                                                                                                                                                                              |
| `notcho-ffi`       | The macOS app's way into the core, over UniFFI, and the app's composition root.                                                                                                                                                                                                                                                                                                                                                             |
| `notcho-cli`       | The native `notcho` binary that `@notcho/cli` runs.                                                                                                                                                                                                                                                                                                                                                                                         |
| `notcho-hostkit`   | The Windows and Linux hosts' shared decisions, pure and platform free: shape, click-through, monitors, full screen, look, spring, panels, the render tree, stack layout, accessibility, focus order, `DateText`, the ports' URL check, notice text and permission prompt, the host's own settings and the panel's keyboard, and the app shell: the icon's menu, Settings' rows, opened packages and the hosts' own text (a Fluent catalog). |

TypeScript packages and apps:

| Package                      | What it is                                                                                  |
| ---------------------------- | ------------------------------------------------------------------------------------------- |
| `packages/sdk`               | `@notcho/sdk`: `definePlugin`, the JSX runtime, components, hooks and the bridge.           |
| `packages/cli`               | `@notcho/cli`: the `notcho` command (`dev`, `build`, `validate`, `test`, `pack`, `doctor`). |
| `packages/testing`           | `@notcho/test`: tests against the real core, through the test host.                         |
| `packages/create-notcho-app` | `create-notcho-app`: makes a new plugin project.                                            |
| `apps/simulator`             | The simulator page the devserver serves.                                                    |

Native hosts, in `hosts/`: `hosts/macos` (`NotchoHostKit`, `NotchoViews`, `NotchoCoreFFI` with `NotchoHostPorts`, and the `NotchoHost` app); `hosts/windows`, the Windows host's Rust workspace crate on `windows-rs` ([ADR 0025](adr/0025-windows-host-in-rust-on-windows-rs.md)); and `hosts/linux`, the Linux host's, on gtk4-rs ([ADR 0026](adr/0026-linux-host-on-gtk4-with-layer-shell-and-an-x11-fallback.md)). The Windows host starts the core and draws an island per monitor, springing, cross-fading, click-through outside the shape and reporting hover, clicks and full screen, and serves the clipboard, URL, permission-prompt and notice ports on its UI thread (a modeless prompt window, notification-area toasts); the Linux host does the same in a layer surface per output, or an override-redirect X11 window where the compositor has no layer-shell (GNOME, through Xwayland), its input region the shape, following the monitors as they come, go and rescale, and reports full screen on X11; it serves the same ports with GTK and D-Bus (desktop notifications), and sends sleep, wake, lock and unlock (logind), clock and time-zone changes (a timerfd, timedated), the appearance (the Settings portal), focus lost, and the hotkey (`XGrabKey` on X11, the GlobalShortcuts portal on a Wayland session, a conflict sent as a notice). Their native code builds only on their own OS; their libraries build and are tested everywhere.

## How to add a host

There is a macOS host today. Windows (1.1) and Linux (1.2) hosts are planned, and adding them must not change the plugin API, the protocol or the package format (spec §2, §21). A new platform host needs to:

1. **Reach the core.** Either link it in process, or speak protocol v1 over a socket or stdio as the simulator does. A host written in Swift crosses UniFFI (`notcho-ffi`); a host written in Rust depends on `notcho-ffi` as an ordinary Rust library and builds the same `Core`, with the same composition root and the same frame JSON, without generated bindings. The Windows and Linux hosts do this ([ADR 0025](adr/0025-windows-host-in-rust-on-windows-rs.md), [ADR 0026](adr/0026-linux-host-on-gtk4-with-layer-shell-and-an-x11-fallback.md)).
2. **Implement the five host ports.** `Presenter`, `ClipboardPort`, `UrlOpener`, `PermissionPrompter` and `Notifier`. Never block in them: hand work to your UI thread and return.
3. **Report the world as host events.** Send `displaysChanged` with each display's bounds, scale, notch (or none) and menu bar height, in display-local points with the origin top left. Then send pointer moves, clicks and enter/exit over the shape, keys while the panel has focus, the hotkey, focus changes, sleep and wake, lock and unlock, clock changes, full-screen changes per display, and `appearanceChanged` (Reduce Motion, Increase Contrast, locale, right-to-left).
4. **Draw what the frames say.** Drop frames older than the last applied in their stream (`FrameGate`). Draw the shape from the state frame's frame and look, animate with the spring it names (or the cross-fade under Reduce Motion), and draw the trees of the plugins its `visible` field names, one renderer per component.
5. **Decide nothing.** No state, no priority, no timers of your own. Put the platform's own decisions (hit testing, click-through, coordinate conversion, key focus) in a pure, fully tested library, as `NotchoHostKit` does, and keep the native adapters thin. The Windows and Linux hosts share theirs, the `notcho-hostkit` crate: it ports `NotchoHostKit`'s decisions with the same test cases, and adds the spring both step, checked against values sampled from SwiftUI (spec §5.2).
6. **Pass the shared corpora.** The render corpus (`crates/notcho-protocol/tests/fixtures/render-corpus.json`) and the compatibility corpora keep renderers in step.

On a display without a notch, draw the island at the top centre. The core already computes its frames.
