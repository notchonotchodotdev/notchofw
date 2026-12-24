# Coverage allowlist

Files listed here are measured and reported, but don't fail the 100 % coverage gate (spec §3.1).

Rules:

- Every entry needs a one-line reason, and adding one needs review.
- Entries must be relative to the repository root and must match at least one file.
- The gate warns when an entry is no longer needed because the file is fully covered.

| Path                                          | Reason                                                                                                                                                                                                                                                                      |
| --------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `tooling/gates/src/bin.ts`                    | Process entry point (composition root): it only wires real ports into `main`, and runs in child processes, which V8 coverage can't see. Exercised by `bun run verify-gates`.                                                                                                |
| `packages/cli/src/bin.ts`                     | Process entry point (composition root) of the `notcho` command: it only wires real ports and the commands into `main`.                                                                                                                                                      |
| `packages/create-notcho-app/src/bin.ts`       | Process entry point (composition root) of `create-notcho-app`: it only wires real ports into `create`.                                                                                                                                                                      |
| `apps/simulator/src/main.ts`                  | Browser entry point (composition root) of the simulator page: it only wires the browser's socket, timers, frames, clock and locale into the tested client, store and page.                                                                                                  |
| `crates/notcho-ffi/src/foreign.rs`            | Only declarations of the host ports; UniFFI generates the Swift side's callback glue at each trait, which only the Swift tests in `hosts/macos/NotchoCoreFFI` call.                                                                                                         |
| `hosts/macos/NotchoHost/SystemServices.swift` | AppKit adapters behind the host ports (NSPasteboard, NSWorkspace, UNUserNotificationCenter, the NSAlert permission prompt): raw system calls only, decisions in NotchoHostKit; manual QA.                                                                                   |
| `hosts/macos/NotchoHost/Screens.swift`        | Reads NSScreen and CGDisplay values into NotchoHostKit's `Screen`: raw system calls only; manual QA.                                                                                                                                                                        |
| `hosts/macos/NotchoHost/SystemEvents.swift`   | Reads the window list and wires NSWorkspace, distributed and local notifications into NotchoHostKit's `SystemMonitor`: raw system calls only; manual QA.                                                                                                                    |
| `hosts/macos/NotchoHost/Panels.swift`         | The NSPanel per display and the SwiftUI views that draw and animate the notch (fill, border, shadow, spring, cross-fade, named colours): raw AppKit and SwiftUI calls only, placement, shape and look decided by NotchoHostKit's `NotchPanels` and `StateFrame`; manual QA. |
| `hosts/macos/NotchoHost/MouseMonitors.swift`  | Wires the global and local NSEvent mouse monitors into NotchoHostKit's `Mouse`, which decides: raw system calls only; manual QA.                                                                                                                                            |
| `hosts/macos/NotchoHost/CarbonHotkeys.swift`  | The Carbon global hotkey (`RegisterEventHotKey`, its event handler, `CopySymbolicHotKeys`): raw system calls only, the rules, conflicts and events decided by NotchoHostKit's `Hotkeys`; manual QA.                                                                         |
