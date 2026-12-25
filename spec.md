# notcho — Native Desktop Notch Framework

**Engineering Specification v1.1**

Status: Proposed (awaiting approval)
Target release: 1.0.0
Supersedes: v1.0 draft and v0.1

Changes from the v1.0 draft are listed in Appendix A.

---

## 1. Product vision

notcho is an open framework for little apps at the top of the screen: in the notch where a display has one, and in a floating island where it doesn't. 1.0 ships the macOS host; the Windows and Linux hosts follow.

It gives developers:

- A native desktop host that owns the notch window, its shape, its animations and its input.
- A TypeScript SDK for writing plugins with JSX.
- A sandbox that runs third-party plugins safely.
- A fixed set of native UI components that every plugin is drawn with.
- A simulator, a CLI and a test harness that work on macOS, Windows and Linux.

### Core principle

**Plugins describe. The host draws.**

A plugin never draws pixels and never touches a native API. It runs in a sandbox and returns a description of its UI as a tree of components. The host turns that tree into native UI on each operating system. This is the same model as Apple's Live Activities and widgets.

This model gives us:

1. **Polish.** The host owns every pixel and every animation. No plugin can make the notch stutter or look out of place.
2. **Safety.** A plugin can only send data and call the functions it was granted.
3. **Portability.** One plugin package runs on every host, in the simulator and in tests, unchanged.
4. **Longevity.** No third-party UI framework sits between us and the operating system.

The cost: plugins cannot draw arbitrary graphics. They compose the component set in §10. A `Canvas` component may come after 1.0.

---

## 2. Scope of 1.0.0

### In scope

| Area           | 1.0.0 deliverable                                                                                                                                                                                                            |
| -------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| macOS host     | Production-quality app: notch panel, physical notch detection, island on displays without a notch, hover/click/hotkey expansion, animations, menu bar item, settings, plugin install, launch at login. Signed and notarized. |
| Core runtime   | Rust: state machine, presentation manager, permissions, plugin management, services, plugin sandbox.                                                                                                                         |
| SDK            | `@notcho/sdk`: `definePlugin`, JSX runtime, components, hooks, stores, host APIs.                                                                                                                                            |
| Test harness   | `@notcho/test`: runs plugins in the **real** core and sandbox with virtual time.                                                                                                                                             |
| Simulator      | Runs on macOS, Windows and Linux with the real core and sandbox; only the renderer differs.                                                                                                                                  |
| CLI            | `notcho dev`, `build`, `validate`, `test`, `pack`, `doctor`; `bunx create-notcho-app` with templates.                                                                                                                        |
| Plugin package | `.notchoplugin` format, manifest schema v1, validation, install, update, uninstall.                                                                                                                                          |
| Sample app     | **Focus**, a Pomodoro timer using most of the SDK; plus `hello-notch`.                                                                                                                                                       |
| Docs           | Getting started, SDK, components, manifest, permissions, presentation, publishing, architecture, ADRs.                                                                                                                       |

### Out of scope for 1.0.0 (planned)

| Item                                                                                         | Target      |
| -------------------------------------------------------------------------------------------- | ----------- |
| Windows host (floating island)                                                               | 1.1         |
| Linux host (floating island; GTK 4, Wayland layer-shell, X11)                                | 1.2         |
| Auto-update of the host app                                                                  | 1.1         |
| Plugin signing and a plugin directory                                                        | 1.x         |
| Media (now playing) permission                                                               | 1.x         |
| `Canvas` component, `Intl` in the sandbox                                                    | 1.x         |
| Marketplace, accounts, sync, AI features, plugin-to-plugin communication, native plugin code | Not planned |

Adding the Windows and Linux hosts must not change the plugin API, the protocol, or the package format (§21).

---

## 3. Engineering principles

These apply to every line of code in the repository.

### 3.1 Test-driven development

1. **Red → green → refactor.** Every behaviour starts as a failing test. Production code is written only to make a failing test pass.
2. **Edge cases first.** Each ticket lists its edge cases. They are written as tests before the happy path is considered done.
3. **100 % coverage gate.** Line **and** branch coverage of 100 % for all first-party code, enforced in CI on every pull request. A PR that lowers coverage fails.
4. **Coverage is not enough.** Mutation testing runs nightly on logic-heavy code (state machine, presentation, validators, permissions, SDK reconciler) with a minimum mutation score of 90 %.
5. **Exclusions are explicit.** Generated code (UniFFI, `ts-rs`, Xcode-generated) and the thin native adapters in §3.3 are excluded by an allowlist file, each entry with a one-line reason. Adding an entry needs review.
6. **Deterministic tests.** No real clocks, sleeps, network, filesystem or randomness in unit tests. All of these come in through ports (§3.2) with fakes.
7. **One ticket at a time.** A ticket is started only when the previous ticket is Done, including all its edge-case tests and the completion check in §3.5.

### 3.2 SOLID

- **Single responsibility.** Each module has one reason to change. The plugin manager, for example, is split into package reading, manifest validation, installation, permission storage, registry, lifecycle and storage (§7).
- **Open/closed.** Components are defined once in a registry (§10.4). Adding one is additive and changes no existing code path.
- **Liskov.** Every port has a fake that passes the same contract test suite as the real implementation.
- **Interface segregation.** Hosts implement small ports (§6), not one large trait. Services receive only the ports they use.
- **Dependency inversion.** The core depends on ports, never on QuickJS, `reqwest`, the filesystem, the clock or AppKit directly. Concrete adapters are wired at the edge (composition root).

Ports in the core:

| Port                       | Real adapter                                                                          | Fake for tests                                |
| -------------------------- | ------------------------------------------------------------------------------------- | --------------------------------------------- |
| `Clock` (monotonic + wall) | system clock; monotonic counts sleep                                                  | virtual clock                                 |
| `Scheduler`                | deadlines on the monotonic clock; the actor wakes for them; overdue ones fire on wake | virtual scheduler driven by the virtual clock |
| `ScriptEngine`             | QuickJS (`rquickjs`)                                                                  | scripted fake engine                          |
| `HttpClient` + `Resolver`  | `reqwest` + filtering resolver                                                        | in-memory responses                           |
| `Decoder` (images)         | a thread per image                                                                    | inline decoder                                |
| `KvStore`                  | files, atomic writes                                                                  | in-memory map                                 |
| `PackageArchive`           | zip reader                                                                            | in-memory archive                             |
| `SettingsRepo`             | JSON file                                                                             | in-memory                                     |
| `IdGenerator`              | counter / random                                                                      | deterministic sequence                        |
| `Logger`                   | `tracing`; the rotating log file (`FileLogger`, §14.1)                                | capturing logger                              |
| Host ports (§6)            | macOS host, simulator                                                                 | recording fakes                               |

### 3.3 Humble native layer

Code that cannot be unit tested (AppKit windows, SwiftUI view bodies, event monitors) is kept as thin as possible. All decisions (geometry, hit testing, coordinate conversion, focus, click-through, input routing, tree-to-view-model mapping) live in a pure Swift package, `NotchoHostKit`, with no AppKit import, covered 100 %. The adapters that remain are on the exclusion allowlist and covered by snapshot tests and the manual QA checklist.

### 3.4 Work tracking

The task list lives in **OpenBoard**, project `notchofw` (key `NOT`), and only there. `todo.md` holds the rules and the commands; it does not list tasks.

- **Status changes** (claim, done, notes) are made in OpenBoard with the `openboard` command or the app. Nobody edits a task list in the repository.
- **New work** found during a ticket becomes a new OpenBoard task, placed and linked in order. It is never a TODO comment in code.
- **Design changes** update this spec, and an ADR when significant, in the same commit as the code.

### 3.5 Ticket completion check (mandatory before moving on)

When a ticket's code is written, and before it is marked Done:

1. **Tests complete.** Every edge case in the ticket's notes has a test, and so does every edge case found while working. The new edge cases are added to the notes.
2. **Tests green.** `bun run test` passes.
3. **Coverage.** `bun run coverage` reports 100 % line and branch coverage, with exclusions only through the allowlist.
4. **Checks.** `bun run check` passes, and `bun run mutation` scores at least 90 % on logic code.
5. **Gap re-analysis.** Re-read the ticket, the spec sections it touches, and the diff. Look for:
   - Behaviour without a test.
   - Missing edge cases.
   - SOLID violations.
   - Spec drift.
   - Work this ticket's change makes necessary in later tickets.

   Fix gaps inside the ticket's scope now. Record the rest as new OpenBoard tasks. Append a short "Gap review" summary to the ticket's notes.
6. Only then is the ticket marked Done, with its commit id, and the next ticket started.

### 3.6 Decisions are recorded

Significant decisions are written as short ADRs in `docs/adr/`. Spikes (§24) end in an ADR.

---

## 4. Technology stack

| Layer                             | Technology                                                                                             |
| --------------------------------- | ------------------------------------------------------------------------------------------------------ |
| Core runtime                      | Rust stable (pinned in `rust-toolchain.toml`); nightly only for the branch-coverage job                |
| Plugin sandbox                    | QuickJS-NG via `rquickjs` 0.15, one runtime per plugin, one thread per plugin                          |
| macOS host                        | Swift 6, SwiftUI (rendering), AppKit (panel, app shell)                                                |
| Core ↔ macOS host                 | UniFFI 0.33 Swift bindings over a static library in a universal XCFramework, in process                |
| Core ↔ simulator and test harness | JSON over WebSocket (simulator) or stdio (tests), protocol v1                                          |
| Shared types                      | Rust is the source of truth; TypeScript via `ts-rs`; JSON Schema via `schemars`                        |
| SDK, CLI front end, simulator UI  | TypeScript; Bun for package management and bundling                                                    |
| TS test runner                    | Vitest with V8 coverage (line + branch); Node LTS for running it                                       |
| Rust tests and coverage           | `cargo test`, `cargo-llvm-cov` (branch coverage on nightly), `proptest`, `cargo-mutants`, `cargo-fuzz` |
| TS mutation testing               | Stryker                                                                                                |
| Swift tests and coverage          | Swift Testing, `xccov`, `swift-snapshot-testing`                                                       |
| Simulator end-to-end              | Playwright                                                                                             |
| Lint and format                   | Biome (TS, incl. rules of hooks), `rustfmt` + `clippy -D warnings`, `swift-format`                     |
| CI                                | GitHub Actions on Linux, Windows and macOS runners                                                     |

Plugin authors need only Bun. Contributors to this repository need Bun, Node LTS, Rust and, for the Mac app, Xcode and XcodeGen.

---

## 5. System architecture

```text
              Plugin (TypeScript + JSX, @notcho/sdk bundled in)
                               │
   ┌──── Plugin sandbox thread (one per plugin) ─────────────────────────┐
   │  QuickJS · SDK runtime (JSX, hooks, stores) · handler table          │
   │  Bridge: host calls out, core events in (messages only)              │
   └────────────────────────────┬─────────────────────────────────────────┘
                                │ messages
   ┌──────────────── notcho-core (Rust, single actor) ─────────────────────┐
   │  Inbox → State machine · Presentation manager · Permission broker    │
   │          Plugin registry · Lifecycle · Services (storage, network,    │
   │          timers, clipboard, openUrl) · Settings                       │
   │  Outbox → host ports, sandbox messages                                │
   └────────────────────────────┬─────────────────────────────────────────┘
                                │ host ports (§6), all async / fire-and-forget
          ┌─────────────────────┼──────────────────────┬──────────────────┐
          ▼                     ▼                      ▼                  ▼
   macOS host (1.0)      Simulator (1.0)       Test host (1.0)     Win/Linux hosts
   NotchoHostKit +        web renderer over     stdio, used by      (1.1 / 1.2)
   SwiftUI/AppKit        WebSocket             @notcho/test
```

### 5.1 Concurrency model

