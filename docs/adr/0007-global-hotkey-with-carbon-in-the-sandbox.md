# 0007. Global hotkey with Carbon in the App Sandbox

- **Status:** Accepted
- **Date:** 2026-12-22
- **Ticket:** NOT-12 (S-6)

## Context

The hotkey expands and focuses the notch from Idle, Peek and Hidden, including over full screen. The default is `⌃⌥N`; it is configurable, and conflicts are reported (spec §15.2). The app runs in the App Sandbox and must not need Accessibility permission (§13.5).

Spike S-6 tested Carbon `RegisterEventHotKey` from a throwaway `LSUIElement` app on macOS 27.2.1 (Apple silicon). The app was ad-hoc signed with only `com.apple.security.app-sandbox` and the hardened runtime. Its home was `~/Library/Containers/<bundle id>/Data`, which confirms the sandbox was on. The handler is installed with `InstallEventHandler` for `kEventHotKeyPressed` on the application event target.

**Registration inside the sandbox:**

| Combination                               | `RegisterEventHotKey` result                  |
| ----------------------------------------- | --------------------------------------------- |
| `⌃⌥⌘N`, `⇧⌘F13`, `⌥N`, `⌥⇧N`, `⌃N`, `F13` | `noErr`                                       |
| `⇧N` (Shift is the only modifier)         | `-9868` (`paramErr`)                          |
| `⌘Space`, `⇧⌘3`, `⌘Tab` (system-owned)    | `noErr`                                       |
| the same combination twice in one app     | second call: `-9878` (`eventHotKeyExistsErr`) |
| the same combination in two apps          | `noErr` in both                               |

So a successful registration says nothing about a conflict with the system or with another app. Only a repeat inside our own process returns an error.

**Reading the system's shortcuts:**

- `CopySymbolicHotKeys` works in the sandbox. It returned 234 entries, 172 of them enabled, each with a key code, Carbon modifier flags and an enabled flag. It found `⌘Space` (Spotlight), `⌃⌘Space`, `⌥⌘Space` and `⇧⌘Space` as enabled.
- Reading the `com.apple.symbolichotkeys` preferences directly returns nothing in the sandbox.
- No enabled system shortcut uses `⌃⌥N` on the test machine.

**Not tested:**

- Whether each registered combination actually fires. The synthetic key-press run was stopped before it ran, so it is still open whether `⌥N`, `⌥⇧N` and the system-owned combinations ever deliver `kEventHotKeyPressed`. The Option-only cases matter because recent macOS versions are reported to refuse those for sandboxed apps.
- Which of two apps receives a combination both registered.
- macOS 14. Only the current macOS was available.

## Decision

We will use `RegisterEventHotKey` with no Accessibility permission and no extra entitlement.

- **Allowed combinations:** at least one of `⌃`, `⌥` or `⌘`, or a function key. Settings refuses Shift alone and no modifier, before calling Carbon. Settings also refuses `⌥` and `⌥⇧` as the only modifiers, since whether they fire in the sandbox is unproven and they clash with typing accented characters.
- **Conflict reporting** has three sources, checked in this order:
  1. Settings validation (the rules above).
  2. Our own registrations: `eventHotKeyExistsErr` and any other non-zero status from `RegisterEventHotKey`.
  3. The system's shortcuts: match the key code and the Carbon modifier flags (masked to `⌘⇧⌥⌃`) against the enabled entries of `CopySymbolicHotKeys`. A match is reported as a conflict, and the hotkey is not registered.

  The lookup runs at launch and whenever the user changes the hotkey. Other apps' hotkeys cannot be detected; the settings help text says so.
- **The default `⌃⌥N` stays.** It passed the system-shortcut check on the test machine. A user whose system uses it sees the conflict report.
- **Shape:** a `HotkeyRegistrar` port in `NotchoHostKit` with a pure `HotkeyValidator` (combination rules plus the symbolic-hotkey match, fully unit tested), and a thin Carbon adapter on the exclusion allowlist. The adapter unregisters the old hotkey before registering a new one, and unregisters at quit.

## Alternatives considered

- **`NSEvent.addGlobalMonitorForEvents` for key-down:** rejected. Global key monitoring needs Accessibility (or Input Monitoring) permission, which §13.5 rules out.
- **A `CGEventTap`:** rejected for the same reason, and it would see every keystroke.
- **Trying a registration as a conflict probe:** rejected. Carbon returns `noErr` for combinations the system or another app already owns.

## Consequences

- T-1403 (hotkey adapter): the Carbon adapter, the `HotkeyValidator` cases from the table above, and the `CopySymbolicHotKeys` conflict check. It also runs the first **firing** test, a manual QA item: `⌃⌥N` fires in the signed sandboxed app, on macOS 14 and the current macOS. If Option-based combinations don't fire on either version, the default changes and this ADR is superseded.
- T-405 is unaffected: the core only sees a `Hotkey` event.
- Spec §15.2 records the allowed combinations and the conflict sources.

## Amendment (2026-12-24, T-1403)

The adapter as built checks the system's shortcuts **before** Carbon, not after: settings rules, then `CopySymbolicHotKeys`, then `RegisterEventHotKey`. A hotkey the system owns is then never registered at all, rather than registered and reported. The types are named `HotkeyRegistering` (the port) and `Hotkeys` (the controller that applies the rules and reports `registered`, `cleared` or `conflict`) in place of `HotkeyRegistrar` and `HotkeyValidator`. Until the FFI hands the host stored settings (NOT-297), the app registers the default `⌃⌥N` and shows a conflict as a warning notice.
