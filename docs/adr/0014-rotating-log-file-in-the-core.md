# 0014. The rotating log file is written by the core's crate

- **Status:** Accepted
- **Date:** 2026-12-24
- **Ticket:** NOT-151 (T-1608)

## Context

The macOS app logged only to the unified system log, so Settings → Developer's Reveal Logs could only open Console, and a user sending a bug report had no file to attach. The Windows and Linux hosts will need a log file too, with no unified log to lean on. The core already has a `Logger` port (spec §3.2) whose records the macOS host gets through `LogPort` (§14.1); notices, on the other hand, are logged by the Swift app shell (§15.6).

## Decision

We will write the file in Rust, as `notcho_core::log::FileLogger`: a `Logger` that writes one escaped line per record and rotates by size (1 MB, two older files kept). `notcho-ffi` exports it as the `LogFile` object, and the macOS host's `SystemLog` writes each log record and each notice to both the system log and that file. The host chooses the folder (`~/Library/Logs/<bundle id>`); `NotchoHostKit.Logs` decides what Reveal Logs shows.

## Alternatives considered

- **Rotation in `NotchoHostKit`.** Testable too, but Windows and Linux would each write their own; Swift file APIs are no simpler than `std::fs`.
- **The core tees its `Logger` to the file itself, with the folder in `CoreConfig`.** Notices, which the Swift shell logs, would miss the file unless they crossed back, and every `CoreConfig` caller would change.
- **`tracing-appender`.** Rotates by time, not size, keeps no fixed number of files without more code, and is a new dependency.

## Consequences

- One rotation, tested once, for every host; the macOS app adds a folder and two calls.
- The file is written from the core's thread and the main thread at once, so `FileLogger` holds a lock per line.
- Spec §3.2, §14.1, §15.1 and §15.6 describe the file and Reveal Logs.