1. **The core is an actor.** It owns all state and processes one message at a time from its inbox. Every public `Core` call only enqueues and returns immediately. No locks are held across calls into hosts or sandboxes. The inbox is bounded: host events past its capacity are refused (`Rejected::Full`) rather than block, and a pointer move replaces a move for the same display that is the last host event queued, so moves never fill it. Plugins' events don't count against that capacity and are bounded per plugin instead (§13.2): a render merges into the same start's last queued render (its slots over the queued one's, §10.1) unless the merged frame would be over 256 KB (§10.2; the sandbox's measured lengths of the two frames decide without copying them, and only a pair over 256 KB together is measured merged); then it is queued on its own, and the start's queued renders drop the slots it sets and slots the core doesn't know (a render left with none is dropped), so each start queues at most one copy of each slot; past 16 queued throws from one start more are dropped; loads, call answers, fetch exchanges, interrupts, crashes and host calls (which the sandbox caps at 256 waiting and 16 MB of arguments) are never dropped, so the lifecycle's waits and fetch slots can't leak. The actor thread waits for the next message or the next timer deadline, whichever comes first; it doesn't use tokio timers ([ADR 0004](docs/adr/0004-timers-across-sleep-and-app-nap.md)). The OS may end a wait late by a share of its length (macOS coalesces a latency tier 2 process's timers by up to half the wait), so the actor waits two thirds of the time left and waits again, and waits out only the last millisecond whole: a deadline, such as a frame's slot of the 60 a second (§10.2), is met within half a millisecond. Windows ends waits on the system timer tick (15.6 ms unless the process asks for finer), so while the next deadline is under 100 ms away the actor holds a 1 ms timer resolution (`timeBeginPeriod`, per process since Windows 10 2004) and gives it back after, so an idle core costs no power (`notcho-core/src/resolution.rs`; [ADR 0004](docs/adr/0004-timers-across-sleep-and-app-nap.md)). Shutdown stops new messages, handles the queued ones, then stops.
   A host's own commands (an install, an uninstall, enabling or disabling a plugin, a permission grant, a setting, a dev side-load, reload or unload) run on the logic through `Core::run`, queued in turn with the events;
   they are few, so a full inbox never refuses one, and one queued behind a crash runs on the rebuilt logic. A permission prompt answered after a crash finds no install waiting on the rebuilt logic: nothing is installed, and the refusal is logged.
2. **Each plugin sandbox runs on its own thread**, with its own QuickJS runtime. A slow plugin can never delay the state machine or another plugin.
3. **Every host port call is fire-and-forget.** Answers (e.g. a permission decision) come back as messages into the core's inbox. The core never waits on the host, so the host's main thread can never deadlock with the core.
4. **Frames are sequenced.** Every state frame and render frame carries a monotonic sequence number. Hosts drop frames older than the last one applied in the same stream: state frames per display, render frames per plugin (`FrameGate` in `notcho-protocol`); one counter numbers all of them, from 1.
5. **Panics are contained.** A panic in a plugin thread is caught and treated as a plugin crash. A panic in the core actor is caught at the actor boundary, around each input (a host event, a timer, or building the logic) and its effects; only that input is lost. The host gets an error notice, every timer is cleared, and the core's logic is built again from persisted settings, exactly as at a fresh start, except that the frame sequence, the plugin start generations and the permission request ids carry on: the composition root owns these counters, so hosts' frame gates keep accepting frames, what the crashed core's sandboxes still post is ignored, and an answer to a prompt left open across the crash is refused rather than completing the rebuilt core's install; the composition root also dismisses every prompt the crashed core asked (a host ignores the dismissal of one already answered), so none stays open, and dismisses the last core's when the core stops (after the fourth crash below, or at shutdown), when no answer can reach it. The actor then hands the rebuilt logic the host's latest state events again (those the old logic took without a panic), since hosts send them only on a change: `appearanceChanged` first, then `displaysChanged`, then the latest lock (`screenLocked`/`screenUnlocked`), sleep (`willSleep`/`didWake`) and `focus`, then the latest `fullScreenChanged` of each display still connected, so the notches come back without the host's help; events queued meanwhile follow. A fourth crash within 60 s stops the core with a fatal notice instead. On the actor thread, the panic hook writes panics to the core log rather than stderr. No panic crosses the FFI boundary: exported `Core` methods only validate and enqueue, the actor wraps each message in `catch_unwind`, and the release profile keeps `panic = "unwind"` ([ADR 0006](docs/adr/0006-core-to-swift-over-uniffi.md)).

### 5.2 Responsibilities

**notcho-core** — all logic and all authoritative state: state machine (§8), presentation (§9), permissions (§13), plugin lifecycle, services. Produces state frames and render frames.

**Hosts** — only what the OS needs: the window, shape, level, transparency, click-through; displays; pointer, keyboard, focus, accessibility; drawing trees with native components; running animations with the spring the core specifies.

**Plugin sandbox** — runs plugin code with no ambient authority (§13.2).

**SDK** — `definePlugin`, components, hooks, stores, typed host APIs; never imports anything platform specific.

### 5.3 Rules

1. The core never imports OS APIs, QuickJS, HTTP or filesystem code directly; it uses ports.
2. Plugins never reach a host. Every call goes through the core.
3. Hosts never decide state. They report input and draw what the core says.
4. The simulator and the test harness use the real core and the real sandbox.

---

## 6. Host ports

Hosts implement small ports. Each call from the core is asynchronous and returns nothing; replies arrive as `HostEvent`s.

```rust
pub trait Presenter: Send + Sync {
    fn apply_state(&self, frame: StateFrame);      // seq, state, geometry, spring, appearance, visible plugins
    fn render(&self, frame: RenderFrame);          // seq, revision, trees by slot
    fn image(&self, plugin: String, src: String, image: Image); // an Image src's decoded RGBA; ignored by default
    fn forget_images(&self, plugin: String); // the core forgot the plugin's images; ignored by default
}
pub trait ClipboardPort: Send + Sync {
    fn read_text(&self, request_id: RequestId);    // reply: HostEvent::ClipboardText
    fn write_text(&self, text: String);
}
pub trait UrlOpener: Send + Sync { fn open(&self, url: Url); }
pub trait PermissionPrompter: Send + Sync {
    fn prompt(&self, request: PermissionRequest);  // reply: HostEvent::PermissionDecision or PermissionCancelled
    fn dismiss(&self, request_id: RequestId);      // the core cancelled it; ignored once answered
}
pub trait Notifier: Send + Sync {                  // install results, errors shown in host UI
    fn notify(&self, notice: HostNotice);
}
```

A `HostNotice` is `{ severity: Info | Warning | Error, plugin: Option<String>, message }`. The recording fake logs every call to every port in one ordered list; by default it never answers, so requests stay pending and timeouts can be tested.

The host pushes everything else into the core:

```rust
pub enum HostEvent {
    DisplaysChanged(Vec<DisplayInfo>),
    Pointer(PointerEvent),          // enter, exit, move-in-shape, click, click-outside
    Key(KeyEvent),                  // only while the panel is key
    Hotkey { display: DisplayId },  // the display the user is on (the pointer's)
    Focus(bool),
    UiEvent(UiEvent),               // handler fired (with tree revision)
    AppearanceChanged(Appearance),  // reduce motion, increase contrast, locale, layout direction
    System(SystemEvent),            // will-sleep, did-wake, screen-locked, unlocked, clock-changed, full-screen-changed(display, on)
    ClipboardText { request_id: RequestId, text: Option<String> },
    PermissionDecision(PermissionDecision), // { request_id, granted }: what was asked and not granted is denied
    PermissionCancelled { request_id: RequestId }, // the user declined the install
}
```

### 6.1 Geometry and coordinates

All geometry in the core and protocol is in **points**, in **display-local coordinates with the origin at the top-left and y pointing down**. Each host converts at its edge only (AppKit uses a bottom-left global origin). Geometry values are checked when they are built: coordinates are finite, sizes are not negative, and `Rect::contains` is half-open (the right and bottom edges are outside), so adjacent rects never share a point. The fields below are shown for shape; in code they are private behind validating constructors. `DisplayInfo`:

```rust
pub struct DisplayInfo {
    pub id: DisplayId,         // stable: CGDisplay UUID on macOS
    pub bounds: Rect,          // in a shared top-left global space, for multi-display layout
    pub scale: f64,
    pub notch: Option<Rect>,   // physical cutout, display-local
    pub menu_bar_height: f64,
    pub is_builtin: bool,
}
```

---

## 7. Core modules

| Module         | Responsibility                                                     |
| -------------- | ------------------------------------------------------------------ |
| `state`        | Pure state machine `(state, event, context) -> (state, effects)`   |
| `geometry`     | Frames for compact, peek and expanded from `DisplayInfo` and sizes |
| `presentation` | Active plugins, priority, slot ownership, pages, alerts            |
| `permissions`  | Grants, checks, user-gesture window, prompts                       |
| `package`      | Read and verify `.notchoplugin` archives                           |
| `manifest`     | Validate manifest schema v1                                        |
| `installer`    | Install, update, uninstall                                         |
| `registry`     | Installed and enabled plugins, crash state                         |
| `lifecycle`    | Start/stop sandboxes, restart with backoff                         |
| `services`     | Storage, network, timers, clipboard, openUrl on behalf of plugins  |
| `settings`     | User settings with schema version and migrations                   |
| `actor`        | Inbox, effect interpreter, wiring of the above (composition root)  |

---

## 8. Notch state machine

### 8.1 States

| Internal state | Public (`useNotchState`) | Meaning                                                                |
| -------------- | ------------------------ | ---------------------------------------------------------------------- |
| `Hidden`       | `"hidden"`               | Nothing shown.                                                         |
| `Idle`         | `"compact"`              | Compact notch, with owner's compact content if any.                    |
| `Peek`         | `"peek"`                 | Pointer over the notch; slight growth.                                 |
| `Expanding`    | `"expanded"`             | Animating to the expanded frame.                                       |
| `Expanded`     | `"expanded"`             | Expanded panel visible. `focused` flag set if keyboard focus is in it. |
| `Collapsing`   | `"compact"`              | Animating back to compact.                                             |

Every state also carries `openedBy: user | alert` when expanding or expanded.

### 8.2 Timing

- `hoverDelay` 150 ms, `collapseDelay` 400 ms, both configurable.
- Animations use springs (`response`, `dampingFraction`). The core computes each spring's settle time and schedules `AnimationSettled` itself. It needs no callback from the host. Hosts retarget springs from their current presentation value, so interruptions look continuous.
- Settle time (`settle_time`): when the spring, released at rest, last strays more than 0.1 % of its travel from the target, with ω = 2π / `response` and ζ = `dampingFraction`. It is an upper bound: the decay envelope e^(−ζωt) / √(1 − ζ²) for ζ < 1, the exact (1 + ωt)·e^(−ωt) for ζ = 1, and the slow mode for ζ > 1. The default spring settles in about 0.55 s. A reversal mid-animation restarts the settle timer with the full settle time. On settling, hosts get the end state with no animation.
- Reduce Motion: springs are replaced by a 150 ms cross-fade, which settles after those 150 ms.
- The state machine uses the **monotonic** clock. `Date.now()` in plugins and `DateText` use the **wall** clock. The sandbox's `Date` reads "now" (`Date.now()`, `new Date()`, `Date()`) from the engine's `Clock::wall`, not the OS, so a virtual clock moves it; a `Date` built from a value is untouched.
- The monotonic clock counts time asleep (`mach_continuous_time` on macOS). The actor's timed wait only wakes the core: deadlines are kept in monotonic time, and on did-wake every deadline that has passed fires once, in deadline order ([ADR 0004](docs/adr/0004-timers-across-sleep-and-app-nap.md)).

### 8.3 Transitions

| From                                   | Event                                                                                 | To                                               | Notes                                                                        |
| -------------------------------------- | ------------------------------------------------------------------------------------- | ------------------------------------------------ | ---------------------------------------------------------------------------- |
| `Idle`                                 | pointer enters notch shape                                                            | `Peek`                                           | Starts `hoverDelay` timer                                                    |
| `Peek`                                 | pointer exits                                                                         | `Idle`                                           | Cancels timer                                                                |
| `Peek`                                 | `hoverDelay` elapsed, or click                                                        | `Expanding` (user)                               | Only if at least one page exists (§9.2); else stays `Peek`                   |
| `Idle`, `Peek`, `Hidden`, `Collapsing` | hotkey                                                                                | `Expanding` (user, focused)                      | Works over full screen. Only if a page exists; else nothing                  |
| `Expanding`, `Expanded`                | hotkey                                                                                | `Collapsing`                                     | The hotkey toggles the panel                                                 |
| `Idle`, pointer away                   | alert granted (§9.4)                                                                  | `Expanding` (alert)                              | The pointer over the notch (`Peek`, or collapsed under it) beats an alert    |
| `Expanding`                            | `AnimationSettled`                                                                    | `Expanded`                                       |                                                                              |
| `Expanding`, `Expanded`                | collapse trigger (below)                                                              | `Collapsing`                                     |                                                                              |
| `Expanding`                            | pointer exits                                                                         | `Expanding`                                      | Collapse timer starts once `Expanded` if pointer still outside               |
| `Expanded`                             | pointer outside for `collapseDelay`, not focused                                      | `Collapsing`                                     |                                                                              |
| `Expanded`                             | `Esc` (focused only), click outside, focus lost, `notch.collapse()` by visible plugin | `Collapsing`                                     |                                                                              |
| `Expanded` (alert)                     | alert duration elapsed, pointer outside                                               | `Collapsing`                                     | Pointer inside converts it to a user-opened panel                            |
| `Expanded`                             | visible plugin crashes, unloads or is disabled                                        | `Expanded` on next page, or `Collapsing` if none |                                                                              |
| `Collapsing`                           | `AnimationSettled`                                                                    | `Idle`                                           |                                                                              |
| `Collapsing`                           | pointer enters                                                                        | `Expanding` (user)                               |                                                                              |
| any                                    | displays changed                                                                      | same state                                       | Geometry recomputed; if the notch display vanished, move to fallback display |
| any visible                            | will-sleep or screen-locked                                                           | `Idle` / `Hidden`                                | No animation                                                                 |
| `Hidden`                               | did-wake / unlocked                                                                   | `Idle`                                           | Pending timers re-evaluated against the clocks                               |
| visible on a display                   | a full-screen app shows on that display (setting on)                                  | `Hidden`                                         | Per display: notches on other displays stay                                  |
| `Hidden`                               | full screen ends                                                                      | `Idle`                                           |                                                                              |
| any                                    | shutdown                                                                              | `Hidden`                                         | Plugins get `onUnload` (1 s timeout)                                         |

Rules:

- Every transition is a pure function. Timers are effects. The machine is tested without a clock or display.
- In `notcho-core::state`, `transition(notch, event, context)` returns the next state and its effects: start a named timer (`Hover`, `Collapse`, `Settle`, `Alert`; starting a running one restarts it), cancel one, or present the new state with an `Animation`. `Machine` drives it: it arms the timers on the `Scheduler` port and feeds their expiry back as `Elapsed` events, so an event and a timer due at the same instant take effect in the order the actor handles them (a hover exit at exactly `hoverDelay` loses to a timer that already fired). Besides the `NotchState`, the machine remembers whether the pointer is inside the shape. The context carries the §8.2 timing, Reduce Motion, whether any page exists and the visible plugin. Any (state, event) pair not in the table above is a no-op.
- Collapse triggers in `Expanding` reverse the animation from its current value (host behaviour); the core simply changes target and timer.
- Plugins never set state. They make requests the core may refuse.
- Sleep, lock and full screen stop every timer and move with no animation. The machine remembers whether the screen is locked and whether its display is in full screen, and stays `Hidden` while either holds (full screen only with the setting on): unlocking during full screen, or full screen ending while locked, keeps it `Hidden`. A panel the hotkey opened over full screen collapses back to `Hidden`, and sleep sends it there too. The hotkey does nothing while the screen is locked. Clock and time-zone changes don't touch the machine: it runs on the monotonic clock.
- Each notch has its own machine (`Notches`, one per display that shows a notch, main display first). On a display change a notch whose display remains keeps its state; one whose display vanished moves to the fallback display with its state and timers, so an expanded panel stays expanded on the new frame; leftover notches are dropped with their timers; a new display gets an idle notch (hidden while locked). Every notch is then redrawn with no animation. A display left without a notch (gone, or no longer picked by the display setting) gets one last state frame before the others: `hidden`, with no animation and nothing visible, at its last frame and look; there is no other message for it, and a notch that comes back to it is drawn afresh. Pointer input goes to its display's notch; system events go to every notch, and each takes full screen only for its own display; any other input goes to the open panel, or else to the first notch. When a notch opens, every other open panel collapses.
- An alert's duration runs from the moment it is granted, so it includes the expand animation. When it ends, the pointer inside or keyboard focus turns the panel into a user-opened one; otherwise it collapses. The pointer leaving an alert panel starts no `collapseDelay`. If the alert's plugin crashes, unloads or is disabled, the alert panel collapses. If a user-opened panel's visible plugin goes the same way, the panel stays open, and the presentation manager shows the next page; with no page left (the context, built after the plugin went, has none) it collapses. A plugin that goes while not visible, the compact owner included, doesn't touch the machine.
- Esc only works while the panel is key (focused). A hover-opened panel does not take keyboard focus from the user's app; clicking inside it does.
- The `collapseDelay` timer runs only while an unfocused `Expanded` panel has the pointer outside: leaving starts it; re-entering, gaining focus and every collapse cancel it. A user-opened, unfocused panel that settles with the pointer already outside starts it then; an alert panel waits for its duration instead. `focused` is part of the state the core sends, so gaining focus presents the new state: with no animation when `Expanded`, and with the running animation when `Expanding` (the target is unchanged). Losing focus collapses a focused panel, and that collapse is its only frame. Focus events in any other state change nothing. `notch.collapse()` collapses only when the context names the caller as the visible plugin.

---

## 9. Presentation manager

### 9.1 Slots

| Slot              | Where              | Size                                                                                 |
| ----------------- | ------------------ | ------------------------------------------------------------------------------------ |
| `compactLeading`  | Left of the notch  | notch height × the plugin's `compactSize` width, capped by the user's `compactWidth` |
| `compactTrailing` | Right of the notch | same                                                                                 |
| `expanded`        | The expanded panel | the plugin's `expandedSize`                                                          |

**Sizes.** Plugins pick a preset or a custom size, for the compact slots and the expanded panel alike. Custom sizes are clamped to the range shown.

| Size       | `compactSize` (width of each slot) | `expandedSize` (width × height)               |
| ---------- | ---------------------------------- | --------------------------------------------- |
| `"small"`  | 48 pt                              | 360 × 100 pt                                  |
| `"medium"` | 80 pt (default)                    | 480 × 200 pt (default)                        |
| `"large"`  | 120 pt                             | 640 × 360 pt                                  |
| custom     | `{ width }`, 24–120 pt             | `{ width, height }`, 200 × 60 to 640 × 360 pt |

**Appearance.** Everything about the notch's look is customisable, and every field is optional: anything left out keeps the default below. The plugin that owns the notch sets it with `appearance` in its definition or `notch.setAppearance(partial)` at run time (animated). Users set their own defaults in Settings, which apply when the owner sets nothing. The order is plugin, then user, then built-in default. A plugin that calls `notch.setAppearance` while another plugin owns the notch keeps its partial, which applies when it becomes the owner, as its definition's `appearance` does. Each state frame carries the resolved appearance, every field filled and clamped, so the host draws and hit-tests exactly that. It also carries `visible: { compact, page }`, the plugins whose trees the notch shows (§9.5: the compact owner's compact slots at rest and at peek, the page's `expanded` slot from `expanding` to `collapsing`, each a plugin id or `null`), so hosts draw those trees and never infer them; a frame without it shows none.

| Field                                     | Default                                     | Notes                                                                                                                                                                                     |
| ----------------------------------------- | ------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cornerRadius.compact` `{ top, bottom }`  | `{ top: 8, bottom: 14 }` pt                 | Each 0–40 pt. `top` is the concave shoulder flaring out where the notch meets the screen edge; 0 for none.                                                                                |
| `cornerRadius.expanded` `{ top, bottom }` | `{ top: 14, bottom: 32 }` pt                | Each 0–60 pt, and at most half the panel height.                                                                                                                                          |
| `position`                                | `"center"`                                  | `"center"`, `"left"` or `"right"` along the top edge, plus `offset: { x }` in points. Only on displays without a notch: on a notched display the shape always sits on the physical notch. |
| `background`                              | black, opaque                               | Any colour (§10.6). Opaque black by default so the shape merges with the physical notch.                                                                                                  |
| `border`                                  | none                                        | `{ width, color }`, width 0–4 pt.                                                                                                                                                         |
| `shadow`                                  | none                                        | `{ radius, opacity }` for the expanded panel only. Radius 0–64 pt (a larger blur would stall the host's renderer), opacity 0–1.                                                           |
| `spring` `{ response, dampingFraction }`  | `{ response: 0.38, dampingFraction: 0.82 }` | The expand, collapse and resize animation (§8). Clamped to 0.1–1.0 s and 0.5–1.0. Reduce Motion replaces it with a fade.                                                                  |

Hit testing and click-through always follow the shape as drawn, radii and position included. The default shoulders (8 pt compact, 14 pt expanded) are a little wider than the fillet where the hardware notch meets the bezel, so the drawn shape blends into the screen edge instead of a hard step; the expanded panel, being larger, gets a proportionally larger flare, and both spring with the rest of the shape between compact and expanded (tuned by eye, T-1515).

The compact height is always the notch height (the island height on displays without a notch). `compactWidth` is a user setting (default 120 pt, min 24 pt) that caps every plugin's compact width.

**Frames.** `notcho-core::geometry` turns a `DisplayInfo` and the sizes into each state's frame, in global coordinates. Compact is the notch (or the island) with one compact slot on each side, or the notch alone when no plugin is active. `Peek` grows the compact shape by 4 pt to the left, the right and down. The expanded panel hangs from the top edge centred on the notch, at most as wide and tall as the display. The compact and peek shapes stay on the notch, so the screen edge cuts them; the panel moves inward to stay whole on screen. Every edge is rounded to the nearest device pixel, so fractional scales draw crisply. A custom compact width that isn't a number, or a `compactWidth` setting below 24 pt or not a number, counts as 24 pt.

On displays without a notch, the island is drawn at the top centre with the same slots. `position` places the compact shape (the island with its slots) at the centre, the left edge or the right edge, and `offset.x` moves it from there; a shape that would pass a screen edge stops at it, and one wider than the screen covers it whole. The panel then hangs centred on the island, moved inward as on a notched display. `geometry::appearance` merges the plugin's and the user's appearance field by field (each corner radius on its own) over the defaults and clamps them: corner radii, and the border width, take the nearest bound, the expanded radii also at most half the panel height (the defaults included); a number that isn't one takes the default. The spec sets no range for `shadow`: its radius is at least 0 and its opacity 0–1. When no plugin is active, nothing is drawn beside the notch and the menu bar underneath stays fully clickable.

**Menu bar trade-off.** Compact slots cover part of the menu bar while a plugin is active. Clicks on drawn compact content expand the notch; clicks elsewhere pass through. Because `compactWidth` caps every plugin, people with crowded menu bars can shrink the slots.

### 9.2 Pages

The expanded panel holds **pages**: one per enabled plugin that has an `expanded` component.

- Order: active plugins by priority, then inactive ones in the user's order (plugins the user hasn't ordered follow by category, as in §9.3). A page is named by its plugin, so when the order changes the visible page stays on screen and only its position moves.
- The panel opens on the compact owner's page, or the first page.
- The user switches pages with page dots, arrow keys (when focused) or a horizontal swipe. The macOS host sends a horizontal two-finger swipe in the open panel as the arrow key it stands for (`NotchoHostKit.PageSwipes`: fingers moving left are `right`, the next page; one page per swipe, once the fingers moved 40 pt sideways; a mostly vertical gesture, a wheel without phases and momentum stay with the content; the content sees every gesture's start and end and its moves until the page turns, so a scroll that turns out vertical reaches it whole; AppKit's phase flags and the scrolling-direction sign are mapped in `SwipePhase` and `PageSwipes.fingers`), so the core keeps the order and stops at the ends. Page dots need the page list in the state frame and a host event naming a page, which the protocol doesn't carry yet (NOT-306).
- With no pages, hover and click do nothing beyond `Peek`.

### 9.3 Ownership and priority

1. A plugin is **active** while it has called `notch.setActive(true)`, or always if its manifest has `presentation: "persistent"`.
2. The active plugin with the highest priority owns the compact slots. Ties go to the most recently activated.
3. Default priority comes from `category`. The user's order in Settings overrides it: the plugins it names come first, in its order (names of plugins that aren't installed are ignored), and the rest follow by category. Equal priority goes to the most recently activated, then to the plugin id, so the order is always total. Plugins cannot set a number.

```text
90  alert      (requires notch.alert permission)
50  media
40  progress
20  widget
10  ambient
```

4. `setActive` is rate limited to 10 changes per second per plugin; extra calls are coalesced. Only calls that change the state count. Over the limit, the latest call waits until the oldest change is a second old and then applies; earlier waiting calls are dropped, and a call back to the current state cancels the wait. Calls from a persistent or unloaded plugin change nothing.

### 9.4 Alerts

`notch.expand({ duration })` with the `notch.alert` permission asks to open the plugin's page without user action.

1. Duration in milliseconds, default 4,000, maximum 8,000. A duration left out, not positive or not a number takes the default; a longer one is cut to 8,000.
2. At most 1 alert per plugin per 30 s, counted from each accepted request; extra requests resolve `false` immediately, as do a second request while the plugin's alert is still queued and a request from a plugin without a page. Without the granted permission the promise rejects with `PermissionDeniedError`.
3. If the panel is closed (`Idle`): the alert is shown if the plugin's priority is ≥ the compact owner's, otherwise the promise resolves `false`. Priority is the §9.3 order without its tie-breaks: the user's order, then the category, so equals tie.
4. If the panel is open (by the user or by another alert), opening, collapsing or hidden (asleep, locked, full screen, or no notch: before the host lists its displays or with none): the alert is **queued** (one per plugin, TTL 60 s) and shown after the panel collapses. If the TTL expires, the promise resolves `false`, as it does when the plugin unloads or the user revokes `notch.alert` in Settings while it waits; an alert already showing when the grant is revoked finishes. Requests are weighed once per tick, after the tick's other events: of several waiting alerts the highest priority shows and the rest stay queued.
5. A user action always beats an alert. The core applies a tick's user events before it weighs alerts, and while the pointer is over the notch (`Peek`, or a panel that collapsed under it) alerts wait in the queue as if the panel were open, so a hover, click or hotkey in the same tick as an alert keeps the notch for the user. Hovering an alert panel turns it into a user-opened panel.
6. The returned promise resolves `true` when the alert becomes visible.
7. Each alert is announced to VoiceOver (§19).
8. Every decision carries its reason, for the simulator's arbitration panel (§16): a refused request or alert says why (not loaded, no page, under 30 s since the last, already queued, expired after 60 s, revoked while it waited, or below the compact owner, named), and each alert left queued says why it waits (the panel is open, opening, collapsing or hidden; the user's pointer is over the notch; or another alert, named, showed first). An alert whose plugin is gone is refused at the next weighing, even while the panel is open. For the compact slots, `Registry::ownership` says whether a plugin owns them, isn't active, or is outranked by the owner, named.

### 9.5 Visibility and lifecycle

- A slot's component is **mounted only while its slot is visible**. Effects in it start on mount and clean up on unmount. Long-running logic belongs in `onLoad` and stores.
- `onExpand` fires on the plugin whose page becomes visible; `onCollapse` when its page stops being visible.
- `Idle` and `Peek` show the compact owner's two compact slots; `Expanding`, `Expanded` and `Collapsing` show only the panel's page (it stays mounted while the panel collapses, so its content animates out); `Hidden` shows nothing, so sleep, lock and full screen unmount everything. When this changes, whatever stops being visible ends before anything new starts: `onCollapse` then unmount for the old page, unmount then mount for the compact slots, mount then `onExpand` for the new page. Switching pages therefore collapses the old page before it expands the new one, and collapsing an alert panel calls `onCollapse` on the alerting plugin, not the compact owner.
- Render frames go to the host at most 60 a second per plugin (`presentation::Frames`): frames within 1/60 s of the plugin's last one merge into one, the later revision and slots winning and slots the later frame left out kept, and go when the interval ends. Visibility is checked when a frame goes, not when it was rendered, so after an owner or page change mid-frame only the slots visible then are sent; a frame left with no slot is dropped and doesn't count against the rate. A slot that becomes visible is mounted and renders afresh, so nothing dropped is needed later.
- `presentation::Stage` puts this together for the core: each plugin's held frame goes on a timer at its due time, visible against the notch and page the state machine's driver last showed it. A `notch.*` call that passes the permission check (§13.1) reaches it from the lifecycle and is answered back through it: `setActive` resolves at once (a change the rate limit holds back applies when its window allows, on one timer per plugin that applies the latest), `expand` resolves when its alert is weighed (§9.4; a queued one is weighed again when its 60 s end), and `collapse` resolves and asks the state machine to collapse. A plugin that crashes, stops or is suspended takes its held frame and queued alert with it, unanswered since its sandbox is gone, and the state machine hears that it went; how recently its last frame went carries over to its restart, so a restart can't beat the 60 a second; an uninstall forgets it and the plugin's last alert time once the plugin has stopped (its `onUnload` may still render or alert), so a later install starts afresh. `setCompactSize`, `setExpandedSize` and `setAppearance` resolve at once and are kept per plugin until it goes (an argument that doesn't parse is a `TypeError`; a `setAppearance` partial merges over the earlier ones field by field, the later winning). A plugin is put on the stage when its bundle loads, before its `onLoad` can call `notch.*`, and again on each restart; its first frame with an `expanded` slot gives it a page, since the SDK's first frame carries every slot its definition has. `Stage::shape` gives each state's frame and resolved look: the compact owner's slot width and appearance over the user's, the visible page's panel size; `Stage::spring` the compact owner's spring, else the user's, which the machines animate with.
- `notcho-core::driver::Driver` is the core's logic (§5.1): it owns the notches (§8), the stage and the plugin manager (§12.3) and steps them together per input. Host events go to the machines or the lifecycle (UI events, clipboard answers, did-wake), permission decisions complete installs, plugin events and timers go to whoever armed them; what the stage asks (`collapse`, a plugin gone) reaches the machines, and after the input's other events the stage weighs its alerts. A panel that opens shows the opening page (an alert shows its own), the arrow keys turn it, and when its plugin goes it moves to the next page, or the one before, if the panel stays open. After each input the page and compact owner's changes become `mount`/`unmount` (with the slot) and `onExpand`/`onCollapse` calls, a new public state or display of the notch with the panel (else the first) becomes `onStateChange`/`onDisplayChange` for every running plugin and the load info of later starts, and every notch whose state, frame, look or visible plugins changed gets a state frame: with its machine's animation, or a spring (a cross-fade under Reduce Motion) for a resize or a new look; before them, each display that lost its notch gets a hidden one (§8.3). At start the driver enables the plugins an earlier build listed in settings, then launches every enabled one. An install it starts is cancelled (its prompt dismissed) when the prompt's deadline passes unanswered; the manager keeps one timer, for the earliest deadline. Side-loads, reloads, unloads (§13.4), uninstalls, enabling and disabling and grants reach it through `Driver::side_load`, `reload`, `unload`, `uninstall`, `enable`, `disable` and `grant`, which hosts call on the actor through `Core::run` (§5.1); a grant is stored, tells the stage whether the plugin may alert, at once (§9.4), and reaches a running plugin as `onPermissionsChange` (§13.1). A setting the user changes reaches it through `Driver::set`, which checks and saves it and redraws at once: a new priority order picks the compact owner again, a new display choice lays the notches out again, and the compact width, appearance and full-screen hiding are read where they are used.

---

## 10. UI model and components

### 10.1 Tree

```ts
type Node = {
  type: ComponentType;
  key?: string;
  props: Props; // typed per component
  handlers?: Record<string, HandlerId>; // only on interactive components
  children?: Node[];
};
type RenderFrame = { seq: number; plugin: string; revision: number; slots: Partial<Record<Slot, Node | null>> };
```

A plugin sends `{ revision, slots }`; the core stamps `seq` and `plugin`. Within a run (one load) each frame's `revision` must be above the last one's; the core refuses one that isn't, reported as any refused frame is (a rate-limited error notice), so a host can read a revision not above the last as a new run. A slot left out is unchanged, `null` empties it, and an unknown slot is dropped with a dev warning. Sequence numbers never wrap (a u64 at a billion frames a second lasts 584 years); they saturate at the top.

### 10.2 Validation

The core validates every tree before forwarding it:

| Rule                                                                     | On violation                                                               |
| ------------------------------------------------------------------------ | -------------------------------------------------------------------------- |
| Unknown component type or unknown prop (from a newer SDK)                | Dropped with a dev warning (forward compatibility)                         |
| Invalid value for a known prop (wrong type, out of range, NaN, Infinity) | Frame rejected; `plugin.error`; last good tree stays                       |
| > 2,000 nodes, depth > 32, string prop > 4 KB, frame > 256 KB            | Frame rejected                                                             |
| Handler on a non-interactive component                                   | Frame rejected                                                             |
| Duplicate sibling keys                                                   | Dev: frame rejected with the node path. Production: index used as fallback |
| Component not allowed in the slot (§10.5)                                | Frame rejected                                                             |
| > 60 frames per second                                                   | Coalesced to the latest                                                    |

Errors carry the node path (`expanded > Stack[0] > Button[2].label`) and prop name.

An unknown node field or an unknown handler name on an interactive component is also dropped with a dev warning. A handler id must be a non-blank string. Limits: the root is depth 1; string length counts UTF-8 bytes at any depth inside a prop; nodes dropped as unknown don't count. An unknown component at a slot's root empties the slot. A value this version doesn't know for a known prop (a new enum value, say) is an invalid value, so the frame is rejected: a newer SDK checks `ctx.supports()` before it sends one. `notcho-protocol::tree::validate` applies these rules to one slot's tree.

### 10.3 Events and handlers

- Handler IDs are monotonic per plugin and **never reused** within a session, including across hot reloads.
- A `UiEvent` is `{ revision, handler, value }`. The value's type is fixed by the handler: `Button.onPress` and `Pressable.onPress` none, `Toggle.onChange` true or false, `Slider` a number, `TextField` text. An event with the wrong type or no revision is rejected.
- Each `UiEvent` carries the tree revision it came from. The SDK keeps released handlers alive for two further revisions, then drops them. Events for unknown handlers are ignored (debug log).
- Handlers run with a **user-gesture window** of 1 s, which unlocks gesture-gated APIs (§13.1).

### 10.4 Component registry

Components are defined once in `notcho-protocol` as a Rust enum of typed props. From that one definition:

- TypeScript prop types are generated (`ts-rs`).
- A JSON Schema is generated (`schemars`) for validation tooling.
- Swift gets typed props through UniFFI; no hand-written decoders.
- Each renderer (SwiftUI, web) has one entry per component in its registry.

Adding a component means adding one enum variant and one renderer entry per host.

The generated files are committed under `crates/notcho-protocol/generated/`: `ts/protocol.ts` (every wire, tree, component and manifest type, in one file), `schema/{manifest,node}.schema.json` and `icons.json` (each icon's SF Symbol and Lucide name, §10.5). The npm packages must work on their own, outside the repository, so each that imports generated files carries a copy of them under its `src/generated/` (`@notcho/sdk`, `@notcho/test` and `create-notcho-app`: `protocol.ts`; `@notcho/cli`: it and `manifest.schema.json`), and imports that copy. A field that may be left out is optional in TypeScript (`key?: string`), not `T | null`; `null` appears only where it is a value (`notch: Rect | null`, an emptied slot). `bun run format` regenerates them, copies included, and `bun run check` fails when they no longer match the Rust types or a package's copy is missing, differs or is no longer generated. They are excluded from coverage and lint, but the TypeScript is typechecked.

### 10.5 Components (1.0)

| Component      | Key props                                                                                                                                          | Slots    |
| -------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- | -------- |
| `Stack`        | `direction`, `spacing`, `align`, `justify`, box style                                                                                              | all      |
| `Overlay`      | `align`, box style                                                                                                                                 | all      |
| `Spacer`       | `minLength`                                                                                                                                        | all      |
| `Divider`      |                                                                                                                                                    | expanded |
| `Text`         | `value` or `format`, `style`, `color`, `lines`, `weight`, `tabularDigits`                                                                          | all      |
| `DateText`     | `date?` (epoch ms within ±8.64e15), `style` (`clock`, `time`, `timer`, `relative`), `countsDown?`, `textStyle`, `weight`, `color`, `tabularDigits` | all      |
| `Icon`         | `name`, `size`, `color`                                                                                                                            | all      |
| `Image`        | `src`, `width`, `height`, `fit`, `radius`                                                                                                          | all      |
| `Button`       | `label?`, `icon?`, `variant`, `color`, `onPress`                                                                                                   | expanded |
| `Toggle`       | `value`, `label`, `onChange`                                                                                                                       | expanded |
| `Slider`       | `value`, `min`, `max`, `step`, `color`, `onChange`, `onCommit`                                                                                     | expanded |
| `ProgressBar`  | `value` (0–1, or `null` for indeterminate), `color`                                                                                                | all      |
| `ProgressRing` | `value`, `size`, `lineWidth`, `color`                                                                                                              | all      |
| `TextField`    | `value`, `placeholder`, `onChange`, `onSubmit`                                                                                                     | expanded |
| `List`         | children                                                                                                                                           | expanded |
| `Pressable`    | children, `disabled`, `onPress`                                                                                                                    | expanded |

Prop values (defaults in bold; every prop is optional unless listed as required in the table above):

- `Stack`: `direction` `row` | **`column`**; `spacing` ≥ 0, **0**; `align` **`start`** | `center` | `end` | `stretch`; `justify` **`start`** | `center` | `end` | `between`.
- Box style, on `Stack` and `Overlay`: `background` a colour (none when absent); `radius` ≥ 0, **0**; `borderColor` a colour; `borderWidth` ≥ 0. A width alone draws in the default border colour, `tertiary`; a colour alone draws 1 pt wide; a width of 0 draws none. The box is the padding box: the background fills it, the border is drawn inside it, and neither moves layout. A radius above half the shorter side draws a capsule, and a radius above 0 clips the children to the corners. An older core drops these props as unknown (§10.2), so the plugin draws there unstyled with the same layout.
- `Overlay.align`: `topStart` | `top` | `topEnd` | `start` | **`center`** | `end` | `bottomStart` | `bottom` | `bottomEnd`. Start and end follow the layout direction.
- `Text` needs a `value` or a `format`, not both. `format` is one of `{ number: { value, style?, currency?, minimumFractionDigits?, maximumFractionDigits?, notation? } }`, `{ date: { value, dateStyle?, timeStyle? } }` or `{ relative: { value, unit } }`: number `style` **`decimal`** | `percent` | `currency` (which needs `currency`, a three-letter ISO 4217 code, allowed only with it); fraction digits whole numbers 0–20 with the minimum at most the maximum; `notation` **`standard`** | `compact`; a date's `value` epoch ms within ±8.64e15 and its styles `full` | `long` | `medium` | `short` (the date at `medium` when neither is given); a relative `value` at most 1e12 either way (so a host can count it in an integer) and its `unit` `second` | `minute` | `hour` | `day` | `week` | `month` | `year`.
- `Text`: `style` `largeTitle` | `title` | `headline` | **`body`** | `callout` | `subheadline` | `footnote` | `caption`; `weight` **`regular`** | `medium` | `semibold` | `bold`; `lines` a whole number ≥ 1 (no limit when absent); `tabularDigits` **`false`** | `true`, digits of one width. `DateText` takes the same text props, its style as `textStyle` (since `style` says what it shows), with `tabularDigits` **`true`**, so a ticking time doesn't jitter.
- `Icon.size`: > 0, **16**. `ProgressRing`: `size` > 0, **20**; `lineWidth` > 0, **3**; `value` like `ProgressBar.value`.
- `Image`: `width` and `height` > 0 (intrinsic size when absent); `fit` **`contain`** | `cover`; `radius` ≥ 0, **0**.
- `Button.variant`: `primary` | **`secondary`** | `plain` | `destructive`. A button needs a `label`, an `icon` or both. `Button.color` tints it, a colour like any other: a primary button's fill, another variant's label (the variant's own colour, the system accent for `primary`, when absent). `Slider.color` tints its track (the system accent when absent). A tint's contrast against the label or the black notch is the plugin's to keep; only the colour itself is validated.
- `Slider`: `min` < `max`; `step` > 0 (continuous when absent); `value` within `min`…`max`.
- Colour names: `primary`, `secondary`, `tertiary`, `accent`, `red`, `orange`, `yellow`, `green`, `mint`, `teal`, `cyan`, `blue`, `indigo`, `purple`, `pink`, `brown`, `gray`, `white`, `black`.
- Handlers are not props: they go in the node's `handlers` map (§10.1) as non-blank ids that the JSX runtime puts in place of functions. `Button` and `Pressable` take `onPress`; `Toggle` `onChange`; `Slider` `onChange` and `onCommit`; `TextField` `onChange` and `onSubmit`. Other components take none.
- An unknown value for a known prop is an error. Unknown components and props are dropped with a dev warning (§10.2).
- Only `Stack`, `Overlay`, `List` and `Pressable` take children. Children on any other component reject the frame; an empty `children` list is allowed.

Rules for specific components:

- **`DateText`** is redrawn by the host, with no plugin renders. `clock` shows the current time (no `date` needed). `time` shows `date`'s time of day. `timer` counts to or from `date` and stops at zero when `countsDown` is true. `relative` shows "in 5 min" or "3 min ago". Formatting follows the system locale. Display updates are aligned to wall-clock second boundaries.
- **Formatted `Text`** is formatted by the host in the system locale (including right-to-left locales) when it draws the node, so renders stay synchronous, the sandbox needs no `Intl`, and the plugin never sees the text. `relative` is `value` units from now ("3 days ago" for `-3` days) and, unlike `DateText`, is not redrawn.
- **Controlled inputs** (`Slider`, `TextField`, `Toggle`). While the user interacts, the host owns the value. Prop updates are applied only if their revision is newer than the last local event. `Toggle` flips immediately and reconciles. `Slider.onChange` is throttled to 30/s on the trailing edge. `onCommit` always fires at the end of a drag. `TextField` sends no `onChange` during IME composition.
- **`Image.src`** is either a relative path inside the package (no `..`, no absolute paths) or an `https:` URL allowed by `network`. Remote images are fetched by the core's network service, never by the renderer. PNG, JPEG, GIF (first frame) and WebP only; no SVG. Decoded size is capped at 4096 × 4096 px. The core recognises the format by the bytes, ignoring `Content-Type`, and refuses a side over 4096 px from the header, before decoding ([ADR 0011](docs/adr/0011-remote-images-decoded-in-the-core.md)); decoding runs off the core's actor thread, through the `Decoder` port, on a pool of 2 worker threads every plugin shares, so a large image never stalls input or frames and at most 2 images are decoded at once; the renderer gets decoded RGBA pixels, never the file. An image fetch is the plugin's own `fetch` (§13.3): same permission, hosts and limits, and one of its 4 slots. At most 8 of a plugin's images are fetched at once; the rest wait in the images' own queue and start as those finish (each frame replaces the queue with the images it shows), so a gallery takes at most 4 of the 64 waiting places the plugin's own fetches use. A decoded image larger than the widest panel can show it (640 pt at 2×, 1280 px) is scaled down to 1280 px on its longer side, keeping its aspect ratio. 1280 px stays even for 3× displays (NOT-291): every Mac display is at most 2×, and at 1920 px a square image is 1920 × 1920 × 4 B = 14.1 MiB, so the 24 MiB cache (and the host's store, which keeps the same budget) would hold one full-size image instead of three (1280 × 1280 × 4 B = 6.25 MiB); the cost is a full-width image drawn 1.5× up on a 3× Windows or Linux display. Raising it would mean raising the budget within §20's 60 MB too. Decoded images are cached per plugin and URL, least recently used evicted first, within 24 MiB of pixels (§20); a failed image isn't cached, and unloading the plugin forgets its images and drops their decodes still running, so an update never shows the old version's pixels. Each frame a plugin renders has its `Image` sources loaded by the lifecycle (one load per plugin and source, however many nodes use it): a remote one is fetched, a package one is read from the installed plugin's files through the `PluginFiles` port on the decoder's thread (never fetched, so no `network` permission is needed), and only a path a package may hold under `assets/` (§12.1) is read; both are decoded and cached the same way. The decoded pixels reach hosts once, through `Presenter::image`; when the plugin stops, crashes, is suspended or reloads, hosts it handed any to are told to drop them through `Presenter::forget_images`, before the plugin's `Stopped`, and a failure (refused, an error status, a missing or unreadable asset, undecodable, too large) sends nothing and is logged as a warning, so the placeholder stays; that image is not loaded again (no retry each frame) until the plugin unloads or reloads. A side-loaded plugin's package images are the ones its side-load brought (§13.4), never an installed copy's.
- **Icons** come from a curated set of about 100 kebab-case names (`IconName::SYMBOLS` in `notcho-protocol`). Each maps to an SF Symbol on macOS and to Lucide (ISC licence) in the simulator; both hosts read the mapping from the generated `icons.json`. In TypeScript `IconName` is a union of the names, so an unknown icon fails to compile. `circle` and `circle-filled` draw dots and status marks (SF Symbols `circle` and `circle.fill`; Lucide has only the outline, which the simulator fills), so a plugin needn't fake a dot with a `ProgressRing`.
- **Colours**: semantic names map to system colours, or a hex value in `#RGB`, `#RRGGBB` or `#RRGGBBAA`. The names are `Color::NAMES` in `notcho-protocol`, generated for TypeScript as the union `ColorName` (a colour prop stays a `string`, since it may be hex). The notch is always black and always uses the dark appearance, whatever the system setting.
- **Compact slots** are at most the notch height tall; overflowing content is clipped.
- **`Pressable`** is an interactive container: its children, laid out as in a `Stack` with the defaults (a column, at the start), are its whole look, and the host adds only a highlight, an opacity of 0.8 while hovered and 0.6 while pressed (`Component.Pressable.highlight` on the Mac, the stylesheet in the simulator). A click anywhere in its box presses it, sending `onPress` with no value, so its handler gets the gesture window like a `Button`'s (§10.3). The innermost control takes a press: in a nested `Pressable` only the inner one fires, and a `Button`, `Toggle`, `Slider` or `TextField` inside keeps its own input. It is in the Tab order (§19) before what it holds, and Space or Return presses it while it has the focus itself. `disabled` is **`false`** | `true`; disabled, or with no `onPress`, it is drawn unchanged with no highlight, sends nothing, is left out of the Tab order and VoiceOver reads it as dimmed; dimming it is the plugin's (`opacity`). It takes no box style (a `Stack` inside carries it). A core older than it drops it with its children, with a warning (§10.2), so a plugin checks `ctx.supports("component.Pressable")` and falls back to a `Button` (§21); the core lists each such addition in `notcho-protocol::bridge::FEATURES`, which every host's load info reports.

Every interactive component (`Button`, `Toggle`, `Slider`, `TextField`, `Pressable`) takes `accessibilityLabel`. Every component takes `accessibilityHidden` and `opacity` (0–1, **1**), which fades it and everything inside it, and `accessibilityRole`, `accessibilityState` and `accessibilityValue` (§19): `accessibilityRole` `button` | `checkbox` | `radio` | `tab` | `link` | `header` | `image` | `progressbar` | `adjustable` | `alert` (any other value rejects the frame); `accessibilityState` `{ selected?, checked?, disabled? }`, booleans; `accessibilityValue` a string, at most 4 KB like every string prop (§10.2).

### 10.6 Layout

- `Stack` with `direction` (`row` | `column`), `spacing`, `align` (`start` | `center` | `end` | `stretch`), `justify` (`start` | `center` | `end` | `between`).
- `padding`, `width`, `height`, `minWidth`, `maxWidth`, `grow` on every component: numbers ≥ 0, all optional, and `minWidth` at most `maxWidth`. `grow` is the component's share of its `Stack`'s free space; elsewhere it has no effect. `Image` keeps its own rule that `width` and `height` are above 0.
- `Spacer` fills free space. `Overlay` stacks children.
- Units are points. No absolute positioning.
- `row` follows the system layout direction (mirrored in right-to-left locales) in both renderers.

---

## 11. Public SDK — `@notcho/sdk`

### 11.1 Example

```tsx
/** @jsxImportSource @notcho/sdk */
import { definePlugin, store, useStore, notch, Stack, Spacer, Text, DateText, Icon, Button, ProgressRing } from "@notcho/sdk";

const endsAt = store<number | null>(null, { key: "endsAt" });

function Leading() {
  return <Icon name="timer" color="orange" />;
}

function Trailing() {
  const end = useStore(endsAt);
  return end ? <DateText date={end} style="timer" countsDown /> : null;
}

function Expanded() {
  const end = useStore(endsAt);
  return (
    <Stack direction="row" spacing={16} align="center" padding={16}>
      <ProgressRing value={0.4} size={48} color="orange" />
      <Stack spacing={4}>
        <Text style="headline" value="Focus" />
        {end && <DateText date={end} style="timer" countsDown />}
      </Stack>
      <Spacer />
      <Button
        icon={end ? "stop" : "play"}
        accessibilityLabel={end ? "Stop" : "Start"}
        onPress={() => {
          endsAt.set(end ? null : Date.now() + 25 * 60_000);
          notch.setActive(!end);
        }}
      />
    </Stack>
  );
}

export default definePlugin({
  compact: { leading: Leading, trailing: Trailing },
  expanded: Expanded,
  compactSize: "small",
  expandedSize: { width: 360, height: 96 }, // or "small" | "medium" | "large"
});
```

Identity, version and permissions live in the manifest (§12).

### 11.2 Plugin definition

```ts
interface PluginDefinition {
  compact?: { leading?: Component; trailing?: Component };
  expanded?: Component;
  compactSize?: "small" | "medium" | "large" | { width: number }; // default "medium" (§9.1)
  appearance?: Partial<NotchAppearance>; // radii, position, background, border, shadow, spring (§9.1)
  expandedSize?: "small" | "medium" | "large" | { width: number; height: number }; // default "medium"

  onLoad?(ctx: PluginContext): void | Promise<void>; // 5 s timeout
  onUnload?(): void | Promise<void>; // 1 s timeout
  onExpand?(): void;
  onCollapse?(): void;
}

interface PluginContext {
  plugin: { id: string; version: string };
  sdkVersion: string;
  hostVersion: string;
  platform: "macos" | "windows" | "linux" | "simulator" | "test" | (string & {}); // may grow (§21)
  supports(feature: string): boolean; // feature detection; do not compare versions
}
```

`definePlugin` returns the bundle's default export, which the host drives through the bridge (T-606):

- `onLoad(host)` takes the core's `LoadInfo` (`notcho-protocol::bridge`, with `NotchAppearance`, `HostCall` and `HostReply`) plus what the bridge adds. It gives persisted stores the host's storage, gives the core the definition's `compactSize`, `expandedSize` and `appearance` as `notch.setCompactSize`, `setExpandedSize` and `setAppearance` calls (those it sets; an invalid size fails the load, a refusal is ignored), so the plugin's own `notch.set*` calls merge over them (§9.1), runs the definition's `onLoad` (rejecting if it throws or takes over 5 s), then sends the first frame with every slot. `host` carries the context's `plugin`, `hostVersion` and `platform`, the `features` that `supports` reports, the load's `generation` (§11.8), the `storage` snapshot (§11.5), the `granted` permissions (those the manifest declares that the user granted, in the manifest's order), the notch `state` and the plugin's `display` that `usePermissions`, `useNotchState` and `useDisplay` start from, `render(frame)`, which takes the plugin's `{ revision, slots }` (§10.1), and `call(api, args)` (§11.3).
- `onUnload()` unmounts every slot still mounted (running effect cleanups), then runs the definition's `onUnload`, rejecting if it throws or takes over 1 s. A render asked for before it is not sent.
- `mount(slot)` and `unmount(slot)` follow the slot's visibility (§9.5; the slot by its wire name, e.g. `"expanded"`). `unmount` runs the slot's effect cleanups, sends nothing for it after, and lets its handlers expire (§10.3). `mount` mounts the slot afresh if it isn't mounted, then sends its tree in the next frame even if it is, since the core drops a hidden slot's tree. A slot the definition lacks, and a `mount` before `onLoad` finished (which mounts every slot itself), do nothing.
- `onExpand()` and `onCollapse()` call the definition's hooks; `onStateChange(state)`, `onDisplayChange(display)` and `onPermissionsChange(granted)` are how the core reports a new public state, display or grants (§13.1), re-rendering what uses `useNotchState`, `useDisplay` or `usePermissions`; `dispatch(event)` runs a `UiEvent`'s handler and returns false for an unknown or dropped id (§10.3).

A definition with no slots is valid but warned about. Calling `definePlugin` twice is an error: a bundle defines one plugin.

### 11.3 Host APIs

All durations are in milliseconds. All dates are epoch milliseconds.

| API                                                                            | Permission        | Notes                                                        |
| ------------------------------------------------------------------------------ | ----------------- | ------------------------------------------------------------ |
| `notch.setActive(active)`                                                      | —                 | §9.3                                                         |
| `notch.expand({ duration? })` → `Promise<boolean>`                             | `notch.alert`     | §9.4                                                         |
| `notch.collapse()`                                                             | —                 | Only if this plugin's page is visible                        |
| `notch.setExpandedSize(size)`                                                  | —                 | A preset or `{ width, height }`; animated; clamped (§9.1)    |
| `notch.setCompactSize(size)`                                                   | —                 | A preset or `{ width }`; animated; clamped (§9.1)            |
| `notch.setAppearance(partial)`                                                 | —                 | Merged over the current appearance; animated; clamped (§9.1) |
| `useNotchState()`                                                              | —                 | `"hidden" \| "compact" \| "peek" \| "expanded"`              |
| `useDisplay()`                                                                 | —                 | Size, scale, `hasNotch`                                      |
| `usePermissions()`                                                             | —                 | What it declares and was granted; follows Settings (§13.1)   |
| `storage.get(key)` (sync), `set`, `delete`, `keys`                             | `storage`         | §11.5                                                        |
| `fetch(input, init)`                                                           | `network`         | §13.3                                                        |
| `clipboard.readText()`                                                         | `clipboard.read`  | User gesture required                                        |
| `clipboard.writeText(text)`                                                    | `clipboard.write` | User gesture required                                        |
| `openUrl(url)`                                                                 | `openUrl`         | User gesture required; `https:` and `mailto:` only           |
| `setTimeout`, `setInterval`, `clearTimeout`, `clearInterval`, `queueMicrotask` | —                 | 0 ms allowed (next task); max 100 live timers per plugin     |
| `console.*`                                                                    | —                 | Dev console and host log                                     |

Host calls are `{ id, api, args }`; the API names and the permission each needs are `HostApi` in `notcho-protocol::bridge`, generated for TypeScript as `HostApi` and the `HostApiPermissions` table: `notch.setActive`, `notch.expand`, `notch.collapse`, `notch.setExpandedSize`, `notch.setCompactSize`, `notch.setAppearance`, `storage.set`, `storage.delete`, `fetch`, `fetch.abort`, `clipboard.readText`, `clipboard.writeText`, `openUrl`. Storage reads come from the snapshot, so they are not calls. The core replies `{ id, outcome }`, where `outcome` is `{ type: "ok", value }` or `{ type: "error", value: { name, message } }`, `name` being one of the errors below or `TypeError` for an invalid call. Each API's `args`: `notch.setActive` a boolean; `notch.expand` `ExpandOptions` (`{ duration? }`); `notch.collapse` and `clipboard.readText` `null`; `notch.setExpandedSize` an `ExpandedSize` and `notch.setCompactSize` a `CompactSize` (a preset, or `{ width, height }` / `{ width }`); `notch.setAppearance` a `NotchAppearance`; `storage.set` a `StorageEntry` (`{ key, value }`); `storage.delete` the key; `clipboard.writeText` the text; `openUrl` the URL; `fetch` a `FetchArgs` (`{ method, url, headers, body }`, headers as `[name, value]` pairs of byte strings, the body as base64), resolving a `FetchReply` (`{ url, redirected, status, headers, body }`, alike), only once the exchange finishes; `fetch.abort` the id of a `fetch` call, which it stops, answering nothing for it (§13.3). The sandbox's `fetch` global makes these calls; plugins don't. `notch.expand` resolves `true` only when the core answers `true`; `clipboard.readText` resolves `""` when the clipboard has no text, or when the host hasn't answered within 5 s; the others resolve nothing. `openUrl` takes an `https:` URL, or a `mailto:` one whose only header fields are `subject` (without a line break) and `body`, so a plugin can't add recipients or headers; any other URL is a `TypeError`, and nothing opens.

The SDK checks what it can before sending: arguments JSON would silently change (`NaN`, infinities, functions, symbols, `undefined` at the top) and sizes that are neither a preset nor numbers throw a `TypeError` and send nothing. Ranges are clamped by the core, not refused. An error the core names becomes an instance of the SDK's class of that name (exported from `@notcho/sdk`); one it doesn't know passes through as it came.

Errors:

- `PermissionNotDeclaredError` is thrown **synchronously** when the manifest does not list the permission ("add `storage` to permissions in notcho.json").
- `PermissionDeniedError`: the promise rejects (or a sync call throws) when the user denied the permission.
- `GestureRequiredError`: a gesture-gated API was called outside a handler's gesture window.
- `NetworkBlockedError`: names the host and says how to allow it.

### 11.4 State

- Hooks: `useState`, `useReducer` (with an optional `init`), `useEffect` (with cleanup), `useRef`, `useMemo`, `useCallback`, `useContext`. Same rules as React; the Biome rules-of-hooks lint is on in templates.
- Stores: `store(initial, { key? })` with `.get()`, `.set(value | fn)`, `.subscribe()`, and `useStore(s)`. A `key` lets hot reload keep the value; two stores with the same key are an error. Setting the same value (`Object.is`) notifies no one; a set notifies everyone subscribed when it began, once, even if one unsubscribes another meanwhile.
- `persistedStore(key, initial)` saves to `storage` (requires `storage`). It starts from the stored value, else `initial`, read on first use, so it can be created at the top of a module; using it before the plugin loads is an error. Each set is written through first: a value storage rejects (not JSON-serialisable, over quota, permission missing) throws and leaves the store unchanged.

### 11.5 Storage semantics

- Before `onLoad`, the plugin's whole store snapshot (≤ 5 MB) is loaded into the sandbox, as the load info's `storage` (`{ values, quotaBytes }`, or `null` when the manifest doesn't declare `storage`, so every storage use throws `PermissionNotDeclaredError`). Reads are synchronous.
- Writes update the snapshot immediately and are flushed to disk by the core, debounced, and always on unload. The flush comes 250 ms after the first unsaved write, plus 250 ms for each full 256 KB the store holds (a full store waits 5.25 s), and later writes join it, so a busy plugin still reaches the disk that often; a flush rewrites the whole store on the core's thread, so a big store flushes less often. A flush that fails is retried once; if that fails too, the plugin's log gets the error, memory keeps the values, and the next write or the unload tries again. A corrupt store is backed up and starts empty, with a warning in the plugin's log; one that can't be read (I/O, a newer schema) fails the load, so nothing is flushed over it.
- Values must be JSON-serialisable (no functions, cycles, `undefined` at top level, `BigInt`, NaN). Keys are 1–256 characters; another key throws a `TypeError` in the SDK, as the core replies.
- The quota is 5 MiB (5,242,880 bytes). Exceeding the quota throws `StorageQuotaError` and leaves the stored value unchanged. An entry counts the UTF-8 bytes of its key plus those of its value as JSON; the SDK checks this before sending the write, and the core enforces the same count (and the key length, in UTF-16 code units as JavaScript counts them), replying `TypeError` for a bad key or arguments.

### 11.6 Sandbox globals and types

The sandbox provides exactly: ES2023 built-ins, the SDK runtime, `console`, timers, `queueMicrotask`, `fetch`, `Headers`, `Request`, `Response`, `AbortController`, `AbortSignal`, `URL`, `URLSearchParams`, `TextEncoder`, `TextDecoder`, `atob`, `btoa`, `structuredClone`, `crypto.getRandomValues`, `crypto.randomUUID`.

Where the web throws a `DOMException` (`InvalidCharacterError`, `DataCloneError`, `QuotaExceededError`, `TypeMismatchError`, `AbortError`, `TimeoutError`), the sandbox throws an `Error` with that `name`, since `DOMException` isn't provided. `TextDecoder` decodes UTF-8 only (other labels throw a `RangeError`); `structuredClone` doesn't transfer (a non-empty `transfer` throws); `crypto` has only the two functions listed, and `getRandomValues` fills at most 65,536 bytes. `fetch`, `Request` and `Response` buffer bodies whole (no streams, `Blob` or `FormData`): a body is a string, an `ArrayBuffer`, a view of one or `URLSearchParams`, and reads once as `arrayBuffer()`, `text()` or `json()`. `fetch` always rejects rather than throws, `PermissionNotDeclaredError` included; a response keeps any status the network returned, though one built with `new Response` must be 200 to 599 (§13.3). `console` has `debug`, `log`, `info`, `warn` and `error` (§13.2).

Not available in 1.0: `Intl` (use `DateText`, or `Text` with a `format` built by the SDK's `format` helpers, which the host formats in the system locale (§10.5)), DOM, Node or Bun APIs, `eval`, `new Function`, dynamic `import`.

The SDK ships a `lib` declaration file, `@notcho/sdk/sandbox`, that matches these globals exactly; a test fails when it and the sandbox's allowed globals drift apart. A declaration file can't remove globals, and TypeScript's ES libs declare `Intl`, `eval` and the `Function` constructor, so `sandboxLib` (`@notcho/sdk/sandbox-lib`) builds the ES2023 library from the project's own TypeScript lib files without them (keeping `Intl`'s option types, which `toLocaleString` takes). Templates compile with `"noLib": true, "types": []` against that library plus `@notcho/sdk/sandbox`, so unavailable APIs, `Intl`, `eval` and `new Function` included, fail at compile time, not at runtime.

### 11.7 SDK ABI

The SDK runtime is bundled into each plugin. `notcho build` writes the SDK version and the bridge ABI version into the packaged manifest (`build.sdk`, `build.abi`). The ABI is defined once, as `BRIDGE_ABI` in `notcho-protocol::bridge`, generated for TypeScript; the SDK exports it as `ABI_VERSION`. The package is built (`bun run build` in `packages/sdk`, packed from its `dist/`) as minified ES modules with declarations, `sandbox.d.ts` and `sandbox-lib`, and needs nothing from the repo; the build fails when the runtime (the root and JSX entry points, without `sandbox-lib`, which runs only at build time) passes 30 KB (30,720 bytes) minified, since every plugin carries it. The host refuses to load a plugin whose ABI it does not support and explains why.

### 11.8 JSX and rendering

Plugins use the automatic JSX runtime (`jsxImportSource: "@notcho/sdk"`). JSX builds elements; rendering a slot turns them into its §10.1 tree:

- Built-in components (`Stack`, `Text`, …) are string tags typed through `JSX.IntrinsicElements`. Plugin components are functions and are expanded; fragments add no node.
- Each built-in component's JSX props are its generated wire props (§10.4) plus its children and handlers: only `Stack`, `Overlay` and `List` take children, `Text` takes a `value`, string children or a `format` (only one), and handlers are typed by their value (§10.3). A `Button` needs a `label` or an `icon`; an icon-only `Button` needs an `accessibilityLabel`. These are compile-time checks; the core still validates every tree (§10.2).
- `null`, `undefined` and booleans render nothing; nested arrays are flattened. Props that are `undefined` are left out.
- Function-valued props become the node's `handlers`, by id (§10.3).
- String children of `Text` become its `value`, joined. A number child of `Text` is an error with a hint (`{String(n)}`), since numbers are formatted on purpose, not by accident. Text anywhere else is an error naming the component it was in.
- A slot renders one root node or nothing; several roots are an error that suggests a `Stack`.
- The reconciler recurses once per element, in loops rather than callbacks, to save stack: the deepest tree the core accepts (32, §10.2), with a plugin component at every level, fits the sandbox's stack (§13.2) with room to spare, and so does a tree of 60 levels, about the most a frame can carry (the bridge snapshots at most 128 JSON levels, and each tree level is a node and its children array). The SDK runtime-parity test (`crates/notcho-sandbox/tests/sdk_parity.rs`) bundles a plugin with the SDK, runs it in QuickJS and under Node through the same steps (`packages/sdk/test/parity/`), and checks they send the same frames and calls.
- Each slot has its own root, so the same component in two slots has separate state. Re-rendering matches each child to the previous render's by key, else by its position in the children (empty positions such as `{cond && <X />}` count, so siblings keep their identity). A child keeps its hook state while its type stays the same; a different type at the same position, or a removed child, unmounts it and all its descendants. A key repeated among siblings falls back to the position (the core reports the duplicate, §10.2).
- Hooks (§11.4) keep their state by call position in the component. A hook called outside a render, or a component calling hooks in a different order or number than in its last render, is an error naming the hook and the component. Effects run after the render, children before parents; they rerun when a dependency changes (`Object.is`), when the list changes length, or on every render without a list, and the previous cleanup runs first and on unmount. Setting state to the same value does nothing; after unmount it is a silent no-op. Setting state while a component renders is an error naming it. `useReducer`'s `dispatch` is a stable function that sets state to the latest render's `reducer(state, action)`, under the same rules. `createContext(default)` returns `{ Provider, defaultValue }`; `useContext` (a hook, so render-only and order-checked) returns the nearest enclosing `Provider`'s `value` in the slot, else the default. A slot re-renders as a whole, so consumers see a new value on the render that sets it, and context never crosses slots (each has its own root). Otherwise, outside a render it asks the slot's owner for a render, and the owner batches these: every slot asked for in a task renders once, in one frame, in a later task (`setTimeout` 0); a request made during that flush waits for the next task. Inside a render (an effect setting state) the slot re-renders at once, at most 50 times in a row before an error.
- The handler table gives each function the id `<generation>.<n>`: `n` counts up per plugin load and `generation` is the load's number (the host's hot-reload count), so ids are never reused. The same function gets the same id while any slot's latest tree holds it. Each revision (`commit`) stamps the handlers in every slot's latest tree; a slot that did not re-render keeps its handlers. A handler no tree holds any more stays callable for two further revisions (events from revision N−1 still work), then is dropped. A `UiEvent` runs its handler with its value, or with no argument for `null`; an unknown or dropped id is ignored.

### 11.9 Component kit — `@notcho/ui`

Composed components live in `@notcho/ui` (`packages/ui`, [ADR 0019](docs/adr/0019-component-model.md)): TSX function components built only from the primitives, so they cost no protocol change. `@notcho/sdk` is its peer dependency. It publishes its TypeScript source (`src`, which a plugin's bundler compiles; the JSX files carry a `@jsxImportSource @notcho/sdk` pragma, since a plugin's tsconfig doesn't reach `node_modules`) and `registry.json`, `{ "version": 1, "components": [...] }`, the list `notcho add` (T-1110f) copies from: each entry is `{ name, files, dependencies }`, its files package-relative (`src/components/<name>.tsx`, one per component, exported from the index) and its dependencies the other kit components they import (`Section` uses `Card`, `Toast` `InlineAlert`), not the theme or `variants`, which a copy imports from `@notcho/ui`. It is `sideEffects: false`, so a bundle keeps only what it imports: importing only `variants` leaves the theme context out.

- **Theme.** `Theme` has five token groups: `colors` (`foreground`, `muted`, `subtle`, `accent`, `surface`, `surfaceRaised`, `border`, `success`, `warning`, `danger`, `info`), `text` (roles `title`, `body`, `label`, `caption`, each a §10.5 `Text` `style` and `weight`), `space` (`xs` 2, `sm` 4, `md` 8, `lg` 12, `xl` 16), `radius` (`sm` 4, `md` 8, `lg` 12, `full` 999) and `size` (`icon` `sm` 12, `md` 16, `lg` 24; `control` `sm` 24, `md` 32). A colour is typed as a §10.5 name or `#…`, so another string fails to compile; the core still checks every colour on the wire (§10.2). `defaultTheme` is dark: its colours are §10.5 names, which each host draws as its system colour, except `surfaceRaised` (`#1c1c1e`) and `border` (`#38383a`), which have none. `foreground` and `muted` reach at least 4.5:1 on `surface` and `surfaceRaised`, checked by a unit test with the names resolved as the simulator's stylesheet draws them.
- `createTheme(overrides)` merges a partial theme over `defaultTheme` at every depth. `<ThemeProvider theme>` merges its partial theme over the one above it for its children, so an inner provider wins where it sets a token; `useTheme()` returns the nearest one, else `defaultTheme`. `useColorScheme()` returns `"dark"` until a light panel exists.
- **Components** (T-1110g), each built only from §10.5 primitives, its look from `useTheme()`, and each taking the §10.6 layout props (`padding`, `width`, `height`, `minWidth`, `maxWidth`, `grow`; the type `LayoutProps`), passed to its root node over its own: `Badge` (`value` a count, hidden at 0 or less and `99+` above 99, or a label; a `tone`; a capsule 20 pt tall, so it fits a compact slot; its text in `surface`, at least 4.5:1 on every tone's fill, checked by a unit test), `Chip` (a capsule `label`, optional `icon`, `selected`; with `onPress` a `Pressable` with the `button` role and `selected` state, 24 pt tall, otherwise a static `Stack`), `Card` (`raised` or `outline`, through `variants()`) and `Section` (a `header`-role title over a `Card`), `Avatar` (`name`, optional `src`, `sm`/`md` from `size.control`: one `image`-role element whose `accessibilityValue` is the name; the initials of its first and last words, by code point and in logical order so right-to-left names keep theirs, else a `user` icon, drawn under the image in an `Overlay`, since a failed image sends the plugin nothing (§10.5) and so they stay when it fails), `Link` (`href` typed `https://…` or `mailto:…`, any other refused at render with a `TypeError`; `label` text in the accent, in a box at least 24 pt each way, in a `link`-role `Pressable` that calls `openUrl`, so a plugin without the `openUrl` permission gets `PermissionNotDeclaredError` naming it; an open refused later, denied or outside the gesture window, goes to `onError`, else is dropped, never an unhandled rejection), `Spinner` (an indeterminate `ProgressRing` with the `progressbar` role and its required `label` as the value), `Countdown` (`endsAt`, an optional `label`, a `DateText` timer counting down, which the host draws and stops at zero; it turns to the `warning` colour `warnWithin` ms before zero, a minute by default, through one timer, so it renders once more, never each second), `InlineAlert` (a `tone` of `info`, `success`, `warning` or `danger` with its icon, hidden from VoiceOver, and colour; `title`, `message`, and an `action` button, at least 24 pt each way, left outside the `alert`-role text so it stays its own control) and `Toast` (an `InlineAlert` that calls `onDismiss` after `duration`, 4 s by default, with its latest `onDismiss`, clearing its timer when unmounted), and `Skeleton` (a static `surfaceRaised` block, `accessibilityHidden`). A component with no visible text requires a label in its type (`Spinner.label`, `Avatar.name`); decorative icons are `accessibilityHidden`. Each, at its largest, stays far within §10.2's limits (all of them in one `Section` make 32 nodes, depth 5), and a test runs them all in the real core through `@notcho/test`. Its `ColorName` must equal the protocol's generated `ColorName` (a type-level test, so `tsc` fails if either list changes alone).
- `variants({ base, variants, defaults? })` returns a function from a selection (one value per variant) to props: `base`, then each variant's chosen value, else its default, merged in the order of `variants`. An unknown variant or value is a type error, and the result is typed so it spreads into the primitive.

---

## 12. Plugin package and manifest

### 12.1 Package

A `.notchoplugin` is a zip containing:

```text
notcho.json        manifest (with the build section added by notcho build)
index.js          single ES module
index.js.map      optional; used only in developer mode
assets/           optional images
```

Archive rules, checked by the core on install:

- ≤ 20 MB compressed, ≤ 50 MB uncompressed, ≤ 500 entries, compression ratio ≤ 100:1 per entry. The entry count is bounded before the zip's directory is parsed: an archive holding more than 500 central directory record signatures is refused unread.
- No absolute paths, no `..`, no symlinks, no nested archives, no duplicate names, including after case folding and Unicode NFC normalisation.
- Only the files above; `assets/` may hold subfolders and PNG, JPEG, GIF and WebP images (by extension, §10.5). Anything else rejects the package.
- Entries are stored or deflated; no encrypted entries. Paths are portable: no `\`, `:`, control characters, or empty, `.` or `..` segments, and no segment Windows can't create (a device name such as `con` or `COM1` whatever its case or extension, or a name ending in `.` or a space). A nested archive is recognised by its signature, whatever its name. Each entry is read to at most its declared size, and one that isn't that size rejects the package (ADR 0008). The package file is read to at most 20 MB and one byte, so a larger file is refused without holding more of it.

### 12.2 Manifest (`notcho.json`, schema v1)

```json
{
  "$schema": "https://notchonotcho.dev/schema/manifest-v1.json",
  "schemaVersion": 1,
  "id": "com.example.focus",
  "name": "Focus",
  "version": "1.0.0",
  "description": "A Pomodoro timer in your notch",
  "author": "Example",
  "category": "alert",
  "presentation": "on-demand",
  "engines": { "notcho": "^1.0.0" },
  "permissions": ["notch.alert", "storage"],
  "network": { "hosts": [] }
}
```

| Field            | Rule                                                                                                                                                                                                            |
| ---------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `id`             | Lowercase reverse-DNS, ≥ 3 segments, ≤ 128 chars, `^[a-z0-9-]+(\.[a-z0-9-]+){2,}$`. Reserved prefixes rejected: `dev.notchonotcho.`, `com.apple.`. No first segment Windows reserves (`con`, `com1`, …, §12.1). |
| `name`           | 1–40 characters                                                                                                                                                                                                 |
| `version`        | Semver; pre-releases allowed                                                                                                                                                                                    |
| `category`       | `alert` (requires `notch.alert`), `media`, `progress`, `widget`, `ambient`                                                                                                                                      |
| `presentation`   | `persistent` or `on-demand`                                                                                                                                                                                     |
| `engines.notcho` | Semver range, checked at install **and** load. Pre-release hosts match ranges that include pre-releases.                                                                                                        |
| `permissions`    | Subset of §13.1, no duplicates                                                                                                                                                                                  |
| `network.hosts`  | Required and non-empty if `network` is requested. Lowercase hostnames, optional single leading `*.` (matches subdomains, not the apex). No IPs, ports, schemes or paths. IDNs in punycode.                      |
| `build`          | Written by `notcho build` (`sdk`, `abi`); authors do not write it                                                                                                                                               |

`description` and `author` are optional; `permissions` defaults to none. `engines.notcho` uses npm range syntax (`^1.0.0`, `>=1.0.0 <2.0.0`). Hostnames have at least two labels of 1–63 characters. An unknown top-level field, and `network.hosts` listed without the `network` permission, are warnings. Any `schemaVersion` other than 1 is rejected with a message naming the supported version. A `category`, `presentation` or permission this version doesn't know is rejected with a message naming it and the values it knows, and saying it may need a newer notcho (quoting `engines.notcho` when it is a string), as `notcho validate` words it too. The host reads `engines.notcho` first: a manifest whose `id` and range are valid and whose range excludes the host is refused for that (`needs notcho ^1.4.0; this is notcho 1.0.0`) whatever else it holds, at install, side-load and every load of installed code, since a newer plugin's unknown value is then the version mismatch it is.

Validation runs in `notcho validate`, `notcho pack`, and in the host at install. The host never trusts a pre-validated package.

### 12.3 Install, update, uninstall

- **Install:** validate → show name, author and every requested permission → the user grants or denies each one → copy into the app container.
  - The `PermissionRequest` carries the plugin's id, name, author, version and permissions, and for an update the version it replaces (with whether that is a downgrade) and the permissions to pre-select.
  - Validation covers the package (§12.1), the manifest (§12.2), `engines.notcho` against the host's version and `build.abi` against the host's bridge ABI (a package without `build` was not built by `notcho build` and is refused).
  - Cancelling the prompt declines the install (`permissionCancelled`): nothing is installed, and an update leaves the installed version and its grants as they were. A prompt unanswered for 10 minutes cancels the install. A second install of the same `id` waits until the first is answered, declined, cancelled or failed, and its own 10 minutes start when it is shown.
  - Code and grants change together: the grants are stored, then the code is copied whole and committed; a failed copy stores the previous grants again. A failure at any step (a full disk included) leaves the previous version and its grants as they were ([ADR 0009](docs/adr/0009-plugin-code-committed-by-a-marker-file.md)).
- **Update** (same `id`, the package is not signed): the user sees a warning that the package replaces the installed plugin, plus the full permission list again, with previous grants pre-selected (those the new version still asks for; a grant it no longer asks for is revoked). Storage is kept. A lower version needs explicit confirmation. An installed version that can't be read (only its `version` is read, so a manifest an older build accepted still counts) refuses the update; uninstalling clears it. An install waiting behind another of the same `id` replaces whatever that one left installed.
- **Uninstall:** stops the plugin, deletes its code and storage, then revokes its grants. If it is running, `onUnload` runs first, for at most 1 s; then it is stopped (timers, fetches in flight and queued alerts go with it) whether `onUnload` answered or not. The delete is all or nothing: a plugin folder that can't be moved (a file held open, say) fails the uninstall and leaves the plugin and its grants as they were; one already missing counts as deleted ([ADR 0009](docs/adr/0009-plugin-code-committed-by-a-marker-file.md)).

---

## 13. Security model

### 13.1 Permissions

```text
notch.alert       expand the notch without user action
storage           per-plugin key-value storage
network           fetch from hosts listed in the manifest
clipboard.read    read clipboard text (user gesture)
clipboard.write   write clipboard text (user gesture)
openUrl           open https: and mailto: links (user gesture)
```

- The manifest declares, the user grants, and the core checks every call. Nothing in a bundle can change a grant.
- The check, in order: the manifest declares the API's permission (`PermissionNotDeclaredError`), the user granted it (`PermissionDeniedError`), and for the gesture-gated ones the call arrives less than 1 s after a handler of the same plugin started, on the monotonic clock (`GestureRequiredError`). The window is half-open, so a call 1,000 ms after the handler is refused; one window serves any number of calls, and a nested handler extends it. A call that passed runs to the end even if its grant is revoked meanwhile.
- Grants can be changed in Settings at any time. A running plugin gets a `permissions` event (its definition's `onPermissionsChange`, §11.2), with what it is now granted of what it declares, only when that set changed, and its APIs behave accordingly from the next call. One in `onLoad` hears once `onLoad` finishes, if the set then differs from its load info's; one not running reads its grants in its next load info.

### 13.2 Sandbox

- One QuickJS runtime per plugin on its own thread; no shared heap.
- Limits: 64 MB heap, 512 KB stack (2.5 MB on Windows, for the same depth; ADR 0005), 50 ms CPU per job **including the microtask queue it triggers** and 500 ms CPU a second on average, 100 live timers, 4 concurrent fetches, 2,000 nodes per tree, 60 frames per second.
- Size limits a plugin author meets (the SDK docs repeat them): a frame is at most 256 KB of JSON (§10.2); a host call's arguments, and a call's answer, at most 4 MB, so a single storage value over about 4 MB is refused even under the 5 MiB quota (§11.5); at most 256 host calls wait at once, with at most 16 MB of arguments together; console lines, a thrown or rejected value's text with its stack (cut in the sandbox, before it reaches the core) and error notices are cut at 8 KB; at most 100 console lines a second and one error notice a second are kept.
- Exceeding the CPU limit interrupts the job. QuickJS checks the limit only every 10,000 instructions, so a job of costly builtins (`JSON.stringify` of a big string in a loop) can run far past it or end first; either way, a job that used more than 50 ms when it ends counts as interrupted (a crash, running out of memory, still counts as the crash). Every job's CPU time is also charged to the plugin's bank of 1 s, which it earns back at 500 ms a second; while it owes more than the bank, its jobs (calls, timers, replies) are refused without running (`Refused`, which the core counts as an interrupt and words as having used more than its share of CPU time), so a plugin that ran far over is soon suspended. Three interrupts within one minute suspend the plugin; an interrupt a full minute old no longer counts. rquickjs has no setting for the 10,000-poll interval (QuickJS-NG hard-codes `JS_INTERRUPT_COUNTER_INIT`), so a lower one needs a patched `rquickjs-sys` (ADR 0005). QuickJS can't drop queued microtasks, so any still queued after an interrupt run first in the plugin's next job, inside that job's budget.
- `eval`, `new Function`, dynamic `import` and `import.meta` tricks are disabled. There is no filesystem, process or FFI.
- Mechanism ([ADR 0005](docs/adr/0005-plugin-sandbox-on-rquickjs.md)): `rquickjs` 0.15 (QuickJS-NG). Each plugin thread has a 2 MB stack and creates its own runtime. Plugin code runs in a context without the `Eval` intrinsic, so no source can be compiled there. Bundles are compiled to bytecode in a separate compile-only context and must be a single file; bytecode is never loaded from a package or disk. Globals not on the §11.6 list are deleted when the context is created. The CPU limit is measured in thread CPU time, by an interrupt handler that covers the job and the microtasks it drains; the interrupt can't be caught. Running out of memory counts as a crash: the plugin can't catch it, a thrown `null` counts as one, and the sandbox drops its heap and answers every later job as crashed.
- **Loading.** The bundle is an ES module whose default export is the plugin definition, an object (not a function or an array). Top-level `await` is allowed if it settles while the bundle loads. A syntax error, a throw, a missing or wrong default export, or an `await` still waiting fails the load, and a sandbox whose load failed runs nothing more. Jobs (the load, then calls into the definition) run one at a time in order, and each job drains the microtasks it queued.
- **Event loop.** A plugin's thread runs one job at a time: a call from the core, or a timer that fell due. Timer deadlines are on the `Scheduler` port, in sleep-counting time; `setTimeout(f, 0)` runs after the current job and its microtasks. Intervals are at least 16 ms, a timeout set more than 5 timer callbacks deep waits at least 4 ms (as in browsers), and delays that aren't a positive number mean 0 (at most 2³¹−1 ms). Ids are positive and never reused; clearing anything else does nothing. Setting a 101st live timer throws a `RangeError`; a timeout stops counting when it fires, an interval when it is cleared. A failing timer is reported to the core like a failing call. The thread waits on a clock that stops during sleep, so the core wakes every sandbox on did-wake, and timers that fell due while asleep fire then, an interval once ([ADR 0004](docs/adr/0004-timers-across-sleep-and-app-nap.md)). Unloading drops every timer.
- **Bridge.** The core calls a method of the definition by name with JSON arguments (one the definition lacks, such as a newer core's lifecycle call to an older bundle, answers `null` and runs nothing; §21); the answer is its return value as JSON (`undefined`, functions and symbols read as `null`), or, for a promise, what it settles to, once it settles; an answer over 4 MB of JSON is a `TypeError` thrown by the call. A call still waiting when the sandbox stops is answered as crashed. `onLoad`'s first argument, the core's load info, also gets the bridge: `render(frame)` and `call(api, args)`. Everything the plugin sends is a JSON snapshot taken once (so a getter runs once); `undefined`, functions, symbols, BigInts, cycles, more than 128 levels of nesting, and JSON longer than the core takes (256 KB for a frame, §10.2; 4 MB for a call's arguments, as §14.2's messages) throw a `TypeError` and send nothing, checked before the JSON leaves the plugin's heap. At most 256 host calls can wait for their replies at once, their arguments together at most 16 MB of JSON; a `call` past either throws a `RangeError` (a reply, or an aborted `fetch`, frees its place). `call` throws a `TypeError` at once for an API this version doesn't have (`<api> is not a host API`; a newer SDK checks `ctx.supports()` first) and `PermissionNotDeclaredError` when the manifest lacks the API's permission (§11.3); otherwise it sends the call with a fresh id and returns a promise that the core's reply settles, rejecting with an error named as the core says (e.g. `PermissionDeniedError`). Replies nobody waits for are ignored.
- **Web globals.** The §11.6 web APIs are a JS module built into the sandbox, run before the bundle, given Rust functions the plugin never sees: WHATWG URL parsing (the `url` crate, with IDNA), form encoding, UTF-8 decoding and the OS's secure random source. This setup runs outside any job, so it isn't counted against the load's 50 ms.
- **Console.** Each `console` call is one line to the `Logger` port, carrying the plugin's id: `debug` at debug level, `log` and `info` at info, `warn` and `error` at theirs. Arguments are joined with spaces; strings show bare at the top level and quoted inside objects, objects and arrays show their own enumerable properties up to 4 levels deep, `Map` and `Set` their size and entries (`Map(1) {"k" => 1}`), a `Date` its ISO time, a cycle shows as `[Circular]`, and a value that throws while shown as `[unprintable]`. An error at the top level shows its text and then its stack (source-mapped like a thrown error's, §13.2); inside an object only its text. A line is cut at 8 KB (on a character boundary) and says how many bytes were cut, by `notcho_core::sandbox::cut`, which error notices share. A plugin keeps at most 100 lines a second, on the `Clock` port; the rest are dropped and counted in one warning line when the next second starts or the sandbox stops.
- **Crash isolation.** A throw (of anything, `throw 42` included) fails only the job it happened in: a call is answered with it, and a timer's is reported to the core; the sandbox runs on, and a frame that failed to render is never sent, so the last good tree stays. A promise rejected with no handler is reported once the sandbox catches up after the job, like a failed timer, unless a handler was added by then; a promise the core awaits as a call's answer counts as handled. Showing a thrown or rejected value runs under a job's CPU budget. A panic in the sandbox's own code stops that sandbox as a crash (`Panicked`, sent once); its waiting calls, and every later one, are answered as crashed. Other plugins run on their own threads and heaps and carry on.
- **Stacks and source maps.** A thrown error is reported as `String(error)` followed by its stack, one frame a line (`at name (plugin.js:line:column)`); a value without a stack as text (`throw 42`) is reported alone. When the load carries the bundle's source map (development builds), each frame in the bundle shows the plugin's source file, line and column instead ([ADR 0005](docs/adr/0005-plugin-sandbox-on-rquickjs.md)). Frames outside the bundle (the built-in web globals, native code) and positions the map doesn't cover stay as they are. Only version 3 maps with `sources` and `mappings` are read; anything else, index maps (`sections`) included, is malformed and ignored.
- **Crash handling.** A crashed plugin restarts after 1 s, 5 s, then 30 s. After 3 crashes in 5 minutes it is disabled, and Settings shows the error with a "Re-enable" button. A side-loaded plugin (developer mode, §13.4) is not restarted: it stays stopped until it is reloaded.
- **Lifecycle.** The core owns the `ScriptEngine` port; sandboxes post what they send into the actor's inbox, each message tagged with the start it came from, so one from a sandbox since stopped or restarted is ignored. A start loads the plugin's storage first (a store that can't be read fails the start as a crash), then the bundle, then calls `onLoad` with the load info: a new generation, the storage snapshot when `storage` is declared, the state and the display. The load and `onLoad` together get 5 s; failing or running out is a crash. A crash is a failed load or `onLoad`, running out of memory, or a sandbox panic, and is reported once; a throw anywhere else is a plugin error (the plugin runs on, and a frame that failed to render keeps the last good tree). Its notice carries the error cut at 8 KB, as a console line is; a plugin gets at most one error notice a second, failed jobs and refused frames alike, the errors in between counted in the next one (not those the inbox dropped, nor reported until the next error). An interrupt is a strike, told as a warning notice (`<id> was interrupted: <why>`, under the same one-a-second limit as error notices) so a job refused or stopped for its CPU time, a render in it included, is never silent; the third within a minute suspends the plugin, told by the suspension notice instead, until it is next started (re-enabled or relaunched), without disabling it. A crash during the backoff can't happen (no sandbox runs); disabling then cancels the restart, and enabling again starts the crash and strike counts afresh. Stopping a running plugin calls `onUnload` for at most 1 s and flushes its storage; a crash or suspension during `onUnload` just finishes the stop. On did-wake every sandbox is woken (ADR 0004). Every host call goes through the permission check (§13.1) and its service; `notch.*` calls go to presentation (§9.5). A UI event names no plugin: the core sends it to the running plugin whose latest tree in some slot holds its handler and whose generation the handler id starts with (`<generation>.`), and the handler starts that plugin's user gesture; an event no running tree holds (its plugin stopped or restarted, or rendered the handler away) is dropped with a debug log.
- At most 32 plugins can be enabled at once. Enabling a 33rd is refused; one installed while 32 are enabled is installed disabled.
- **Registry.** Each installed plugin's entry (enabled or not, the error that disabled it after crashes, its grants) is kept in one store file, written atomically like plugin storage (§11.5), and the grants are restored from it at start. The code on disk decides what is installed: at start an entry whose `code/current` is missing or unreadable is dropped, and a plugin folder without an entry is ignored and logged. A corrupt registry is backed up and starts empty; one from a newer notcho is left untouched and loading it fails, as does a plugin folder that can't be listed. An entry that can't be read is dropped and logged; a grant naming a permission this build doesn't know (after a downgrade, say) is dropped and logged on its own, keeping the rest of the entry, and stays in the file until the entry is next saved. Enabled entries beyond the first 32 (in id order) are disabled.
- **Manager.** `notcho_core::manager` composes the registry, the installer and the uninstaller with the lifecycle. At launch, once the registry is loaded, every enabled plugin starts from its installed code (bundle, source map, the manifest's declared permissions) with its store when it declares `storage`; code that can't be read (missing, unreadable, a manifest this build refuses), or that this host no longer runs (`engines.notcho` or `build.abi` checked again, as at install, since the host may have been downgraded; §21), disables the plugin with the reason, as crashes do, and the rest start; re-enabling checks it again. Crashes that disable a plugin are recorded in the registry. Enabling starts the plugin with fresh crash and strike counts (one enabled while its `onUnload` still runs starts once it has stopped); disabling stops it. A finished install is recorded; a new plugin starts if it was enabled, and an update of an enabled one stops it and starts the new code (a pending crash restart is dropped), while one disabled, crashes included, stays so. Uninstalling cancels any install of the same id still asked or waiting, and refuses a new one until it has finished, stops the plugin, and deletes it once the lifecycle reports it stopped: the lifecycle's 1 s `onUnload` cut-off is the only deadline. A delete that fails after the stop is shown as an error and leaves the plugin installed but stopped. Each launch, crash restarts included, gets the notch state and display current at that moment.

### 13.3 Network

- `https:` only, except `http://localhost` and `http://127.0.0.1` for side-loaded plugins in developer mode.
- The allowlist is checked on the initial request **and every redirect**. At most 5 redirects are followed. `Authorization` and `Cookie` headers are dropped on any cross-origin redirect (another scheme, host or port), as the Fetch standard drops `Authorization`.
- After DNS resolution, loopback, private, link-local, CGNAT, multicast and cloud-metadata addresses are refused. This blocks DNS rebinding.
- Mechanism ([ADR 0010](docs/adr/0010-network-on-reqwest-with-a-filtering-resolver.md)): the policy lives in `notcho_core::network`, behind the `HttpClient` and `Resolver` ports; the `notcho-network` crate holds the adapters, `reqwest` (HTTP/1.1, rustls on ring, the OS trust store) and the OS resolver. Every name a request connects to is looked up through `FilteringResolver`, which refuses the host if **any** of its addresses is unspecified, loopback, private (10/8, 172.16/12, 192.168/16, `fc00::/7`), link-local (169.254/16, `fe80::/10`, `fec0::/10`), CGNAT (100.64/10), in 192.0.0.0/24, multicast, reserved (240/4, broadcast) or Azure's 168.63.129.16; an IPv6 address that embeds IPv4 (mapped, compatible, NAT64 `64:ff9b::/96`) is judged by its IPv4 address; NAT64's local-use prefix `64:ff9b:1::/48` (RFC 8215) is refused whole. Each connection resolves afresh, so a name that rebinds between requests is caught. The adapter follows no redirect, ignores proxy settings and never retries; the core follows redirects itself.
- There is no cookie jar. The User-Agent is fixed (`notcho/<version>`). The `Host` header cannot be overridden.
- Timeouts: 10 s to connect, 30 s in total. Bodies are capped at 10 MB, measured while streaming and after decompression.
- On unload, every fetch in flight is aborted.
- Policy (`Fetcher`): the call needs the `network` permission, checked like any host call (§13.1). The URL is parsed as WHATWG does, so hosts are matched lowercase and in punycode, with one trailing dot ignored; `*.name` matches any subdomain of `name`, never `name` itself. IP literals never match. A URL with credentials, an unparsable URL, the methods `CONNECT`, `TRACE` and `TRACK`, and the headers notcho sets (`Host`, `User-Agent`, `Content-Length`, `Transfer-Encoding`, `Connection`, `Keep-Alive`, `Upgrade`, `TE`, `Trailer`, `Expect`, `Accept-Encoding`, `Proxy-*`) are a `TypeError`; a scheme or host the rules refuse, and an address the resolver refuses, a `NetworkBlockedError`. Redirects follow the Fetch standard: 301 and 302 turn a `POST` into a `GET`, 303 turns anything but `HEAD` into one, dropping the body and its `Content-*` headers. A redirect may leave localhost for an allowed host but never reach localhost from elsewhere. The 30 s run from when a fetch starts, across its redirects; a fetch waiting for one of its plugin's 4 slots starts in the order asked, and at most 64 wait (another is a `TypeError`). A timeout, a body over 10 MB, more than 5 redirects and a failed connection are a `TypeError` saying which. Aborting (`AbortController`) or unloading stops the exchange and settles nothing; the sandbox rejects the plugin's promise itself, with the signal's reason (`AbortError`, or `TimeoutError` for `AbortSignal.timeout`), and sends `fetch.abort` naming the call. Header values are byte strings, as the web's `Headers` keeps them: each character one byte, so any response header arrives intact and a request value with a character above U+00FF is a `TypeError`.
- Wiring: the lifecycle serves `fetch` and `fetch.abort` once built `with_network`; each exchange's answer comes back through the actor's inbox, and a plugin's `Start` carries its hosts and whether it is in developer mode. The app composes `PluginClients` from `notcho-network`: `ReqwestClient` over `FilteringResolver(SystemResolver)` for every request, and over `LocalhostResolver` for developer-mode requests to this machine.

### 13.4 Developer connections

`notcho dev --app` connects to the running notcho.app:

- Off by default. Turned on in Settings → Developer, and it turns itself off when the app quits.
- Listens on `127.0.0.1` only, on a random port, and needs a random token stored in a file only the user can read.
- While it is on, the app writes `developer.json`, `{ "port": <1–65535>, "token": "…" }` (a fresh 128-bit hex token each start) with mode 0600, in its Application Support folder (`~/Library/Containers/dev.notchonotcho.notcho/Data/Library/Application Support/dev.notchonotcho.notcho/` when sandboxed, else `~/Library/Application Support/dev.notchonotcho.notcho/`; made if missing), and deletes it when the connection turns off and when the app quits. It is written whole (a fresh file, flushed to disk, renamed over the old), so one left by a crash is replaced at the next start; a listener deletes it only while it still holds its own token, so stopping one leaves a later listener's file. `notcho dev --app` and `notcho doctor` find the app through it.
- `Origin` and `Host` headers are checked, which blocks browser-based attacks such as cross-site WebSocket hijacking and DNS rebinding. The socket is `GET /developer?token=<token>` (`notcho-devserver::developer`, [ADR 0012](docs/adr/0012-developer-connection-listener-in-rust.md)): a `Host` other than `127.0.0.1:<port>` or `localhost:<port>` is 403; `notcho dev --app` isn't a browser, so a request with any `Origin` is 403; a wrong or missing token is 401 (compared in constant time).
- It speaks §14.2 as JSON text messages. `hello` is answered. `dev.load` takes the dev host's payload (§16: `{ manifest, bundle, sourceMap?, assets? }`, `manifest` the `notcho.json` object and `assets` each package image's bytes in base64 by its path) and is answered with a `dev.load` of the same id once the core has loaded it (the session's thread waits for the core's answer), or with an `error`: `invalid-payload` for a payload of the wrong shape, `load-refused` for a manifest that doesn't parse (its `engines.notcho` read first, as the core reads it, so a newer plugin's range that excludes the app is named rather than a value this version lacks) or a load the core refuses (its images break the package rules, its id is being uninstalled), with the core's reason, which the app also shows as an error notice. What fails once the plugin runs (its bundle throws) is only an error notice in the app. Other message types are ignored, except that a request of an unknown type is answered `unknown-type` (§14.2); malformed JSON and binary messages are answered `malformed` and close the socket.
- A session is one connection. Its first `dev.load` of each plugin id asks the user to allow that plugin, naming its id and its manifest's name, since the id picks the storage and grants it gets (an installed plugin's included); Settings opens on Developer to ask. Allowing one plugin allows no other: each new id in the session asks again. While asking, only the plugin's latest load waits (an earlier one is answered `load-refused`, replaced by a later load), and it runs once allowed; denying closes the socket with the reason `denied`, and a session that closes while asking just ends. When a session closes — the CLI quit, Disconnect in Settings (reason `disconnected`), or the connection turned off (reason `the developer connection turned off`) — the plugins it side-loaded last are unloaded (one another session loaded since stays). A session owns a plugin only once the core has loaded its build, so a session whose load the core refused never unloads another session's build of that id. At most 8 connections are served at once (one thread each); more are answered 503 on the accept thread once their request head is read (or 250 ms pass), since a socket closed with the request unread is reset and the client would see no status. A message over the socket's 8 MB frame limit closes it with the reason `message too large`; `notcho dev --app` checks a load against §14.2's 4 MB before sending it and says how big it is instead.
- In the app, `NotchoHostPorts.DeveloperLink` starts the listener (`notcho-ffi`'s `DeveloperListener`, which drives the core) when the core reports the connection on, and stops it when it reports it off and when the app quits; a listener that can't start (the folder can't be made, no port) is an error notice. Both hold the core weakly, since the core holds the settings models that hold the link.
- The plugin bundle is streamed over the socket, so the sandboxed app never reads arbitrary paths.
- Side-loaded plugins still go through permission prompts, which can be auto-granted only in the simulator.
- Side-loading (`Driver::side_load`, through the plugin manager) runs `{ manifest, bundle, sourceMap? }` without installing it, and `Driver::load_dev` with its package images too (`assets`, by their paths in the package), side-loading it or reloading it when its id is side-loaded already: the manifest and its `engines` are checked as at install, but not `build.abi`, since it isn't a package (and refused while its id is being uninstalled), frames are checked in dev mode (§10.2), `fetch` may reach `http://localhost`, the source map is kept, and a plugin that declares `storage` gets the store of its id. The code and images are held to the package rules (§12.1: images under `assets/` only, at most 500 files and 50 MB unpacked, no duplicate names or nested archives) and kept in memory, where its `Image`s read them (a side-load without images shows none, even when an installed copy has them). Nothing is written to the plugin folders or the registry. It takes the place of an installed plugin of the same id until it is unloaded; then an enabled install starts again. A second side-load of a loaded id is refused; `reload` (hot reload) unloads the running build and starts the new one with the next generation, and `unload` stops it. A side-loaded plugin that crashes is not restarted with backoff: it stays stopped until it is reloaded. Grants can be set at any time, before the plugin loads too (`Driver::grant`, as the Plugins pane or `test.grant` does): stored for an installed plugin, kept in memory for any other.

The simulator's devserver follows the same rules: loopback only, a token in the URL, and `Origin` checks.

### 13.5 Host app

- App Sandbox with only these entitlements: `network.client`, `network.server` (developer mode), and user-selected read-only files (install). Hardened runtime. Developer ID signed and notarized.
- Plugin code and storage live in the app container, one directory per plugin. Its name comes from the validated id, so it can't contain a path traversal. The `PluginFiles` port checks again itself: it refuses an id that isn't one portable folder name and an asset path that would leave the plugin's folder (`..`, empty segments, an absolute or drive path, `\`, `:` or control characters such as NUL), whatever its caller checked.
- A plugin's code is in `<id>/code/<n>/`, where `current` in `<id>/code/` names `<n>`. Installing writes the next numbered folder and then replaces `current` atomically, so a crash leaves the old version or the new one; leftovers are removed by the next install. Storage lives beside `code/`, in `<id>/storage.json`, and is kept across updates. Uninstalling renames `<id>/` to `.removed/<id>/` in one step and then deletes that, so a crash leaves the plugin or nothing; a leftover is cleared by the next uninstall of that id.

---

## 14. Protocol

### 14.1 In process (macOS)

UniFFI exposes the `Core` and the host port callback interfaces from `notcho-ffi`, the composition root of the app's core (the `Driver` over the data folder's files, the QuickJS engine and `PluginClients`, on the actor's own scheduler). Host ports are synchronous methods that return nothing, called on the core's thread; answers come back through `Core.send`. There are no async ports or async exported methods ([ADR 0006](docs/adr/0006-core-to-swift-over-uniffi.md)).

- What the wire already carries crosses as its §14.2 JSON, so the protocol stays the one source of truth and the Swift host reads what the simulator's does: `Core.send` takes a `host.event` payload, and `Presenter` gets `StateFrame` and `RenderFrame` JSON. The rest crosses as UniFFI records: notices, the permission prompt (permissions by their manifest names) and log records, through a sixth port, `LogPort`, which writes the core's and plugins' logs to the system log. The host writes them, from `info` up, and every notice (§15.6) to a rotating log file too: `LogFile`, over the core's `notcho_core::log::FileLogger` so the Windows and Linux hosts can reuse it, in `~/Library/Logs/<bundle id>` (in the app container under the App Sandbox). Each record is one line, `<UTC time to the ms> <LEVEL> <plugin id or core> <message>`, the message cut to 8 KB as plugins' text is (§13.2) and its backslashes, line feeds and carriage returns escaped, so a message can't forge a line. `notcho.log` is appended to across restarts, and before a line would take it past 1 MB it is moved aside to `notcho.1.log`, that to `notcho.2.log`, and the oldest is overwritten: at most three files. The file is the user's alone (mode 0600 where there are modes). A folder that can't be made or written, or a rotation that can't make a new file, only loses the file: nothing fails and the system log has every line. A rotation that can't move the files aside keeps appending to the current one. At most once a second, a write checks that `notcho.log` is still the file it has open (the same inode on unix; on Windows, where std has no stable file identity, any file there): one deleted or moved while notcho runs, or its folder deleted, is made again, so the lines after that second land where Reveal Logs looks, and a file that couldn't be opened is tried again the same way. So that one plugin logging in a loop can't rotate everyone else's lines away, each plugin may write 64 KB of lines to the file a minute, counted from its first line in that minute; the rest are dropped from the file only (the system log and the `plugin.log` lines dev tools show still get them), and the next line anyone writes once the minute is over is preceded by one `WARN <plugin id> wrote <n> lines too many to the log; dropped`, so the summaries are at most one line a plugin a minute. The budget counts only `LogFile.log` lines under a plugin's id, the core's own lines about that plugin included (an image it couldn't load, say): lines with no plugin and every notice, which the host writes through `LogFile.notice` (a crash notice right after a flood of its plugin's lines included), are never dropped. Summaries still waiting when the logger goes (the app quits) are written then. The numbers: one plugin at its budget fills the three 1 MB files in 48 minutes, so they keep at least 10 minutes of everyone else's lines while the others together write under (3 MB − 640 KB) / 10 ≈ 240 KB a minute. A seventh, `SettingsObserver`, hears every setting of §15.6 as the settings file's JSON (`UserSettings::to_json`, `developerConnection` included) each time the core is built (for its first input, and again after a crash) and after each `setSetting` that changed one, so the host applies those it owns: the hotkey and hiding from screen sharing. An eighth, `PluginsObserver`, hears the installed plugins (`Driver::plugins`, from the registry and each one's installed manifest, cached by the manager so listing never reads the disk) as a JSON array, highest priority first (the user's `priorityOrder`, then category, then id, §9.3), each `{ id, name, version, enabled, requested, granted, error }` with permissions by their manifest names and `error` why crashes or code that couldn't start disabled it (`null` otherwise; code that can't be read lists its id as the name, an empty version and nothing requested): each time the core is built, then after every input or command that changed the list (install, uninstall, enable, disable, grant, reorder, a crash). `notcho-ffi` wraps the `Driver` in a `Logic` that compares the list after each one, rather than each command reporting its own change, so changes events make (a crash, a completed install) are heard too. The menu bar's plugin toggles and Settings → Plugins read it (§15.6).
- `Core(config, ports…)` takes the data folder (absolute), the host version and the display plugins load with until the first `displaysChanged`; a bad one throws `CoreError.InvalidConfig`. `send` throws `InvalidEvent` (not protocol v1 JSON, or invalid geometry), `Full` or `ShutDown`, and ignores an event type from a newer host. The host's commands run on the core in turn with its events: `install(path)` starts installing a `.notchoplugin` (the prompter asks for its permissions), `uninstall(plugin)` uninstalls it, `enable(plugin)` and `disable(plugin)` turn it on (starting it, or again after crashes) or off, `grant(plugin, permissions)` replaces what the user granted it (permissions by their manifest names), `setSetting(key, value)` changes one setting of §15.6, `value` the JSON the settings file stores (reordering plugins sets `priorityOrder`), and for `notcho dev --app` (§13.4) `loadDev(manifest, bundle, sourceMap, assets)` side-loads the code as streamed, or reloads it when its id is side-loaded already (`Driver::load_dev`), `manifest` being the `notcho.json` text and `assets` its package images by their paths in the package, and `unload(plugin)` stops it; a file that can't be opened, an unknown permission, an unknown setting or a value it refuses, or a manifest that doesn't parse (`engines.notcho` read first, as at install) throws `InvalidCommand` at once, a command that fails on the core is an error notice, and after shutdown they throw `ShutDown`. `versions()` names the core's version, the protocol versions and the bridge ABI. Dropping the last `Core` reference shuts the core down; it releases the ports once the queued events are handled.
- An unreadable plugin registry (newer or not readable) is an error notice; the core then runs with no plugins and leaves the file alone.
- `hosts/macos/NotchoCoreFFI/build.sh` builds the static library (this Mac's architecture in debug, or `--release` for arm64 and x86_64 merged), generates the bindings from it and packages the XCFramework; the gates run it before the Swift tests (`swiftPrebuild` in `gates.config.json`).

### 14.2 Over WebSocket or stdio (simulator, test harness, developer connection)

```ts
interface Envelope<T = unknown> {
  v: 1;
  id?: string; // requests and their responses
  type: string;
  payload: T;
}
```

```text
hello                 both sides list supported versions; highest common wins; else error + close
host.event            any HostEvent (§6)
state.frame           core → host
render.frame          core → host
plugin.loaded / plugin.unloaded / plugin.error / plugin.log
dev.load              stream a plugin bundle and its assets/ images (developer connection)
clipboard.read / clipboard.write / url.open / permission.prompt / permission.dismiss / host.notice
                      core → host: the host ports beyond Presenter (§6)
image.ready           devserver → simulator: an image's decoded pixels can be drawn
test.*                test harness control: advanceTime, setClock, setDisplays, grant, mockFetch
error                 { code, message, requestId? }
cancel                cancel an in-flight request by id
```

- Requests time out after 5 s by default.
- Messages over 4 MB are rejected. Malformed JSON closes the connection with an error. The developer connection answers a message it refuses with the request's `id` whenever the JSON has a string one, a message over 4 MB (up to its 8 MB frame limit) included, so the client isn't left waiting for its timeout.
- Unknown message types are logged and ignored when they have no `id`. A request (a message with an `id`) of an unknown type is answered `unknown-type` with its `requestId`, so a newer peer learns at once that this side lacks it instead of waiting for its timeout ([ADR 0016](docs/adr/0016-answer-unknown-requests.md)); a refused message is answered with its `id` whenever its JSON has a string one. A client that answers nothing (the simulator, `@notcho/test`) drops a message whose `v` it doesn't speak, as it drops one it can't read.
- `dev.load`, `test.*` and `cancel` need an `id` (for `cancel`, the id of the request to cancel). Ids are the sender's to pair answers with; nothing checks them for reuse, and a second request with an id still in flight is simply answered too. Cancelling a finished request does nothing.
- Other bad messages are answered with `error` and the connection stays open. Codes: `too-large`, `unsupported-version`, `missing-id`, `invalid-payload` (a known type whose payload has the wrong shape), `unknown-type` (a request of a type this version doesn't know); `malformed` and `no-common-version` also close it.

Payloads are JSON with camelCase field names. Enums are `{ type, value? }` with camelCase type names, e.g. `{ "type": "focus", "value": true }` or `{ "type": "hotkey", "value": { "display": "…" } }`; the same goes for nested enums (pointer kind, key, system event, notch state, animation). Geometry is flat (`Rect` is `{ x, y, width, height }`, a `DisplayId` is a string) and is read through the same checks as its constructors (§6.1), so invalid geometry is an `invalid-payload`; a spring read from JSON is clamped like `Spring::new`. A `host.event` with an unknown `type` is from a newer host and is ignored. `render.frame` carries the §10.1 tree, leaving out an empty `key`, `handlers` or `children`. The other payloads:

```text
hello             { versions: number[] }
plugin.loaded     { plugin, version }
plugin.unloaded   { plugin }
plugin.error      { plugin, message }
plugin.log        { plugin, level: "debug" | "info" | "warn" | "error", message }
clipboard.read    { requestId }            answered by a clipboardText host event with the same requestId
clipboard.write   { text }
url.open          { url }                  https: or mailto:, already checked by the core
permission.prompt { id, plugin, name, author?, version, permissions, replaces?: { version, downgrade }, preselected }
                                           answered by a permissionDecision host event with requestId = id,
                                           or declined by a permissionCancelled { requestId } host event
permission.dismiss { requestId }           the core cancelled the prompt; one already answered ignores it
host.notice       { severity: "info" | "warning" | "error", plugin?, message }
image.ready       { plugin, src, width, height, url }   url serves the pixels as a PNG (ADR 0011); a failed image sends nothing
```

---

## 15. macOS host

### 15.1 Structure

- `NotchoHostKit`: a pure Swift target with no AppKit or SwiftUI. It holds geometry, coordinate conversion, hit testing, click-through and focus decisions, input routing, tree → view model, and colour and icon mapping. Coverage is 100 %.
- Frames reach the main actor through `NotchoHostKit.FrameSequencer`: the `Presenter` port queues each frame on the core's thread, and the first one queued schedules one hop to the main queue, which delivers every frame queued by then in arrival order, after `FrameGate` dropped the stale ones (§5.1 rule 4); a frame whose JSON has no `seq` and `display` or `plugin` is dropped.
- Render frames become view models in `NotchoHostKit`: `RenderFrame` reads the slots a frame names (`null` empties one, an unknown one is dropped; a tree that doesn't parse drops the frame, so the last good trees stay), and `RenderNode` each node with every prop read and its default applied (§10.5, §10.6), known among its siblings by its key, or by its position when it has none or shares it with a sibling (§10.2's production fallback). Colours are `NotchColor`s; `IconMap` maps icon names to SF Symbols from the generated `icons.json` the app bundles, a name it doesn't have drawing a placeholder. The notch is drawn in the dark appearance whatever the system's, the high-contrast dark one under Increase Contrast (`PanelAppearance`), and rows run right to left when the user's first preferred language is written that way, whatever languages the app is localised in.
- `NotchoHostKit.StackPlan` lays a `Stack` out as the simulator's flex box: as large as its children, with gaps of `spacing` between them; when no child grows (a `grow` above 0, or a `Spacer`), `between` spreads two or more with flexible gaps (so such a stack fills its axis), and the other `justify` values, with `align` across, place the children in a box larger than they need (`RenderNode.placement`, the frame's alignment; anything but a stack sits at the top start, as CSS puts a box's content). Each child fills the stack along it when it grows and across it under `align: stretch`. `NotchoViews`' SwiftUI views (`RenderViews.swift`) draw the plan with stacks of no spacing of their own, which mirror rows in right-to-left, each child by its `RenderNode.id`, so a change of spacing, justify or grow keeps every child's state; growing children share the free space equally, not yet by their `grow` ratio. Layout props apply as CSS's content box: `width` held between `minWidth` and `maxWidth` (which bound a node only without a `width`), `padding` outside it. The shared render corpus (`crates/notcho-protocol/tests/fixtures/render-corpus.json`) is checked as the view models and plans each tree maps to; each case's renderer-independent `expect` (structure, a root stack's props, its box, right-to-left) is checked against both NotchoHostKit and the simulator's renderer; and `RenderSnapshotTests` draws every tree with `NotchoViews.NodeView` in the notch's dark appearance, its controls drawn as a key window's (`controlActiveState` `.key`, so a primary button and a tint show their colour), with Increase Contrast and Reduce Transparency off for the test process whatever the system's (the high-contrast appearance draws the same pixels there: controls read Increase Contrast from the system), at 1× in a fixed box per slot (320 × 120 pt expanded, 84 × 32 pt compact) on black, with `en_US_POSIX` text, UTC and a fixed time (the `textFormatter` and `fixedNow` environment values), and compares each with its PNG in `__Snapshots__` for the macOS minor version it runs on (`macos-27-2-…`; each version rasterises text, SF Symbols and controls a little differently, so the dev Mac's set and the CI runner's are both kept, ADR 0015) with `swift-snapshot-testing` (pinned exactly; 99.5 % of pixels, each 98 % alike, for anti-aliasing between GPUs). A missing or changed image fails, so CI never records; `SNAPSHOT_TESTING_RECORD=all bun run test` re-records, the runner's set comes from the CI job's `swiftui-snapshot-failures` artifact, and the image diff is reviewed in the pull request; known differences are in `docs/parity.md`. A node's box style (`NotchoHostKit.BoxStyle`, the defaults resolved) is drawn around its padding box as the simulator's CSS draws it: the background in a `RoundedRectangle` (which clamps a radius above half the side to a capsule), clipped to it when the radius is above 0, the border as its `strokeBorder` (the simulator: an outline inset by its width, `overflow: hidden` when rounded), then the opacity. `Icon` draws its SF Symbol at its `size` in its colour (the primary colour when none). `Image` draws the pixels the core decoded for its plugin and `src` in its layout's box, fitted as `fit` says (`contain` letterboxes, `cover` crops) with the box's corners rounded by `radius`, as the simulator's `object-fit` does; unsized (no `width` or `height`) it takes its pixels' size and has none before they arrive, as an `<img>` does; until they arrive a sized one is a placeholder box with its `radius`, and a failed or refused image never sends any, so the placeholder stays (§10.5). The FFI's `Presenter.image` carries the pixels (width, height, RGBA bytes); `PresenterPort` makes the `CGImage` on the core's thread (pixels of the wrong size are logged and dropped) and keeps it in `NotchoHostKit.ImageStore` by plugin and `src`, where a newer image replaces the older. The store keeps the core's 24 MiB budget and evicts as the core's cache does, the least recently put or shown first (each render frame marks its `Image` sources shown, as the core's load does), since the core sends each image once; `ImageStore.forget(plugin:)` drops a plugin's images when the core forgets them (`Presenter::forget_images`, which `PresenterPort.forgetImages` carries out on the main actor after the images sent before it). Each slot's `PanelContent.owners` names whose images its tree draws. `Button`, `Toggle` (a switch), `Slider` and `TextField` (an AppKit field, which tells an IME composition's marked text from typing) are disabled without a handler (a `Button`'s and a `Slider`'s `color` is SwiftUI's `tint`, and a non-primary button's label colour), and keep the controlled-input rules (§10.5) in `NotchoHostKit.ControlInput`, as the simulator does: the plugin's value is drawn unless the control is held (dragged, composing) or the tree's revision isn't newer than its last sent event; a drag's `onChange` goes out on the trailing edge of 1/30 s with the latest value, and its end sends any change still waiting, then `onCommit`. Each event carries its plugin's latest revision (`PanelContent.revisions`, one per plugin on all its slots, as the simulator stamps it), so a newer frame with the same tree, or one that changed only another slot, redraws and reconciles. A revision not above the plugin's last starts a new run (a reload or restart counts again): its trees replace the old run's instead of merging into them, its slots are drawn afresh (`PanelContent.owners` names the plugin and run, the slot view's identity), so controls drop the old run's state; its images stay, since the core forgets them on unload and the new run's may already have arrived. `NotchoHostKit.TextFormatter` formats `Text.format` and `DateText` (each drawn in its style, weight and colour, `tabularDigits` as `monospacedDigit`) as the simulator's `Intl` does (numbers with 0–3 fraction digits, a percent's none and a currency's own unless given, halves rounded away from zero; a fractional `relative` value rounded to whole units; on macOS 14 a compact currency shows in full), in the locale and time zone the app passes, the system's, read again at each draw; `DateText.untilNextTick` says how long until the next wall-clock second boundary, or that the text no longer changes (a `time`, a missing `date`, a countdown at zero), and each tick reads the clock again, so a clock that jumps only moves the next boundary. The view also redraws at once when the system clock or time zone changes. `ProgressBar` and `ProgressRing` show their `fraction`, the value held within 0–1, or are indeterminate without one: the bar is the system's indeterminate bar and the ring spins a quarter arc (`ProgressRing.arc`), which holds still under Reduce Motion; a `List` scrolls vertically when its rows are taller than the space the panel gives it.
- Render frames reach the panels with the state frames: `NotchPanels` folds each plugin's trees per slot (a slot left out kept, `null` emptying it) and fills each notch with the trees its latest state frame's `visible` names, the compact owner's `compactLeading` and `compactTrailing` and the page's `expanded`, redrawing a notch only when what it shows changed. The views place the compact slots inside the shape left and right of the notch, inset 12 pt, and the expanded slot over the panel inset 16 × 24 pt, as the simulator does; the slots move with the shape, and the expanded content fades and scales in. The app bundles the generated `icons.json` for `IconMap`.
- `NotchoViews`: a second target of the `NotchoHostKit` package, with the renderer's SwiftUI views (`RenderViews.swift`, `TextViews.swift`, `ProgressViews.swift`: one view per component, and `SlotsView`, which places the slots), apart from the app target so the snapshot tests can draw them. It imports SwiftUI and AppKit (the text field is an `NSTextField`); raw view code only, its decisions in `NotchoHostKit`. The snapshot tests cover `ProgressViews.swift`; `RenderViews.swift` and `TextViews.swift` are allowlisted for what they can't reach (the slots' placement, controls' input, focus, ticks).
- `NotchoCoreFFI`: the UniFFI-generated Swift and the XCFramework, in a module of their own, compiled without default main-actor isolation and excluded from coverage as generated code. Its package's `NotchoHostPorts` target holds the host port classes (`PresenterPort`, `ClipboardPort`, `UrlOpenerPort`, `PrompterPort`, `NotifierPort`, and `SystemLog`, which writes the `LogPort`, and notices, to the system log and the log file): `nonisolated`, each call hops to the main actor through the main queue, so calls run in the order the core made them (separate `Task { @MainActor in … }`s aren't ordered), and the ports answer through a `CoreLink` that holds `Core` weakly. They work over `NotchoHostKit`'s system-service protocols (`TextPasteboard`, `URLOpening`, `NoticePosting`, `PermissionSheets`), with the decisions there: `HostEvents` writes the answers' JSON, `OpenableURL` opens `https:` and `mailto:` only again as defence in depth, `NoticeText` titles a notice by severity, and `PermissionPrompts` shows prompts one at a time in the order asked (an answer grants what was ticked of what was asked; cancelling declines the install; a dismissed prompt closes or leaves the queue, and `ModalTurns` keeps one dismissed before its alert's turn came from appearing). The prompt ticks only the preselected permissions. A frame without its header is logged and dropped.
- `NotchoHost` (app target): thin adapters for `NSPanel`, the event monitors, `NSScreen`, `NSPasteboard`, `NSWorkspace`, `SMAppService`, the notch's SwiftUI shape and panels (the components' views are `NotchoViews`'), the menu bar and settings. Each system API sits behind a protocol from `NotchoHostKit`. Its `AppDelegate` is the composition root: it starts the core with the app container's Application Support folder and the first display reported, connects the ports' `CoreLink` and sends `displaysChanged`; a core that can't start ends the app with an error.
- The Xcode project is generated: `hosts/macos/project.yml` is an XcodeGen spec, and `xcodegen generate` writes `notcho.xcodeproj`, which git ignores. The app target is Swift 6 with complete strict concurrency, warnings as errors and main-actor default isolation; it depends on the `NotchoHostKit` package (its `NotchoHostKit` and `NotchoViews` products) and the `NotchoCoreFFI` package and is an `LSUIElement` app (no Dock icon). `hosts/macos/smoke.sh` builds it with `xcodebuild` and checks that it launches, reaches the core and keeps running; CI runs it on macOS. Every Swift file in the repository is formatted and linted, the app's included; generated code opts out with a `.swift-format-ignore`.

### 15.2 Window

- A borderless, non-activating `NSPanel` at `.statusBar` level. It joins all spaces, is full-screen auxiliary and ignores the window cycle. No shadow, transparent background, forced dark appearance.
- The panel covers the largest possible expanded frame. The visible notch is a SwiftUI shape inside it. `NotchoHostKit.NotchPanels` places one panel on each display the core sends state frames for: a strip across the top of the display, its full width and 424 pt tall (the largest expanded panel and its largest shadow), or the display's height when that is less. The shape is the frame's, display-local, with the compact radii or, opening and open, the expanded ones (`NotchShape.outline` is what is filled); a hidden notch, or a display that isn't reported (§15.3), hides its panel. Every screen-parameter change places each panel again. The optional hide-from-sharing setting makes the panels' `sharingType` `.none`.
- Click-through: the panel ignores mouse events everywhere outside the current shape. It ignores them by default. Global and local `mouseMoved`/`leftMouseDragged` monitors drive both click-through and hover: `NotchoHostKit` decides from the pointer and the shape the notch is moving to, and the adapter flips `ignoresMouseEvents` only when the answer changes. The decision runs again whenever the shape changes. `NotchoHostKit.Mouse` takes each move, drag and left press in AppKit's global space and finds the screen under it (half-open with the top edge in, so a pointer pushed against the menu bar is on its notch); `NotchPanels` reports each shape it draws, and none once hidden. Coming onto a shape sends `enter`, leaving it `exit`; on the shape each move is a `move` and a press a `click` on that notch, display-local; a press anywhere else is a `clickOutside` for every notch drawn. Transparent pixels and a hit-test override both block clicks to the windows underneath ([ADR 0002](docs/adr/0002-click-through-with-a-global-mouse-monitor.md)). Fast move-and-click sequences are tested.
- Keyboard: the panel becomes key only when opened by the hotkey, when the user clicks inside it, or when a `TextField` is focused. The core decides the first two (its state frame says the panel is focused); a focused `TextField` makes the panel key and is reported as `Focus(true)`. The field says when it takes focus (`Keyboard.textField(focused:display:)`), and when editing ends. Collapsing resigns key status and gives the keyboard back to the app that had it; another app taking it is reported as `Focus(false)`. While the panel is key, keys go to the core as `Key` events (Esc, arrows for pages, Return, characters), except Tab, which moves focus between controls in tree order; a focused `TextField` keeps every key but Esc (`NotchoHostKit.KeyFocus`). `NotchoHostKit.Keyboard` keeps a `KeyFocus` per display's panel, fed by its state frames (open while expanding or expanded, and `focused`) and by the system taking key status; the panel offers each key press to it before its views, read as the protocol's `Key` from the key code and the characters typed (`HostKey(keyCode:characters:)`), and a key the core doesn't know stays with the views. A click makes the panel key on its own only for a control that types (`becomesKeyOnlyIfNeeded`).
- Global hotkey via Carbon `RegisterEventHotKey`, which works in the App Sandbox without Accessibility permission. The default is `⌃⌥N`. It's configurable: a combination needs `⌃` or `⌘` (alone or with `⌥`/`⇧`), or a function key. Conflicts are reported from our own registrations and from the system's enabled shortcuts (`CopySymbolicHotKeys`); other apps' hotkeys can't be detected ([ADR 0007](docs/adr/0007-global-hotkey-with-carbon-in-the-sandbox.md)). `NotchoHostKit.HostSettings` reads the `hotkey` and `hideFromSharing` settings from what the `SettingsObserver` reports (a `null` or missing hotkey, or one with a key the host can't register, is none), and `HostSettingsApplier` hands each on at first and then only when it changes, so an unchanged hotkey isn't registered or reported again. `NotchoHostKit.Hotkeys` reads the `hotkey` setting into Carbon's key code (ANSI positions) and modifiers, unregisters the old hotkey before setting a new one (and at quit), checks the rules and then the system's shortcuts before calling Carbon, so a taken hotkey is never registered, and the app tells the user of a conflict in a warning notice. A press sends `Hotkey` with the display under the pointer.
- An optional setting hides the notch from screen recordings and screen sharing.

### 15.3 Geometry

- **Physical notch:** taken from `safeAreaInsets.top`, `auxiliaryTopLeftArea` and `auxiliaryTopRightArea`: as tall as the inset, starting where the left area ends and as wide as what the two areas leave, so asymmetric areas place it off-centre. Recomputed on every screen-parameter change, including resolution modes such as "More Space". A display with no top inset, without both areas, or with values the core would refuse (§6.1) has no notch.
- **No notch:** an island of 200 × 32 pt at the top centre.
- **Display choice:** the built-in display by default, or the main display, a specific display stored by UUID, or **all displays** (one notch per display showing the same compact content; only the one the user hovers, clicks or summons with the hotkey on the active display expands; the hotkey closes an open panel first, and a hotkey from a display without a notch opens the first one). If the chosen display disappears (clamshell mode, unplugged), the notch falls back to the main display. Every screen-parameter change re-runs the layout, so notches stay centred when displays are added, removed or rearranged. Mirrored displays show one notch. Sidecar displays are ignored. The core makes the choice and the fallback (`state::notch_displays`); the host only reports the connected screens as `DisplayInfo`, in NSScreen order, leaving out Sidecar and every screen that mirrors another, each with its `CGDisplay` UUID, its frame flipped into the top-left global space (the primary is the screen at AppKit's origin), its notch, and the menu bar height read from the visible frame, kept between 0 and the display's height. The same choice is available to plugin developers in the simulator (§16) and in `notcho dev`.

### 15.4 System integration

- Sleep and wake, screen lock and unlock, clock and time-zone changes, and full-screen changes are all forwarded as `SystemEvent`s. `NotchoHostKit.SystemMonitor` decides what to send: sleep, wake, lock, unlock and clock changes at once; on a screen-parameter change, `displaysChanged` when the reported displays changed; and `fullScreenChanged` per reported display only when its state changes (a display that goes is forgotten). The app only observes the notifications (`NSWorkspace`'s sleep, wake, space and activation ones, the distributed `com.apple.screenIsLocked`/`screenIsUnlocked`, and the clock, time-zone and screen-parameter ones) and reads the screens and the window list.
- Full-screen detection: a display is in full screen when an on-screen, layer-0 window owned by neither notcho nor the Window Server covers its whole frame (`CGWindowListCopyWindowInfo`, no extra permissions); `NotchoHostKit.FullScreen` decides from the window list (CoreGraphics' top-left space) and the screens flipped into it, so a window 1 pt short or a zoomed one doesn't count. It is re-checked on space changes, app activation and screen-parameter changes, without polling. The "hide in full screen" setting is on by default ([ADR 0003](docs/adr/0003-full-screen-detection-from-window-bounds.md)).
- App Nap is not prevented: spike S-3 saw no throttling, and overdue timers fire on wake anyway ([ADR 0004](docs/adr/0004-timers-across-sleep-and-app-nap.md)).

### 15.5 Shape and animation

- The shape has concave top corners that join the screen edge and rounded bottom corners, matching the hardware notch. The state frame's `frame` is the shape's body: the bottom radius rounds its corners inside it (at most half its width and the height the top radius leaves of its sides), and the top radius adds a concave ear outside each top corner, so the body still covers the physical notch (at most the body's height). `NotchoHostKit.NotchShape` defines it once for drawing and hit testing; hit testing is half-open like `Rect::contains`, and points exactly on an arc are inside. `ClickThrough` keeps the last pointer location and each panel's target shape and reports only the panels the pointer came onto or left.
- Springs come from the core's state frame. `NotchoHostKit.StateFrame` reads the look from it (`NotchLook`): the shape with the compact radii, or the expanded ones while opening and open; the background and border colour (`NotchColor`: hex as RGBA, a semantic name mapped to the system colour by the app, an unknown one black); the border; the shadow, under the expanded panel only; and how to get there: `none` jumps, `spring` animates the shape's frame and both radii together with SwiftUI's spring of that response and damping fraction, and `crossFade` jumps and fades over 150 ms. The shape's path geometry per state, on notch and island displays, is tested in `NotchoHostKit` in place of snapshot images. The compact slots' trees sit in the boxes `NotchoHostKit.CompactSlots` places beside the display's notch (or the 200 × 32 pt island, centred in the shape): as tall as the notch, 12 pt in from the shape's outer edges, so at peek they widen by 4 pt but stay the notch's height; each tree is vertically centred, keeps its outer edge and is clipped to its box, so content wider than its slot is cut at the notch and taller content at the notch's bottom. Expanded content cross-fades and scales in from the notch (only fades under Reduce Motion) over 250 ms when the expanded slot shows another owner (it opens, closes, turns to another page or a new run, `PanelContent.expandedTransitions`); a newer tree of the same owner redraws without animating. The slots draw their controls active (`controlActiveState` `key`) whether or not the panel is key, since it becomes key only once clicked and the open notch is the user's focus, so a primary button and a tint never fall back to the inactive grey.
- Target: no dropped frames at 120 Hz on ProMotion displays.
- Reduce Motion and Increase Contrast are respected. The app sends `appearanceChanged` (Reduce Motion, Increase Contrast, the BCP 47 locale and whether it is right-to-left, by the renderer's rule: the user's first preferred language) at launch and whenever one of them changes; with Reduce Motion on, the core's frames ask for `crossFade`. The host applies Increase Contrast itself where it draws; the core ignores Increase Contrast, the locale and the layout direction for now (the host formats text in the system locale and mirrors `row`, §10.5, §10.6). A frame that arrives mid-spring retargets from where the shape is, keeping its velocity, and a look that changes mid-animation (colours, border, shadow) moves with the shape in the same animation.

### 15.6 App shell

- Menu bar item: one toggle per plugin, Settings…, Install Plugin…, Developer Mode, Quit.
- Settings → General: display, hotkey (recorded, a conflict shown before it is sent), compact width, hide in full screen, hide from screen sharing, launch at login (the system's login item, `SMAppService`, shown as it actually is: the user can turn it off in System Settings).
- Settings → Plugins: list, enable or disable, permissions, priority order (drag to reorder), uninstall, last error with Re-enable. It shows the `PluginsObserver` list (§14.1) as the core last reported it, highest priority first; a list that doesn't parse is logged and dropped. A drag shows the new order at once and sends the whole `priorityOrder`; each permission is a checkbox over the requested set, ticked when granted, and a change sends `grant` with the whole set; uninstall asks for confirmation first, and the question goes away if the plugin does. The core reports the list again after each change, and the menu bar's toggles read the same list.
- Settings → Developer: developer connection on or off, approved sessions, Reveal Logs. The toggle sends the `developerConnection` setting, and the connection listens while the core reports it on (so the menu bar's Developer Mode drives it too); when it turns off, every session is disconnected and any waiting for approval is dropped. A session's first load of each plugin asks the user to allow or deny that plugin, naming its id and name, the earliest first, opening Settings on Developer when it isn't in front, and one asking while the connection is off is denied; approved plugins are listed with their session, each with Disconnect (which closes the whole session), until it ends. Reveal Logs selects the log file in Finder (`NotchoHostKit.Logs.reveal`), or, while there is none (the folder can't be written), opens Console, which has the system log under the app's subsystem (§14.1). The pane's decisions are `NotchoHostKit.DeveloperSettingsModel`, over a `DeveloperConnection` port for the listener of §13.4.
- The settings service (`notcho-core::services::settings`) types these over the settings file (§21): `display` (`"builtIn"`, the default, `"main"`, `"all"` or `{ "id": "<display UUID>" }`), `hotkey` (`{ "key", "modifiers" }`, modifiers from `control`, `option`, `shift`, `command`; a letter or digit with `control` or `command`, or F1–F20 with any; default `⌃⌥N`), `compactWidth` (24–120 pt, default 120), `hideInFullScreen` (default on), `hideFromSharing` (default off), `priorityOrder` (distinct, non-empty plugin ids) and `appearance` (the user's partial look, §9.1, clamped where it is applied as a plugin's is); `Setting::parse(key, value)` reads one, as stored or as a host sends a change (`developerConnection` too), and refuses an unknown key. Enabled plugins are the registry's (§13.2), which Settings → Plugins reads and writes; an `enabledPlugins` list an earlier build stored is handed over once at start (`take_legacy_enabled`, for `Registry::enable` before the first launch, unknown ids and ones past the cap skipped) and dropped from the file at the next save. A stored value of the wrong type or out of range falls back to its default with a warning notice; a change that is out of range is refused. A change is applied live (the service hands it back for the core to pass on, and the host hears every setting again through the `SettingsObserver`, §14.1) and saved at once, unless the file is read-only (newer, or unreadable: the defaults apply and an error notice says why). The developer connection is a setting too, but never stored, so it is off at every start (§13.4).
- Notices (install results and refusals, errors, warnings: the `Notifier` port's, and the app shell's own) are never silent. `NotchoHostKit.Notices` writes each to the system log under the app's subsystem (the plugin's category when it is about one, else `notices`; errors at error level) and to the log file (§14.1), then posts it as a user notification when the user allows them, or else shows it in an alert, asking for notifications while the user hasn't answered so later notices can be notifications. Notices are routed in the order posted, one authorization asked at a time, since the system may answer out of order; alerts show one at a time in that order, and those posted before launch finishes (a package double-clicked to launch the app) show once it has.
- The app's version (`CFBundleShortVersionString`, which the core checks `engines.notcho` against) is the version in development, `1.0.0` until 1.0 ships, as the dev host's is, so a new project's `^1.0.0` installs in a build from the repository; the release pipeline sets the released one ([ADR 0013](docs/adr/0013-dev-builds-identify-as-the-version-in-development.md)).
- Install by double-clicking a `.notchoplugin` (the app declares the type, `dev.notchonotcho.notchoplugin`, and owns it), dragging it onto the menu bar item (a drag is accepted when it carries one), or using Install Plugin… (several may be chosen). `NotchoHostKit.PackageOpener` installs each in the order opened; one opened at launch waits for the core. A file that isn't a `.notchoplugin`, or one the core refuses at once (it can't be opened), is an error notice naming the file; a corrupt package is the core's own error notice. Each install's permission prompt is shown once those before it are answered (`PermissionPrompts`): cancelling declines that install, and a prompt the core cancels after 10 minutes closes. An update's prompt names the version it replaces and pre-ticks the previous grants; a downgrade's confirming button stays disabled until the user ticks "Install the older version anyway" (`PermissionSheet.acknowledgement`).
- Focus is bundled and enabled on first launch. A one-screen onboarding is shown on first launch.
- Focus (`examples/focus`) keeps its timer as pure functions of the state and the wall-clock time (`src/timer.ts`): work sessions of 25 minutes, then a 5-minute break, or a 15-minute one after every fourth (`cycle` counts work sessions since the last long one), the lengths the user's (below); start (which also resumes), pause, skip and reset. A running phase is an end timestamp, never a count of ticks; a stopped one keeps the milliseconds left, so a pause with less than a second left resumes that remainder. A phase that ends (or is skipped) leaves the next one stopped; pausing at or after the end finishes the phase instead. The timer is a `persistedStore` (permission `storage`), so a reload or restart resumes the session, and a stored value the model couldn't have made starts over. `src/session.ts` brings it up to date before every action and, while it runs, reads the wall clock at least every second on a `setTimeout`: the end is a wall-clock time, as the countdown shows it and as storage keeps it across restarts, so moving the clock moves the end with the countdown (forward past it ends the phase within a second), and a sleep across the end completes it on wake, when the overdue timer fires. Its views follow the approved design (NOT-155): beside the notch the phase's icon (a pause glyph while paused) and the time left, the slots claimed with `setActive` only while a session runs or is paused, or is done; the panel a `ProgressRing` of the fraction left with the countdown, the phase's title, four dots (`circle-filled` and `circle` icons) for the sessions before the long break, a primary Start / Pause / Resume tinted in the phase's colour and plain Skip and Reset; the countdown in the ring looks the same running (a `DateText`) as stopped (a `Text`): large, semibold, in the phase's colour, with tabular digits, and a gear opening `Slider`s for the three lengths, in whole minutes (focus 5–60, short break 1–30, long break 5–45). The lengths are a parameter of the model and a `persistedStore` of their own, each stored length checked on its own (`src/settings.ts`: one out of its range, not whole minutes or not a number takes its default). Each timer keeps the length it was made with, so a new length applies to the next phase only: a running phase keeps its end and a paused one its time left (and stays paused), while a phase not started yet takes it at once. A stored timer without a length (an earlier version's) starts over. Each phase has its own colour, icon and title, so colour is never the only signal; what they show (`src/display.ts`) is pure and unit tested. A phase that runs out on its own (the session's check finds it at its end, not a skip, reset or other action) alerts: Focus has category `alert` and permission `notch.alert`, and asks `notch.expand({ duration: 8000 })`. It is then done until the user acts (a `persistedStore`, so it survives a restart): the panel's title says what ran out ("Focus done · 1 of 4", "Break done") over a primary Start break or Start focus, which starts the next phase, and a plain Not now, which leaves it waiting and collapses the panel; beside the notch a `check-circle` and "Done" in the next phase's colour. Whether the core shows the alert, queues it behind an open panel, refuses it (30 s since the last) or lets it expire after 60 s, the done state stays beside the notch, so nothing is lost; a refused grant is the same.
- Host UI strings are in English for 1.0 and stored in String Catalogs, so they can be translated later: the app's `Localizable.xcstrings`, and a `Resources/Localizable.xcstrings` in `NotchoHostKit` and in `NotchoHostPorts`, looked up with `String(localized:bundle: .module)`; each key is the English text. The app's Info.plist text (its display name, and the `.notchoplugin` type's name Finder shows) is in its `InfoPlist.xcstrings`, keyed as Xcode does: a bundle key by its name, a type's name by its English text. Text plugins supply (names, notices, their trees) and the core's messages are shown as they come, never looked up. The `strings` check (`bun run check`) keeps it so: in the host's Swift sources, a literal that reads as prose must be one SwiftUI or `String(localized:)` localizes, unless its line (or the one above) says `// not localized: <why>` (logs, folder names); each localized literal and each catalog key match one to one, as do the Info.plist text in `project.yml` and the keys of `InfoPlist.xcstrings`; and every key has an English value.
- The brand is written “notcho”, lowercase, wherever a user reads it, even at the start of a sentence: the app is `notcho.app` (its XcodeGen project, target and scheme are `notcho`; its display name “notcho”, its file type a “notcho plugin”), while the bundle id, the `@notcho` scope, crate names, environment variables and identifiers a language capitalizes (`NotchoHostKit`) keep their form. The `brand` check (`bun run check`, and the pre-commit hook on staged files) fails on the capitalized brand as a word of its own in any file git tracks, binary files and its own source and test excepted ([ADR 0018](docs/adr/0018-the-brand-is-lowercase-notcho.md)).

### 15.7 Requirements

macOS 14 or later, Apple silicon and Intel (universal binary).

---

## 16. Simulator

- `notcho dev` runs the `notcho` binary (real core + sandbox) and serves the simulator UI in the browser on macOS, Windows and Linux.
- **Dev host** (`notcho-dev-host`, the `notcho-dev-host` crate, until the `notcho` binary gains the subcommand): `notcho-dev-host --ui <folder> [--port <n>]`, with an optional token of 32 hex digits in `NOTCHO_DEV_TOKEN` (not on the command line, which other users can read in the process list), runs the real core (the `Driver`, in-memory registry, settings and storage) and sandbox behind the devserver, which takes every host port; the core is told of one display, a 14" MacBook Pro, until the simulator sends its own. It prints `dev.ready` `{ url, port, token }` on stdout (a fresh token when none is given), then reads `dev.load` envelopes (§14.2, the test host's payload plus images: `{ manifest, bundle, sourceMap?, assets? }`, `assets` mapping each package image's path to its bytes in base64; not base64 is an `invalid-payload`), one per line on stdin: each grants every permission the manifest declares (the simulator auto-grants, §13.4) and side-loads the plugin, or reloads it when its id is loaded already, and is answered with a `dev.load` of the same id or an `error` `load-refused` naming it; any other line is answered with an `error`. When stdin closes it answers what is queued and exits 0; a wrong command line exits 2; once the core stops for good (§5.1, a fourth crash within 60 s), the next `dev.load` makes it exit 1, so `notcho dev` restarts it. After a crash the rebuilt core side-loads again the latest code of each plugin side-loaded so far (not one whose load crashed the core), before any `dev.load` that waited; a plugin that crashes the core each time it loads stops the core that way. Logs from `info` up go to stderr, one line each; every record about a plugin, `debug` included, also reaches the tab as `plugin.log` (`{ plugin, level, message }`), bounded like the console (§13.2): each cut to 8 KB, at most 100 a second per plugin, the rest counted in a `warn` line once the next second's first record arrives, or at once when the plugin unloads. Crashes and failed jobs reach it as `host.notice`s, so the dev host sends no `plugin.error`. It tells the tab `plugin.loaded` `{ plugin, version }` when a plugin's bundle has run and it joins the stage, before its first frame, and `plugin.unloaded` `{ plugin }` when it leaves the stage (unloaded, crashed, or the old copy of a hot reload, which sends both), so the tab drops the trees of a copy that stopped.
- **Devserver** (`notcho-devserver`): listens on `127.0.0.1` only, on the port asked for or, when that is taken, one the OS picks, and prints `http://127.0.0.1:<port>/?token=<token>` (a fresh 128-bit hex token). A connection that hasn't sent its request head within 5 s is closed. Every request needs a `Host` of `127.0.0.1:<port>` or `localhost:<port>` (403 otherwise, which stops DNS rebinding). `GET /` and the UI's files are served from the built UI folder (plain path segments only; nothing outside it, nothing percent-decoded). The socket is `GET /ws?token=<token>` and also needs an `Origin` of `http://127.0.0.1:<port>` or `http://localhost:<port>`; a missing or foreign `Origin` is 403 and a wrong or missing token 401 (compared in constant time). The socket speaks §14.2 as JSON text messages: `hello` is answered, `host.event`s go to the core, and the core's state and render frames go out as `state.frame` and `render.frame` (the `Presenter` port), and the other host ports' calls as `clipboard.read`, `clipboard.write`, `url.open`, `permission.prompt`, `permission.dismiss` and `host.notice`; a binary message is `malformed`. A tab that connects or takes over is sent the current picture first: each display's latest state frame and each loaded plugin's render frames folded into one (a plugin's trees are dropped when it loads again or unloads). A permission prompt stays open until the tab answers or declines it or the core dismisses it, and every open prompt is sent to a tab that connects or takes over, so a prompt made while no tab is open waits for one (it is never auto-granted). Other message types are logged and ignored. One tab is drawn into at a time: a second tab takes over, and the first is closed with the reason "another tab took over". Decoded image pixels the core hands the devserver are re-encoded as PNG and served at `GET /images/<n>.png?token=<token>` (the token is required; 401 without it, 404 for a number no longer offered), announced with `image.ready`; a newer image of the same plugin and source replaces the older one, a plugin's images are no longer offered once the core forgets them (`Presenter::forget_images`; the tab already dropped them with the plugin on `plugin.unloaded`, so no message is sent), and a tab that connects gets every image still offered. The simulator answers `clipboard.read` from a simulated clipboard that `clipboard.write` sets (kept across re-syncs), shows each prompt with Allow (grants every permission asked) and Deny (declines the install, as Cancel does on macOS), and lists the latest 200 notices and URLs plugins opened (as links, since a browser blocks a tab opened without a click).
- **Simulator client** (`apps/simulator`): the UI says `hello` with the versions it speaks and is connected once the devserver's `hello` shares one; a `hello` without one, or an `error` `no-common-version`, is final (no reconnect). When the socket drops (the devserver restarted, say) the last picture stays up and it reconnects after 250 ms, 500 ms, 1 s, 2 s, then every 5 s, starting over after a successful `hello`. Each new connection starts from an empty picture, since a restarted core numbers frames from 1 again; the devserver's side sends the current state and the trees of the plugins still loaded to a tab that connects. Frames not newer than the last applied one of their stream (state per display, render per plugin) are dropped, so frames out of order never undo newer ones; render frames fold as §10.1 says, and `plugin.loaded` starts a plugin with no trees. After ten attempts in a row without a `hello` (about 40 s) it gives up as unreachable: a browser can't tell a refused socket (a wrong token, or a devserver restarted with a new one) from one nobody listens on. A URL without a token doesn't connect at all. Either way the page says to open the address `notcho dev` printed.
- **Page** (`apps/simulator/index.html`, `src/main.ts`, `src/page.ts`, `src/style.css`): `main.ts` is the composition root, wiring the browser's `WebSocket`, `setTimeout`, `requestAnimationFrame`, `Date.now` and `navigator.language` into the client, the store and the page; the socket is `ws://<host>/ws?token=<token from the URL>`. The page draws a notch per display at its state frame's shape and, in its `compactLeading`, `compactTrailing` and `expanded` slots, the trees of the plugins the frame's `visible` names, one renderer per slot; a plugin not loaded, or with no tree for the slot, leaves it empty. The stylesheet sets the `--notcho-<colour>` variables, the text styles, the `[data-lines]` clamp, the compact slots clipped to their boxes (§10.5), the spinning indeterminate ring and the dark notch, whose content cross-fades and scales in from it (§15.5). `bun run --cwd apps/simulator build` writes the page to `apps/simulator/dist`, the folder the devserver serves. The list of notices is the page's console: with the latest 200 notices it lists plugin loads (`plugin.loaded`), console lines (`plugin.log`; `debug` and `info` as info, `warn` as a warning) and errors (`plugin.error`). The devserver doesn't send `plugin.log` or `plugin.error` to the tab yet (NOT-259); plugin errors reach it as `error` notices.
- It renders trees with web components that follow §10.6. Snapshot parity with the SwiftUI renderer is checked against a shared fixture corpus (§17).
- **Web renderer** (`apps/simulator/src/render`): one registry entry per component (§10.4). Elements are patched in place while a node's type and key stay the same at its position, so controls keep focus and drags (children are matched by position). Layout props become inline styles; `Stack` is a flex box, `Overlay` a one-cell grid aligned by logical edges, and the slot's root takes `dir="rtl"` for a right-to-left locale, which mirrors rows and `start`/`end`. Semantic colours are the CSS variables `--notcho-<name>`; hex values are used as they are. Controlled inputs: a plugin's value is applied unless the tree's revision is not newer than the control's last sent event, and never while a `Slider` is dragged; `Slider.onChange` goes out at most every 1000/30 ms with the latest value, and any pending change is flushed before `onCommit` at the end of a drag; `TextField` sends `onChange` per input except during IME composition (then once at its end) and `onSubmit` on Enter outside composition; a control without the handler is disabled; a `Button`'s `color` is a primary button's background and another's text colour, a `Slider`'s its `accent-color`. `Text` and `DateText` take a `text-<style>` class, their weight and colour inline, and `font-variant-numeric: tabular-nums` for `tabularDigits`. `DateText` is redrawn on each wall-clock second boundary while any is drawn, until every one is a finished countdown; a timer shows `M:SS`, or `H:MM:SS` from an hour, a countdown rounding up so it reads 0:00 only once it has ended; `relative` uses seconds under a minute, minutes under an hour, hours under a day, then days. Icons are drawn by name (`data-icon`) as the Lucide glyph `generated/icons.json` maps the name to (the same list the Mac app maps to SF Symbols), stroked in the current colour (`circle-filled` also filled with it); a name outside the list draws nothing. `Image` is an `<img>` (empty `alt`) in its box with its `fit` and radius, whose `src` is the URL `image.ready` gave for its plugin and source; until then, and for good if the image failed, it is a sized placeholder. Two nodes with the same source share the URL.
- **Notch shape and animation** (`apps/simulator/src/notch`): the shape is the state frame's `frame` (the core has already applied the plugin's `compactSize`/`expandedSize` and position) with the appearance's expanded corners from `expanding` to `expanded` and its compact ones otherwise, falling back to the host defaults (top 8 and bottom 14 compact, top 14 and bottom 32 expanded). Its path has concave top corners curving out to the screen edge and rounded bottom corners; the top radius is at most the height, the bottom one at most half the width and what the top curve leaves. The first frame and `none` jump; `crossFade` (Reduce Motion) jumps and fades over 150 ms; `spring` moves each of the six values (x, y, width, height and the two radii) as a damped oscillator with stiffness (2π / response)² and damping 4πζ / response, so it settles when the core's settle time says. A new target mid-spring keeps each value's velocity. A frame counts as at most 1/30 s, so a stalled tab doesn't leap, and slow motion divides time by its factor (fades included). A value within 0.1 pt of its target and slower than 0.1 pt/s has settled and snaps to it.
- **Controls:** display presets (MacBook Air 13"/15", MacBook Pro 14"/16", 27" without notch, 1080p at 1× and 2×), multiple displays, pointer, hotkey, focus, sleep/wake, full screen, Reduce Motion, right-to-left layout, wallpaper light/dark (the notch stays dark), and slow motion. (`src/controls.ts`, `src/displays.ts`): the page starts on one 14" MacBook Pro and draws each display as a screen at its bounds; displays sit side by side from the left, top-aligned, each with an id of its own that a preset change keeps (so an open panel stays open and the core re-lays it out), and only the first laptop is built in. Each change goes to the core as the host event a Mac sends (`displaysChanged`, `system` sleep, wake and full screen per display, `hotkey` on a display, `focus`, `appearanceChanged` with the browser's locale), and every successful `hello` sends the whole setup again, since the core may have restarted. The pointer over a notch is `enter`, `move`, `click` and `exit` in its display's own points (a press on a plugin's control is also a click, as on a Mac); a press on a screen off every notch is a `clickOutside` for each notch drawn. Right-to-left mirrors the slots, slow motion runs animations 10 times slower, and the wallpaper is the page's own.
- **Panels:**
  - State and an event log with time travel (`src/panels.ts`, drawn only while open): the state is each display's notch (state, frame, visible plugins) and each plugin's trees as JSON; the log lists the latest 200 messages that changed the picture, each with its time and the plugin or display it is about, and kept across a re-sync. Choosing one shows the picture right after it (a plugin not yet loaded then is not drawn) and holds it while messages keep arriving, its notches taking no input, until Live.
  - Tree inspector.
  - **Arbitration**: why a plugin did or didn't get the notch, why an alert was refused.
  - Storage editor, permission toggles, console with source-mapped stacks.
  - Network log.
- **Multiple plugins:** `notcho dev . ../other` loads several plugins. Built-in fixture plugins can be added to test priority and alerts (`notcho dev --fixtures`).
- **Hot reload:** rebuilds and reloads on save. Stores with a `key` keep their value; persisted storage is kept.
- **`notcho dev [paths...]`** loads the projects the paths are in (a path that doesn't exist, or isn't in a project, exits 1), else the working directory's; `--fixtures` adds the fixture plugins bundled with the CLI in `packages/cli/fixtures` (`dev.notcho.fixture.compact`, an on-demand `progress` plugin that asks to be active as it loads; `.alert`, an `alert` that expands the notch as it loads and on a button; `.persistent`, a `persistent` `ambient` one), built, watched and reloaded after a dev-host restart like any other, except that they build into a new folder in the OS's temporary folder for each run (the CLI's install folder may be read-only, and two runs at once mustn't share builds), which the run removes when it ends; a project named twice loads once, and two projects with the same id (a fixture's included) exit 1. It needs the built simulator UI (`NOTCHO_SIMULATOR_UI`, else `apps/simulator/dist`) and starts `notcho-dev-host` (`NOTCHO_DEV_HOST`, else on the `PATH`). It builds each project as `notcho build` does, starts the dev host, prints the simulator's URL and opens it in the browser (`open`, `cmd /c start`, `xdg-open`) unless there is none to open (`CI` is set, or Linux without `DISPLAY` or `WAYLAND_DISPLAY`), then side-loads every project that built, with the images under its `assets/` that `notcho pack` would package (each one left out is reported as `not loaded`), so a reload sends changed images too. A change under a project, other than in `dist/`, `node_modules/` and hidden folders, rebuilds it once the changes have been quiet for 100 ms (once more if files changed during the build) and reloads it if it built; a failed build is reported and the running version stays. A dev host that stops is restarted on the same port and token, so an open tab reconnects, and the plugins load again; after three stops in a row without becoming ready, or if it can't be started (reported once, though Node then also reports its close), `notcho dev` exits 1 at once, saying how to get it: on the `PATH` or in `NOTCHO_DEV_HOST`, naming the path when `NOTCHO_DEV_HOST` is set, and in a checkout `cargo build --release -p notcho-dev-host`. Ctrl-C stops watching, closes the dev host's input and exits 0 once it has stopped.
- **Error overlay:** plugin errors show over the simulator with a source-mapped stack and the component path. Each plugin's latest error (an `error` notice about it, or a `plugin.error`) is a card: its first line over the rest, the stack the sandbox already source-mapped (§13.2). Dismiss hides them all; the next error shows again. A re-sync clears them. (The component path isn't in an error's text yet: NOT-307.)

---

## 17. Testing

| Layer                         | How                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | Gate                                                                        |
| ----------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------- |
| Rust core, protocol, sandbox  | `cargo test`, table tests, `proptest`, contract tests per port                                                                                                                                                                                                                                                                                                                                                                                                                                               | 100 % line + branch                                                         |
| Concurrency                   | Deterministic actor tests with fakes. A deadlock test with a blocking fake host. `loom` models of the inbox (`notcho-core/src/inbox.rs`) try every interleaving of two producers and one consumer; `bun run test` runs them with `--cfg loom`. `Sequencer` and `FrameGate` take `&mut self`, so the compiler rules out races there.                                                                                                                                                                          | Pass                                                                        |
| Fuzzing                       | `cargo-fuzz` (`fuzz/`, its own workspace: it needs nightly) on the tree validator, manifest validator, zip reader and envelope parser, seeded from the conformance fixtures; no allocation may exceed 64 MB, so the zip reader stays near its 50 MB bound                                                                                                                                                                                                                                                    | Nightly, 10 min each, no crashes                                            |
| Mutation                      | `cargo-mutants` on core logic, Stryker on SDK runtime                                                                                                                                                                                                                                                                                                                                                                                                                                                        | Nightly, score ≥ 90 %                                                       |
| SDK                           | Vitest on the JSX runtime, hooks and stores. The same suite also runs inside QuickJS.                                                                                                                                                                                                                                                                                                                                                                                                                        | 100 % line + branch                                                         |
| Plugins (`@notcho/test`)      | Runs against the real core + sandbox through `notcho test-host` over stdio, with virtual time                                                                                                                                                                                                                                                                                                                                                                                                                | —                                                                           |
| Example plugins (`examples/`) | `bun run verify-gates` builds, lints, runs `notcho test`, validates and packs each one; logic kept out of the sandbox entry (Focus's model) has Vitest tests in the plugin's `test/` folder, which coverage and Stryker measure                                                                                                                                                                                                                                                                              | Pass; sandbox code allowlisted                                              |
| Simulator                     | Vitest for logic; Playwright for flows and visual snapshots                                                                                                                                                                                                                                                                                                                                                                                                                                                  | 100 % on logic modules                                                      |
| Renderer parity               | One fixture corpus of trees (`render-corpus.json`) → both renderers checked against its `expect`; web snapshots (Playwright) and SwiftUI snapshots (`swift-snapshot-testing`)                                                                                                                                                                                                                                                                                                                                | Diffs reviewed                                                              |
| Protocol compatibility        | One corpus of what a newer 1.x peer or SDK sends (`future-sdk.json`: `hello` versions, unknown messages and host events, a newer envelope version, a frame with unknown components, props, fields, handlers and slots, a newer manifest) → `notcho-protocol`, the simulator and `@notcho/test` checked against its `expect`; and one of what a newer core gives an older bundle (`future-host.json`, §21) → `@notcho/sdk`, the sandbox and `notcho-protocol`                                                 |
| macOS `NotchoHostKit`         | Swift Testing, with fixture displays (CI runners have no notch)                                                                                                                                                                                                                                                                                                                                                                                                                                              | 100 % line                                                                  |
| macOS adapters                | Snapshot tests + manual QA checklist on hardware                                                                                                                                                                                                                                                                                                                                                                                                                                                             | Allowlisted                                                                 |
| Security suite                | Plugin escape attempts (§13), zip attacks, fetch attacks, dev-socket attacks; each §13 attack and its tests are listed in [docs/security-tests.md](docs/security-tests.md), which a test keeps current                                                                                                                                                                                                                                                                                                       | Pass                                                                        |
| Performance                   | Benchmarks in release builds (§20), in CI's `bench` job on every pull request. The budget gate for core event → host frame lives there, not in a test: tests run unoptimised, under coverage and in parallel on three OSes, where a millisecond budget means nothing or flakes. The bench measures p99 over 1,000 paced presses on the app's own composition and passes with room to spare on a shared runner; a second run of 1,000 back-to-back presses gates the frame-to-frame interval (§10.2's 60 fps) | No regression > 10 %; p99 < 4 ms; frame to frame p50 < 17.5 ms, p99 < 25 ms |

**Test host.** `notcho test-host` (for now the `notcho-test-host` binary of the `notcho-test-host` crate, until the `notcho` binary gains the subcommand) speaks §14.2 on stdio, one JSON envelope per line (a trailing `\r` and blank lines are ignored). Plugins run in the real sandbox on a virtual clock that starts at the Unix epoch, driven by the core's own `Driver` (§9: state machines, presentation manager, plugin manager), with `platform: "test"`, host version `1.0.0`, a 14" MacBook Pro display and, when they declare `storage`, an empty store unless the test seeded one. Their CPU bank (§13.2) earns back on that virtual clock while their jobs use real CPU time, so a session that runs about a second of a plugin's CPU time without moving the clock (some 180,000 presses of a counter) has its jobs refused, each strike a `plugin.error`, until `test.advanceTime` lets it rest. `hello` is answered, then the host's displays reach the core, so the first `state.frame` follows: the notch idle on the built-in display. Every message with an `id` is a request: the host answers it with an envelope of the same `type` and `id` (payload `null`) once each plugin it reached has settled — a sandbox the core started or sent anything (a call, a reply, a wake) since it last settled; its queued jobs ran, then its timers until none is due now (0 ms chains included, such as the SDK's batched render, up to the 5 levels before the 4 ms clamp of §13.2), each sandbox reporting its next timer deadline — or with an `error` that names it. Requests are worked on one at a time, so `cancel` finds nothing in flight. `dev.load` takes `{ manifest, bundle, sourceMap? }` (`manifest` is the `notcho.json` object) and side-loads it in developer mode through `Driver::side_load` (§13.4: the manifest and `engines` checked as at install); it sends `plugin.loaded` once the bundle runs, then the first `render.frame`, then the answer (an `onLoad` still waiting on a timer then is answered after it, and its failure is only a `plugin.error`); a failed bundle or `onLoad` sends `plugin.error` and an `error` with code `load-failed` and unloads the plugin, and a plugin id loaded twice is an `invalid-payload`. Each start gets the core's next generation, so handler ids never repeat in a session, and the core routes a `uiEvent` to the plugin whose tree has its handler. `render.frame` carries every frame a running plugin renders, every slot of it, as the core checks it in dev mode (§10.2): the test reads trees that aren't visible too, and the state frames and the `mount`/`unmount` calls say what is. An invalid frame is a `plugin.error`, what one drops a `plugin.log` warning. Render and state frames share one `seq`, in the order they are sent. `test.setDisplays { displays }` hands the core the displays (at least one): the display setting picks those that get a notch (§15.3; built-in by default, else the main one), and when the notch's display changes, plugins hear `onDisplayChange` and later loads start on it. `test.grant { plugin, permissions }` replaces what the user granted a plugin (nothing until then), through `Driver::grant`. `test.setSettings` takes a settings document (§15.6) whose fields replace the defaults, each set through `Driver::set`, so all of them act (the priority order picks the compact owner again, the display choice lays out the notches); a field the settings service would reset to its default is an `invalid-payload` instead. `test.advanceTime { ms }` moves the virtual clock on a step at a time — to the next deadline, the state machine's or a plugin's timer's — letting everything settle after each step, so each timer fires at its own time, in deadline order, and what it arms counts from then. `test.setClock { wall }` sets the wall clock plugins' `Date` reads (whole ms since 1970, negative before) and sends `clockChanged` through the state machine, as when the user or NTP sets the clock; monotonic time and timers' deadlines don't move. Between a `willSleep` and a `didWake` system event time passes in one jump and no plugin runs; on `didWake` every plugin runs the timers that fell due meanwhile, once each, in deadline order (ADR 0004). Every host event goes to the driver, as from the app: one notch per display the setting picks, the presentation manager's priority, compact owner, pages and alerts (§9), and after each event its `mount`/`unmount`, `onExpand`/`onCollapse` and `onStateChange`/`onDisplayChange` calls, and a `state.frame` for each notch that changed; the event's answer waits for every plugin reached to settle. Host calls are served by the core's services behind its permission check (§13.1; a handler opens the gesture window): `notch.*` by the presentation manager (§9.4's alerts included; each `notch.expand` call also sends `test.alert { plugin, duration }` as it arrives, `duration` in ms or `null` for the default, whether the alert then shows, waits, expires or is refused), storage and the clipboard by their services, with the mocks answering what would leave the core. The core's notices (a crash, a failed job) are `plugin.error`s, what it logs about a plugin `plugin.log`s, and the rest goes to the session's own log (stderr), as does a URL `openUrl` opens. `fetch` and `fetch.abort` go through the lifecycle's `Fetcher` (§13.3) as in the app, with the mocks as its HTTP client: the permission, `network.hosts` (a host outside them is a `NetworkBlockedError`, mocked or not; plugins count as side-loaded in developer mode, so `http://localhost` is allowed), redirects and limits all apply. `test.mockFetch { url, method?, response }` sets the response exchanges with `url` (compared as parsed) get, for `method` or any (the latest match wins; `response` is `{ status, headers, body }`, headers as name and value pairs and the body in base64); a mocked `3xx` with a `location` is followed to that URL's mock. Mocks answer at once, so a fetch is answered before the request that set it off and `fetch.abort` finds nothing left to stop. An exchange no mock matches fails the fetch with a `TypeError`, and the next request answered gets an `error` with code `unmatched-fetch` naming the method and URL instead, so the test fails where it happened. `test.setClipboard { text }` sets the clipboard (`null` empties it), which `clipboard.readText` reads (`""` when empty); `clipboard.writeText` replaces it and sends `test.clipboard { text }`. `test.setStorage { plugin, values }` sets what a plugin's store holds when it loads (only a plugin declaring `storage` gets it); `storage.set` and `storage.delete` go through the core's storage service, with its key and quota checks, to memory. A `test.*` command the host doesn't have is an `error` with code `unknown-command`. Closing stdin ends the session (exit 0) once the busy request is answered; a connection closed with an error exits 1. Each test file starts its own process, so nothing is shared.

**`@notcho/test`.** `render(plugin | plugins[], options?)` takes plugin project folders (each with a `notcho.json` and an entry point, found as `notcho build` finds it), bundles each with `bun build --target browser --format esm`, starts the test host (`NOTCHO_TEST_HOST`, else `notcho test-host` of the `@notcho/cli` the first project installs, its `notcho` command run by the runtime running the tests, Bun under `bun test`; when the project has no `@notcho/cli`, or it has no `notcho` command, `render` says so before building anything), says `hello`, sends `options.clock` (a valid `Date`, the wall time plugins start at, `onLoad` included) with `test.setClock`, `options.display` with `test.setDisplays`, `options.settings` with `test.setSettings`, each of `options.fetch` with `test.mockFetch` and `options.clipboard` with `test.setClipboard`, then for each plugin in order sends `options.storage[id]` with `test.setStorage`, grants `options.permissions[id]` (by default everything its manifest declares) and loads it. A fetch mock is `{ url, method?, status? (200), headers?, body? }`, the body a string sent as UTF-8. A test host that exits rejects what is waiting with `The test host exited with code <n>: <what it printed on stderr>`, the reason on the first line. A build error rejects with Bun's diagnostics, file, line and column included, before any host starts; a failed load rejects with the plugin's error and stops the host. The handle holds the plugins' ids, the frames, plugin errors and logs, the `alerts` asked for, the notch `state` (from the last state frame, `idle` before one), and `unmount()`, which ends the session. Queries read each plugin's current trees (its frames folded: a slot left out is kept, `null` empties it): `getTree(slot, plugin?)` (the first plugin by default; `null` when it rendered none there), `getByText(text)` (a `Text`'s value or a `Button`'s label) and `getByLabel(label)` (the accessibility label, else a control's label or placeholder), each taking a string to match exactly or a `RegExp`. A query must find exactly one element: finding none lists every text rendered, with its plugin and slot; finding several lists each one's path (`expanded > Stack[0] > Button[1]`). Actions send host events and resolve once the plugins reached have settled: `press` (`onPress`), `toggle(el, value?)` (`onChange`, the opposite of its value by default), `slide(el, value)` (`onChange`, then `onCommit` if it has one), `type(el, text)` (`onChange` with the whole text), `hover()` (the pointer enters), `expand()` (enters, then clicks), `collapse()` (the pointer leaves the notch, then clicks outside, so a queued alert isn't held for it, §9.4) and `pressHotkey()`. Time and the system: `advanceTime(ms)` (a whole number, 0 or more), `setClock(date)` (a valid `Date`), `sleep()`, `wake()`, `lockScreen()`, `unlockScreen()`, `setFullScreen(on)` (on the notch's display) and `setDisplays(displays)`, after which input goes to the first display. Mocks: `mockFetch(mock)`, `setClipboard(text)`, `clipboard` (what the test set or a plugin last copied, `null` when empty), and `grant(permissions, plugin?)` and `deny(permissions, plugin?)`, which add to or take from the plugin's grants (the first plugin by default). Mocks belong to their render: each has a test host of its own, so nothing carries over to the next test. An element whose slot isn't visible in the current state (§9.5: compact slots in `idle` and `peek`, the expanded slot from `expanding` to `collapsing`) or that lacks the handler (it is disabled) is refused with a message saying so. `accessibilityWarnings` lists each `Button`, `Toggle`, `Slider`, `TextField` or `Pressable` in the current trees with no name VoiceOver can read (no label, placeholder or `accessibilityLabel`, nor, for a `Pressable`, a `Text` or `DateText` or a labelled control inside it outside an `accessibilityHidden` subtree), by path and plugin, skipping any inside an `accessibilityHidden` subtree (its own `accessibilityHidden` included). Matchers, Jest-style for `expect.extend(matchers)` in `bun test` or Vitest (`NotchoMatchers` types them), take what `render()` returned or an element a query found: `toContainText(text)` passes when a `Text` value or `Button` label contains the string or matches the `RegExp`; `toHaveNode({ type, props? })` when a node has the type and every prop given, compared deeply. A failure prints the trees as an outline (plugin and slot, then one node per line); `toHaveNode` also prints a `-` expected / `+` received diff of the props against the closest node of that type (the most props equal, the first on a tie); a negated failure names the path of the node that matched. `toHaveAlerted({ plugin?, duration? }?)` takes what `render()` returned and passes when a plugin asked to alert (`notch.expand`), shown or not (one that expired after its 60 s in the queue counts), from that plugin and for that duration (`null` for the default) when given; a failure lists every alert asked for (plugin and duration), and a negated one names the plugin whose alert matched.

**CI.** Rust, SDK, CLI and simulator tests run on Linux, Windows and macOS. Playwright runs on all three. The macOS host build, its tests, signing and notarization run on macOS only. CI runs on pull requests into `main`, not on pushes to it: `main` only fast-forwards to a pull request's tested head, and the nightly workflow covers it. A `changes` job skips what a pull request can't affect (a change limited to `docs/` and top-level Markdown runs only the check, on Linux; native binaries build only when `crates/`, `packaging/`, the Cargo files, `rust-toolchain.toml` or a workflow change). The one required check is `ci-ok`, which passes when every Linux and Windows job passed or was skipped by path; the macOS jobs (`gates (xcode-27)`, both darwin binaries from one runner) report on their own, so a starved macOS runner never blocks it. The `commits` job rejects any commit whose message breaks Conventional Commits or carries a `Co-Authored-By`, `Claude-Session` or "Generated with" line ([ADR 0017](docs/adr/0017-faster-pull-request-ci-on-main.md)).

---

## 18. CLI and developer experience

```bash
bunx create-notcho-app my-plugin [--template minimal|timer|network-widget] [--local <repo>]

notcho dev [paths...]        # simulator, hot reload, multiple plugins
notcho dev --fixtures        # also the built-in fixture plugins
notcho dev --app             # also side-load into notcho.app (developer connection)
notcho build                 # bundle + source map + validate + write build section
notcho validate              # manifest, bundle, accessibility, permission usage checks
notcho test                  # bun test with @notcho/test against the real core
notcho pack                  # produce <id>-<version>.notchoplugin
notcho types                 # write .notcho/es2023.d.ts (a new project's postinstall)
notcho doctor                # Bun, CLI/SDK versions, dev connection, hosts, simulator UI, app vs engines
```

`notcho --help` lists the commands and `notcho <command> --help` a command's options; `notcho --version` prints the CLI's version. Exit codes: 0 success, 1 the command failed, 2 a wrong command line (an unknown command, with the closest command suggested; an unknown option, likewise; an unexpected argument). Commands run in the plugin project: the nearest folder, from the working directory upwards, that has a `notcho.json`. Outside one, the command says so, suggests `create-notcho-app`, and exits 1.

`notcho validate` checks:

- The manifest schema.
- The bundle: no forbidden globals or `import`s.
- Every icon-only `Button` has an `accessibilityLabel`.
- **Permission usage**: an API used without being declared is an error. A declared permission that's never used is a warning.

The manifest checks are §12.2's, reporting every problem rather than the first. The bundle is `dist/index.js` (written by `notcho build`): imports, re-exports, dynamic `import()`, `import.meta`, the `Function` constructor and any global outside §11.6 are errors (a global under `typeof` is a feature test and passes). The accessibility and permission checks read the sources, from the entry point (`src/index.tsx`, else `.ts`, `.jsx`, `.js`) through its relative imports, following alias and namespace imports and re-exports of `@notcho/sdk`; any use of `storage` or `persistedStore` needs `storage`, and the global `fetch` needs `network`. They also refuse imports of Node built-ins (the bundler would silently stub or polyfill them), an `import()` whose specifier isn't a string literal (a literal one is bundled), an `Image` `src` that leaves the package, an `Image` asset `notcho pack` would leave out (outside `assets/`, not a PNG, JPEG, GIF or WebP, or a name the core refuses), and an `Image` asset the project doesn't have. Every finding is reported with its file, and line and column where there is one; errors exit 1, warnings don't. `--json` prints `{ ok, errors, warnings, findings: [{ level, file, line?, column?, message }] }` for CI.

`notcho types` writes `.notcho/es2023.d.ts` as `notcho build` does (below), so a project type-checks before its first build: a new project's `postinstall` runs it. Without TypeScript installed it says to install it and exits 1.

`notcho build` checks for Bun 1.2.0 or later, type-checks with the project's `tsconfig.json` (`bun x tsc --noEmit`; skipped when there is none; errors are reported with file, line and column), first writing `.notcho/es2023.d.ts`, `sandboxLib` built from the TypeScript installed for the project (TypeScript 7's lib files sit beside its native compiler, older ones in `typescript/lib`; nothing is written without one), bundles the entry point with `bun build --target browser --format esm --sourcemap=external` into `dist/index.js` and `dist/index.js.map`, writes `dist/notcho.json` (the manifest plus `build`: the installed `@notcho/sdk` version and the generated `BRIDGE_ABI`, replacing any authored `build`), then runs `notcho validate`. Assets stay in `assets/` for `notcho pack`.

`notcho test [filters...]` runs `bun test --preload <@notcho/cli>/preload.js [filters...]` in the project, on the terminal's stdio; the preload registers `@notcho/test`'s matchers (`toContainText`, `toHaveNode`) with `bun:test`'s `expect`, and the plugin's tests find the test host as `@notcho/test` does. Filters, and everything after `--`, pass through to `bun test`. It exits 0 when `bun test` passes and 1 otherwise; with no test files (`*.test`, `*.spec`, `*_test_`, `*_spec_` `.js`/`.ts`/`.jsx`/`.tsx`, outside `node_modules/`, `dist/` and hidden folders) it says so without running `bun test`, and without Bun it says how to get it.

`notcho pack` runs `notcho build`, then writes `<id>-<version>.notchoplugin` in the project folder, replacing one that is there (and saying so). The package holds `dist/notcho.json`, `dist/index.js` and `dist/index.js.map` at its root, and the images under `assets/`. Anything else in `dist/` or `assets/` is left out with a warning: other file types, symlinks (never followed; an `assets/` that is itself one is left out whole), other special files, names with `\`, `:` or control characters, and names Windows can't create, by the core's rule (§12.1; the device names are generated from notcho-protocol, and both run the asset-name corpus in `crates/notcho-protocol/tests/fixtures/asset-name-corpus.json`). What the core would refuse on install (§12.1) stops the pack with an error and writes nothing: two names that are the same after case folding and NFC, more than 500 files, over 50 MB unpacked or 20 MB packed, a nested archive. A file that deflates more than 100:1 is stored instead. The output is deterministic: entries in a fixed order (the three files, then assets depth first in name order), every time stamp 1980-01-01 00:00, the same deflate on every platform, so the same input gives byte-identical packages.

Generated project:

```text
my-plugin/
├── src/index.tsx
├── src/index.test.tsx
├── assets/
├── notcho.json        ($schema for editor autocomplete)
├── biome.json        (rules of hooks on)
├── package.json
├── tsconfig.json     (sandbox lib, no DOM)
├── tsconfig.test.json (the tests: Bun's types and @notcho/test's matchers)
└── README.md
```

`bunx create-notcho-app <name> [--template minimal|timer|network-widget] [--local <repo>]` creates the project in the folder `<name>` (a path; its last folder names the plugin), and exits like `notcho`: 0, 1 when that folder exists and isn't empty (nothing is written), 2 for a wrong command line — a missing name, an unknown option or template (the templates are listed), or a name that isn't 1–40 lowercase letters, digits and single dashes starting and ending with a letter or digit, or is a device name Windows reserves (`con`, `nul`, `com1`…, from notcho-protocol). The name is the npm package name; the plugin's id is `com.example.<name>` (the README says to change it) and its display name the name's words capitalised (`my-plugin` → `My Plugin`). Each template fills the compact slots and the expanded one, and its README says what it shows: `minimal` shows a sun and "Hi" beside the notch (active from `onLoad`) and says hello in the panel; `timer` counts down 25 minutes with Start, Pause and Reset, keeping the running timer as an end timestamp in a store, never a count of ticks: a `DateText` counts down to it beside the notch and in the panel, a timeout reads the wall clock at least each second so it ends on time across sleep and clock changes (as Focus does), and it is active only while running or paused; `network-widget` fetches a quote from `api.example.com` (so it declares `network` with that host) and shows it in the panel and, once fetched (when it turns active), beside the notch. Each has a test that runs it with `@notcho/test` and its matchers (the timer's covers its end across sleep and the clock moving either way); the repository's integration test generates every template and builds, validates, lints, tests and packs it. The manifest has the `$schema`, version `0.1.0`, the `widget` category and `on-demand`; `package.json` has `dev`, `build`, `test`, `pack` and `lint` scripts and a `postinstall` running `notcho types`, so `.notcho/es2023.d.ts` is there before the first build; `test` type-checks the tests (`tsc -p tsconfig.test.json`), then runs `notcho test`. `@notcho/sdk` is a dependency and `@notcho/cli`, `@notcho/test` (the generator's version), Biome, TypeScript and `@types/bun` (pinned) are dev dependencies; `tsconfig.json` compiles `src` (tests excepted, which run in Bun) with `"noLib": true, "types": []` against `.notcho/es2023.d.ts` and `@notcho/sdk/sandbox` (§11.6); `tsconfig.test.json` compiles `src/**/*.test.tsx` with Bun's types and `@notcho/test`'s `bun.d.ts`, which adds `NotchoMatchers` to `bun:test`'s `Matchers` (the matchers `notcho test` preloads); `biome.json` turns the rules of hooks on and leaves out `node_modules`, `dist` and `.notcho`; `.gitignore` lists those and packages. Its JSON is written as Biome formats it, so a new project passes `biome check`. Before the packages are on npm, `--local <repo>` takes them from a checkout of this repository (a path, from the working directory; one `bun install` has run in): the three `@notcho` dependencies become `link:<repo>/packages/{sdk,cli,testing}` (absolute, forward slashes), and `@notcho/ui` is added as `link:<repo>/packages/ui` (only with `--local`, since no template uses it yet), which `bun install` symlinks without installing their dependencies, whose `workspace:*` only resolves in the checkout; the packages find them in the checkout's `node_modules`. A path without those four packages is refused with exit 1 and nothing written. Each package's `files` lists what it ships (`src`, plus `sandbox.d.ts` for the SDK, `registry.json` for `@notcho/ui`,`bun.d.ts` for `@notcho/test`, and `preload.js` and `fixtures` for the CLI), so its tests stay out of the tarball.

`notcho doctor` runs in the plugin project and prints one line per check, `ok`, `warn` or `fail`; it exits 1 when one fails, else 0. Bun: missing, or older than 1.2.0, fails. Versions: `@notcho/sdk` (found as `notcho build` finds it) equal to the CLI passes, within the CLI's `^` range warns, otherwise or missing fails. notcho.app (macOS only; elsewhere a warning): no `developer.json` (§13.4) warns that the app isn't running or its developer connection is off; a file that isn't `{ port, token }` warns; otherwise it opens the developer socket with the file's token as `notcho dev --app` does and closes it at once (it sends no `dev.load`, so the app asks nothing): opened passes, and turned away warns with `notcho dev --app`'s message (the token is stale, the app has too many developer sessions open, or it isn't running). Only loopback is tried, so being offline changes nothing. The dev host (`NOTCHO_DEV_HOST`, else `notcho-dev-host` on the `PATH`, run with `--help`, which it refuses at once) fails when it can't be started, with `notcho dev`'s message. The test host fails when `NOTCHO_TEST_HOST` names a file that doesn't exist or, without it, when the installed `notcho` can't be found (`notcho test-host`'s message). The simulator UI (as `notcho dev` finds it) fails without its `index.html`. Each failure says how to fix it, in a checkout the `cargo build` or `bun run` to run. On macOS, notcho.app's version (`CFBundleShortVersionString` of the app `NOTCHO_APP` names, else of `/Applications/notcho.app`, read with `plutil`) outside the manifest's `engines.notcho` fails, suggesting `^<version>`; a `NOTCHO_APP` that doesn't exist fails (there is no fallback to `/Applications`); no app in `/Applications` (the warning names `NOTCHO_APP`), a version that can't be read, or a manifest without a valid range warns.

`notcho dev --app` also side-loads the plugins into the running notcho.app through its developer connection (§13.4), beside the simulator. Before building anything it finds `developer.json` as `notcho doctor` does and connects to `ws://127.0.0.1:<port>/developer?token=<token>` (no `Origin`); it exits 1, saying why, on Windows and Linux (there is no app for them yet), without the file (the app isn't running, or its developer connection is off), with a file that isn't `{ port, token }`, or when the connection is refused. The socket API hides the status, so it sends the same upgrade request once more over plain TCP (`Ports.upgradeStatus`, which waits at most 2 s for the status line): 503 says the app has too many developer sessions open (8 at most), any other status that the token is stale, and no HTTP answer that the app isn't running. It sends `hello`, then a `dev.load` with the dev host's payload for every project that built, and again for each rebuild, on the same session, so the user allows it once: the first says to allow the connection in notcho.app (Settings → Developer). Each answer is reported (`loaded <id> into notcho.app`, or the `error`'s message). A load waits up to 5 minutes for its answer, since the session's first waits for the user, not §14.2's 5 s; after that the session is closed. When the app closes the session (`denied`, `disconnected`, `the developer connection turned off`, or a dropped connection when it quits), the reason is reported and the simulator keeps running; a dev-host restart doesn't load into the app again. Ctrl-C closes the session, which unloads what it loaded. The socket is a port (`Ports.connect`, the runtime's `WebSocket`).

`@notcho/cli` is an npm package with a TypeScript front end. It installs a prebuilt `notcho` binary for each platform through optional dependencies: macOS arm64/x64, Windows x64, and Linux x64/arm64. The binary is the `notcho-cli` crate's `notcho`; its platform packages, `@notcho/cli-<platform>-<arch>` (`darwin-arm64`, `darwin-x64`, `win32-x64`, `linux-x64`, `linux-arm64`), live in `packaging/npm/`, each limited by `os` and `cpu` (the Linux ones also by `libc: glibc`, which their binaries link) and holding `bin/notcho` (`bin/notcho.exe` on Windows), which CI builds for each. The front end finds the one for its platform from its own location, so `bunx` and a local install agree; on another platform it says which ones are supported, and when the package or its binary is missing it says to reinstall `@notcho/cli` with its optional dependencies, or to set `NOTCHO_TEST_HOST`. When the platform package is a checkout's `packaging/npm/<platform>` folder (the CLI runs from a checkout, as in a plugin made with `create-notcho-app --local`), which holds no binary, it says only to set `NOTCHO_TEST_HOST`, with the build command (`cargo build --release -p notcho-test-host` in the checkout) and the path the host lands at. `notcho test-host` (no project needed beyond the usual lookup) runs that binary's `test-host`, the test host of §17, on the CLI's own stdio and exits 1 when it fails.

---

## 19. Accessibility

- Every component maps to its native accessibility role.
- VoiceOver reads compact content as one element ("Focus, 12 minutes remaining") and expanded content element by element. A node is read as its `accessibilityLabel`, else its text content (a `Text`, a `DateText`, a `Button`'s or `Toggle`'s label, a `TextField`'s placeholder), else its children's in tree order; an `accessibilityHidden` subtree isn't read (`NotchoHostKit.RenderNode.spokenText`, `compactSummary`).
- `accessibilityRole`, `accessibilityState` and `accessibilityValue` tell assistive technology what a node is beyond what it reads (`RenderNode.accessibilityDescription` on the Mac, `common` in the simulator's renderer). The Mac adds the role's trait (`button`, `radio` and `tab` `isButton`, `checkbox` `isToggle`, `link` `isLink`, `header` `isHeader`, `image` `isImage`, `progressbar` `updatesFrequently`; SwiftUI has none for `adjustable` or `alert`), `isSelected` and the value; the simulator sets the ARIA `role` (`header` is `heading`, `image` `img`, `adjustable` `slider`), `aria-selected`, `aria-checked`, `aria-disabled` and `aria-valuetext`, and gives a component its own role back when the plugin drops one. `selected` is read as selected; `checked` only with the `checkbox` or `radio` role (selected on the Mac), ignored with any other; `disabled` as dimmed, only on a node that isn't a control, since SwiftUI reads only a disabled view as dimmed and a control would lose its input (a control reads its own state, §10.5). A node that isn't a control and has any of them is one element, read as what it holds. `accessibilityHidden` wins: a hidden node's role, state and value aren't told. None of them changes input.
- **Alerts are announced** (an `NSAccessibility` announcement).
- **Keyboard:**
  - The hotkey expands the panel and focuses it.
  - `Tab` moves between controls: each enabled `Button`, `Toggle`, `Slider`, `TextField` and `Pressable` (before what it holds) outside an `accessibilityHidden` subtree, in tree order, wrapping around; `Shift-Tab` goes back (`RenderNode.focusOrder`, `nextFocus`).
  - `Space` or `Return` presses the focused `Pressable` (§10.5).
  - A `Slider` moved by the keyboard or VoiceOver sends `onChange` and then `onCommit` at once; only a drag holds its value (`ControlInput.slide`).
  - Arrow keys switch pages.
  - `Esc` collapses.
- Reduce Motion, Increase Contrast and the text size setting are respected.
- An icon-only `Button` without an `accessibilityLabel` fails `notcho validate`.

---

## 20. Performance budgets

| Metric                             | Budget                                         |
| ---------------------------------- | ---------------------------------------------- |
| Host idle CPU (no active plugins)  | < 0.5 %                                        |
| Host memory with Focus loaded      | < 60 MB                                        |
| Per-plugin sandbox memory, typical | < 8 MB                                         |
| Core event to host frame (p99)     | < 4 ms                                         |
| Hover dwell end → animation start  | < 16 ms                                        |
| Animation                          | No dropped frames at 120 Hz on M1 Pro or newer |
| App launch → notch visible         | < 500 ms                                       |
| Idle CPU, plugins loaded, no timer | ≈ 0: no wake-up from the core or a sandbox     |
| Core turn, plugin JS excluded      | < 8.3 ms (a 120 Hz frame) at the §10.2 limits  |
| Plugin load: bundle → first frame  | < 50 ms                                        |

Benchmarks run in CI on every pull request, against `main` on the same runner: tree validation and frame parsing (`notcho-protocol`), image decoding (`notcho-core`), and the core with the real sandbox through the test host's session — plugin load, a UI event to its frame, a pointer move, and an hour of virtual time with a ticking plugin (`notcho-test-host`). The session benches (`session_cpu/…`) time the CPU time of the whole process (every thread's), not wall time: a request hops across four threads and back, and how soon each wakes on a shared runner moved the wall time by 25 % or more between two runs of the same code. Each batch of presses or pointer moves gets a fresh session, so every one runs the plugin. A regression of more than 10 % fails. Core event to host frame is measured where the app runs it (`notcho-ffi`'s `latency` bench): the actor, the driver and the real sandbox on the real clock, with `examples/hello-notch` built by the SDK; each of 1,000 presses of its button is timed from `Core::send` to the presenter's `render`, and the bench prints p50, p90, p99 and max and fails when the p99 is 4 ms or more. Presses are paced just over the 60 fps frame interval (§10.2), as a person's are: sent back to back, each frame would wait out the limit and the bench would time the coalescing, not the core. A second run sends them back to back, each as soon as the last frame arrives, as an animation's frames come, and times frame to frame: the 60 fps limit's pacing. It fails when the p50 is 17.5 ms or more (the 16.7 ms interval with 5 % to spare: a timer that drifts, as one that restarted from each frame's arrival did at 22.7 ms, or that fires only on a 15.6 ms system tick, at 31 ms, fails it) or the p99 is 25 ms or more. The p99 has wide room because a loaded runner delays a frame by a few milliseconds now and then (on a laptop at a load of 24, p99 19.5 to 22.2 ms and p50 16.7 to 16.8 ms), while a frame that misses its slot lands at 33 ms. It isn't criterion (criterion reports means, and the budget is a p99), so it has no 10 % regression check; the budget is its check. Benchmarks that mostly time the OS's thread scheduling (several producers into the inbox) are measured once by hand, not in CI, since a shared runner's neighbours would fail them at random. To keep noise from failing the build, the check uses the lower bound of the 95 % confidence interval of the median's change, not a single run and not the mean, which a few samples a busy runner stalled moved by 30 % (`bun run bench-compare`).

---

## 21. Versioning and compatibility

- Semver applies to the host app, the SDK, the CLI and the core.
- 1.0.0 freezes the plugin API, manifest schema v1, the component set, protocol v1 and bridge ABI 1.
- Within 1.x, changes are additive only. New features are detected with `ctx.supports()`.
- Unknown components and props are dropped (§10.2).
- `platform` is an open string: a newer host (a new OS, say) may send one this SDK doesn't name, and the plugin's context carries it as sent rather than mapping it to a known one, which would claim a platform the plugin isn't on. `PluginContext.platform` is typed `Platform | (string & {})`, so a plugin handles the others too; the corpus's `future-host.json` has such a value.
- A newer core and a bundle built with an older SDK (`future-host.json`): the bundle ignores load-info, display and `UiEvent` fields it doesn't know; `supports` reports features by name, known or not; a lifecycle call it doesn't export answers `null` (§13.2); a slot it doesn't know is neither mounted nor sent; and a public state it doesn't know is ignored, so `useNotchState` keeps the last one it knew (`compact` when the load info's is new). A newer core should still map a new state to one of §11.3's four for a bundle whose `build.sdk` predates it, since the bundle shows nothing for it.
- `engines.notcho` and `build.abi` are checked at install and at every load of an installed plugin; one the host no longer runs is disabled with the reason (§13.2).
- Persisted settings and storage carry a schema version and are migrated forward.
- Settings are one JSON file, `{ "schemaVersion": N, …settings }`; a file without a version is v0. Loading migrates it forward one step per version and never writes; the next save writes the current version. Fields this build doesn't know are kept. A file from a newer version is used read-only, with a warning, and never overwritten. A corrupt file is moved to `<file>.corrupt`, the user is warned, and the defaults apply.
- Deprecations are announced at least one minor version before removal in 2.0.

---

## 22. Release and distribution

- **Host app:** a `notcho-<version>.dmg`, Developer ID signed, notarized and stapled. A GitHub Actions macOS runner builds it when a `v*` tag is pushed.
- **npm packages:** `@notcho/sdk`, `@notcho/ui`, `@notcho/test`, `@notcho/cli` with the per-platform binaries, and `create-notcho-app`. Published from CI with provenance. The scope name is confirmed as available before 1.0.
- **Changelog:** generated from conventional commits.
- **No build-machine paths:** the release profile sets `trim-paths = "object"`, so panic locations and debuginfo in the shipped core library and `notcho` binaries name `./crates/…`, `/cargo/registry/…` and `/rustc/<hash>/…` instead of the builder's home folder. Release builds carry no debuginfo, so no unremap (`*.trim-paths.json`) files are written; crash reports still symbolicate from symbol names.
- **Third-party notices** for QuickJS, Lucide and the Rust and npm dependencies ship in the app and the packages. `THIRD_PARTY_NOTICES` is generated from the shipped (non-dev) Cargo and npm dependency trees by `bun run format`: Cargo's as resolved for each platform the binaries ship for (macOS arm64/x64, Windows x64, Linux x64/arm64), without build dependencies or proc macros and what only they use, which run at build time. `bun run check` fails when it is stale, or when a shipped dependency has no licence or only a copyleft one (GPL, LGPL, AGPL) and isn't listed with a reason under `copyleftAllowed` in `gates.config.json`. notcho itself is dual-licensed MIT OR Apache-2.0.
- **Known vulnerabilities.** CI's `dependencies` job (on Linux, since it needs the network) fails on a RustSec advisory for any Cargo dependency, an unmaintained or yanked crate, a wildcard version or a crate from outside crates.io (`cargo deny check advisories bans sources`, configured in `deny.toml`, where an exception is listed with its reason), and on an npm advisory in any package, build-time tools (Vitest, VitePress, Stryker) included (`bun audit`): a dev server or tool with a known hole still runs on developers' machines and CI. It also runs nightly, so an advisory published against unchanged code shows up the next morning. A fixed transitive version a dependent doesn't yet allow is forced through `overrides` in the root `package.json` (today `minimatch` and `qs` under Stryker); an advisory that can't be fixed that way is listed in the ticket and here with why it isn't exploitable. Licences stay with the notices check above.

---

## 23. Definition of done for 1.0.0

1. notcho.app installs from a signed, notarized DMG on macOS 14+. It can launch at login.
2. On notch MacBooks the compact notch lines up with the hardware cutout. On other displays an island is shown. Plugging, unplugging and clamshell mode are handled.
3. Hover, click and the hotkey expand the notch. Pointer exit, `Esc` (when focused) and clicking outside collapse it. Animations meet §20.
4. Several plugins coexist. §9 holds, including queued alerts and user priority order.
5. A `.notchoplugin` installs with a permission prompt. Grants are enforced. Updates re-prompt.
6. A plugin crash, hang, memory blow-up or escape attempt does not affect the notch or other plugins (security suite green).
7. On macOS, Windows and Linux a developer can run `create-notcho-app`, `dev`, `test` and `pack`. The package installs and works on notcho.app unchanged.
8. Focus works end to end: start, pause, reset, skip, an alert on completion (queued if the panel is open), persisted settings, a compact countdown, and correct behaviour across sleep and wake.
9. CI is green: 100 % coverage gates, mutation ≥ 90 % on core logic, every test suite on its listed OSes (§17).
10. The docs are published. The README quick start works on a clean machine of each OS.
11. The performance budgets in §20 are met and recorded.
12. A design review confirms §6 and §14 need no plugin-facing change for the Windows and Linux hosts.

---

## 24. Spikes (before dependent work)

Spikes are time-boxed (≤ 2 days each) throwaway experiments. Each ends in an ADR. They are exempt from coverage; their findings become tickets with tests.

| Spike | Question                                                                                                                                                            |
| ----- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| S-1   | Click-through and hover for a `.statusBar` NSPanel in the App Sandbox: global mouse monitor vs. tracking areas vs. hit testing; behaviour with fast move-and-click. |
| S-2   | Detecting a frontmost full-screen app reliably without extra permissions.                                                                                           |
| S-3   | Timer accuracy for an `LSUIElement` app under App Nap and after sleep.                                                                                              |
| S-4   | `rquickjs`: one runtime per thread, interrupt handler for CPU limits across the job loop, memory and stack limits, disabling `eval`/`Function`.                     |
| S-5   | UniFFI bindings with Swift 6 strict concurrency, async callback ports, panic behaviour across FFI.                                                                  |
| S-6   | Carbon hotkey registration in the App Sandbox on the current macOS.                                                                                                 |

---

## 25. Decisions

| Decision           | Choice                                           | Why                                                     |
| ------------------ | ------------------------------------------------ | ------------------------------------------------------- |
| UI approach        | Plugins describe a tree; the host draws natively | Polish, safety, portability                             |
| Plugin language    | TypeScript + JSX                                 | Large developer base; typed API                         |
| Plugin runtime     | QuickJS, one thread per plugin                   | Small, embeddable, easy to limit; isolates slow plugins |
| Core shape         | A single actor with ports                        | No locks, no deadlocks; fully testable with fakes       |
| Not React          | Own JSX runtime and hooks                        | Tree output is tiny; React's renderer isn't needed      |
| macOS rendering    | SwiftUI behind a pure `NotchoHostKit`            | Native look; testable logic                             |
| Core ↔ Swift       | UniFFI                                           | Typed, generated                                        |
| Test harness       | Real core + sandbox via `notcho test-host`       | No second implementation that drifts                    |
| TS test runner     | Vitest                                           | Branch coverage, which Bun's built-in coverage lacks    |
| Simulator renderer | Web                                              | Runs everywhere with only the CLI                       |

---

## Appendix A — Changes from the v1.0 draft

**Architecture**

- The core is an actor, and every host call is async. This fixes a deadlock risk with synchronous permission prompts.
- Each plugin sandbox runs on its own thread.
- Host ports are split into small interfaces, and every dependency goes through a port.

**Behaviour and correctness**

- Coordinates are fixed as display-local, top-left origin, y down.
- The core computes animation settle times.
- New state transitions: sleep/wake, lock, display loss, a plugin crashing while visible, and the hotkey from Hidden.
- The expanded panel has pages, so inactive plugins can be opened. What happens with no plugins is defined.
- Alerts arriving while the panel is open are queued.
- Rules for compact slots covering the menu bar.
- Handler IDs are never reused, and events carry the tree revision.
- Controlled-input rules for Slider, TextField and Toggle.
- Tree limits on bytes and strings. Unknown props are dropped instead of failing.
- Storage is preloaded and reads are synchronous.
- `DateText` gains a `clock` style. The README example froze at load time.
- Units are fixed (milliseconds, epoch milliseconds). Public state names are fixed.
- The hotkey default is changed to avoid a clash with the macOS input-source shortcut.

**Security**

- Network: redirects, private addresses and DNS rebinding.
- Zip archive attacks.
- Gesture-gated clipboard and `openUrl`.
- Update re-prompts with a replacement warning. Reserved id prefixes.
- Developer socket: token, Origin checks, approval, bundle streamed over the socket.
- Crash restart with backoff.

**Compatibility and robustness**

- SDK ABI recorded in the manifest.
- `Intl` is absent from the sandbox, and the SDK's type library matches the real globals.
- Settings migrations and display identity by UUID.

**Testing**

- TDD, 100 % coverage, mutation testing and the SOLID rules (§3).
- `@notcho/test` runs the real core.
- Snapshot parity between renderers.
- Spikes before dependent work (§24).

**Developer experience**

- Source maps and an error overlay.
- Multi-plugin dev, and an arbitration panel in the simulator.
- `notcho doctor`, templates, permission-usage checks, a manifest `$schema` and an exact global types library.
