# 0006. Core to Swift over UniFFI, with synchronous fire-and-forget ports

- **Status:** Accepted
- **Date:** 2026-12-22
- **Ticket:** NOT-11 (S-5)

## Context

The macOS host calls the Rust core in process through UniFFI-generated Swift bindings over a static library (spec §4, §14.1). The host is Swift 6 with strict concurrency. The core is an actor: public calls only enqueue, every host port call is fire-and-forget, and no panic may cross the FFI boundary (§5.1).

Spike S-5 tested UniFFI 0.33.0 (proc macros, no UDL) with Swift 6.4 and Xcode 27.3 on macOS (Apple silicon). It used a throwaway crate shaped like the real one:

- a `Core` object whose methods enqueue onto an actor thread;
- a synchronous host port trait, implemented in Swift and called from that thread;
- an async port trait implemented in Swift and awaited by Rust;
- async Rust methods, a typed error, and panics in three places.

The Swift side was built in Swift 6 language mode with `-strict-concurrency=complete -warnings-as-errors`.

**Strict concurrency:** the generated Swift compiles cleanly in that mode. It marks:

- records, enums and errors `Sendable`;
- objects `@unchecked Sendable` (they wrap a Rust `Arc`);
- callback protocols `AnyObject, Sendable`.

It does **not** compile with `-default-isolation MainActor`, the default for new Xcode app targets: 14 errors, all of them generated globals that became main-actor-isolated. In a main-actor-default app module, a class implementing a host port protocol is still inferred `nonisolated`. The compiler then rejects a synchronous call to main-actor code inside it, so the hop to the main actor must be written out.

**Threads and speed:**

- Host port methods run on the core's thread (`notcho-core`), not on the main thread.
- `Core.send` returned in 0.013 ms.
- 100,000 events took 13 ms to enqueue. All the frames came back through the Swift port within 307 ms, about 3 µs each, including a `Task { @MainActor in … }` hop per frame.
- 200 concurrent async calls from a Swift task group all completed.

**Async:**

- An async Rust method completed from another thread through a oneshot channel, with no tokio.
- Rust awaiting an async Swift port, which itself awaited `MainActor.run`, worked.
- Cancelling the Swift `Task` does not cancel the Rust future: the call ran to the end (3 s).

**Panics:**

| Where                                              | Result                                                                |
| -------------------------------------------------- | --------------------------------------------------------------------- |
| on the actor thread, inside `catch_unwind`         | caught; the host got `coreCrashed("boom in actor")`; later events ran |
| in an exported method that returns `Result`        | Swift caught `UniffiInternalError.rustPanic("…")`; the process lived  |
| in an exported method that doesn't return `Result` | `try!` in the bindings: **Swift fatal error, the app dies**           |

Rust's default panic hook still prints the panic to stderr in every case.

**Lifetimes:**

- A Swift object passed to Rust as a port is kept in a handle map with a strong reference until Rust drops its `Arc`. So Rust can never call a freed Swift object.
- Dropping the Swift `Core` dropped the channel sender. The actor loop then ended, and the Swift host object was freed: `deinit` ran.

**XCFramework:**

- `cargo build --release --target` was run for `aarch64-apple-darwin` and `x86_64-apple-darwin` with `MACOSX_DEPLOYMENT_TARGET=14.0`.
- `lipo` merged the two, and `xcodebuild -create-xcframework -library … -headers …` packaged the result. The generated header and modulemap went in the headers folder, the modulemap renamed to `module.modulemap`.
- The result is one `macos-arm64_x86_64` slice. A SwiftPM `binaryTarget` consumed it, and `swift build --arch arm64 --arch x86_64` built a universal executable.
- That executable ran natively and under Rosetta (`arch -x86_64`), including the actor-panic case.
- The static library is 94 MB, mostly symbol and metadata sections. The linked universal executable is 1.9 MB, or 1.2 MB stripped.
- `uniffi-bindgen generate --library` reads the metadata straight from the `.a`; no `cdylib` is needed.

## Decision

