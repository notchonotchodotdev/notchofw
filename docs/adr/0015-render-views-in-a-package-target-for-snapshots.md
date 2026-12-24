# 0015. The renderer's views move into a package target, snapshot-tested

- **Status:** Accepted
- **Date:** 2026-12-24
- **Ticket:** NOT-299 (T-1502a)

## Context

Spec §17 asks for `swift-snapshot-testing` images of the shared render corpus. The SwiftUI views that draw a render tree lived in the app target, which XcodeGen generates and SwiftPM can't test, so the corpus was checked only as view models. Snapshots must also be the same on every machine, but `DateText` read the wall clock and `Text` the system locale.

## Decision

We will move `RenderViews.swift`, `TextViews.swift` and `ProgressViews.swift` into `NotchoViews`, a second target of the `NotchoHostKit` package that the app links. `RenderSnapshotTests` in `NotchoHostKitTests` draws every corpus tree with `NodeView` in an offscreen window, at 1× into a bitmap of fixed size, in the notch's dark appearance, with the `textFormatter` and `fixedNow` environment values fixing the locale, time zone and time. It compares the images with `swift-snapshot-testing` 1.19.7 (an exact pin, test target only). Recording is off unless `SNAPSHOT_TESTING_RECORD` says otherwise, so a missing reference fails.

## Alternatives considered

- **A test bundle for the Xcode app target.** Needs `xcodebuild test` and the core's XCFramework in `bun run test`, and its coverage isn't SwiftPM's.
- **Symlinking the app's files into a package.** SwiftPM targets can't reach outside the package, and the links would confuse the linters.
- **`ImageRenderer`.** Draws no AppKit-backed controls (toggle, slider, text field, bordered buttons).
- **The library's `NSView` strategy.** Its scale follows the screen, so a Retina Mac and a CI runner record different images.
- **A home-made PNG diff.** Fewer dependencies, but the spec names the library and it already has the diff, perceptual precision and record modes.

## Consequences

- The views are public where the app uses them (`SlotsView`, `PanelControls`, the environment values, `Color(NotchColor)`); `NSAppearance.notch` and `IconMap.bundled` stay in the app.
- `NotchoViews` is measured by `bun run coverage`: the snapshots cover `ProgressViews.swift`; `RenderViews.swift` and `TextViews.swift` stay allowlisted, since `SlotsView`, controls' actions, focus, VoiceOver and ticks remain manual QA.
- Resolving the package fetches swift-snapshot-testing and its dependencies (swift-syntax, swift-custom-dump, swift-issue-reporting), pinned in `Package.resolved`; only the test target builds it.
- Images can drift with a new macOS or Xcode: re-record with `SNAPSHOT_TESTING_RECORD=all` and review the diff.
- Spec §15.1 and §17 describe the target and the snapshots.