We will use UniFFI pinned to `=0.33.0`, with proc macros. The bindgen is built from the same version, so the bindings always match the scaffolding.

- **Ports are synchronous and fire-and-forget.** Host port traits (`#[uniffi::export(with_foreign)]`, `Send + Sync`) have only synchronous methods that return nothing. Answers, such as a permission decision, come back as `Core.send(HostEvent)`, as §5.1 already says. No async foreign traits, and no async exported methods: Swift cancellation doesn't reach Rust, and nothing needs them.
- **Panics:**
  - Every exported `Core` method only validates and enqueues, so it has no panic path.
  - The actor loop wraps the handling of each message in `catch_unwind` and reports the panic to the host (T-308).
  - The release profile keeps `panic = "unwind"`, because `catch_unwind` needs it. A check fails the build if a profile sets `abort`.
  - The core installs a panic hook that sends the message to the core's log instead of stderr.
- **Swift module layout:** the generated Swift file and the XCFramework form their own module, `NotchoCoreFFI`. It is compiled without default main-actor isolation and excluded from coverage as generated code (§3, item 5). App code may use main-actor default isolation. Host port classes stay `nonisolated` and hop to the main actor explicitly.
- **Lifetimes:** the app holds `Core`. Port objects must not hold `Core` strongly, or they form a retain cycle across the FFI: Rust holds the port, the port holds `Core`, and `Core` holds Rust. The core stops when the last `Core` reference goes.
- **Build:** a script builds both macOS targets with `MACOSX_DEPLOYMENT_TARGET=14.0`, merges them with `lipo`, generates the bindings with `--library` from the merged `.a`, and packages one XCFramework with the header and `module.modulemap`.

## Alternatives considered

- **Async host ports** (Rust awaits Swift): rejected, though they work. They would let the core wait on the host, which §5.1 forbids, because waiting is how the main thread and the core deadlock.
- **Relying on UniFFI's panic catching:** rejected. It only saves methods that return `Result`. For the rest, the bindings' `try!` kills the app, so the boundary has to be ours.
- **A `cdylib` or a framework instead of a static library:** not needed. Static linking keeps one binary and is what §4 specifies.

## Consequences

- T-1301 (`notcho-ffi`):
  - builds the XCFramework as above;
  - tests every entry point from Swift, including calls from background threads and dropping `Core`;
  - its "callback after the Swift side is deallocated" case becomes "the port lives until the core drops it; dropping `Core` frees it".
- T-308 uses `catch_unwind` at the actor boundary and the panic hook; the release-profile check goes with it.
- T-1302 puts the bindings in the `NotchoCoreFFI` module, separate from the main-actor-default app target.
- T-1309 (host-port adapters) hops to the main actor inside each port method and holds `Core` weakly.
- The rust-std target `x86_64-apple-darwin` must be installed on macOS CI.
- Spec §5.1, §14.1, §15.1 and the technology table record this.
- Not tested: a real Intel Mac (only Rosetta), and Xcode's own build of an app target (SwiftPM only). T-1302's CI smoke test covers the second.

## Amendment (T-1301, NOT-117)

- **Protocol types cross as JSON.** `notcho-protocol` types have private, validated fields, which UniFFI records can't mirror without changing the protocol crate. So `Core.send` takes a `host.event` payload and `Presenter` gets `StateFrame` and `RenderFrame` as their §14.2 JSON, read through the same checks as the simulator's. Notices, permission prompts and log records, which the wire doesn't carry, are UniFFI records.
- **A port method can't be called `open`.** UniFFI 0.33 escapes a Swift keyword with backticks in the generated C header too, which doesn't compile; the URL port's method is `open_url`.
- **Dropping `Core` closes the inbox.** The actor thread holds the inbox itself, so the exported `Core` shuts the core down in `Drop`; the thread then handles what is queued, ends and releases the ports.
- **The package:** `hosts/macos/NotchoCoreFFI` wraps the XCFramework (`NotchoCoreRust`, the C module) and the generated Swift (`NotchoCoreFFI`); `build.sh` builds both into git-ignored folders, and the generated Swift carries a `.swift-format-ignore`.
