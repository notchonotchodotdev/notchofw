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

## Amendment: one reference set per macOS version (NOT-376, T-1502d)

The references recorded on the dev Mac (macOS 27.2) failed on CI's `xcode-27` runner (macOS 27.0.1), 11 of 12 images. Two causes, measured with a pixel diff of the runner's images (the job's `swiftui-snapshot-failures` artifact) against the references:

- **The dev Mac's accessibility settings.** It has Increase Contrast and Reduce Transparency on, and AppKit's controls and label colours follow them, not the view's appearance: white text instead of 85 % white, outlined switches, a lighter slider and fills. That was 1–19 % of each image's pixels, by up to 237 of 255.
- **The macOS version.** With those settings off, the images without text or controls (`column-stretch`, `overlay-bottom-end`, `row-end`, `row-grow`) match the runner's to the pixel; the rest still differ in 0.8–13 % of their pixels, by up to 182: glyphs and SF Symbols placed up to 0.8 pt apart with about 5–10 % more ink on 27.0, and the switch and slider knobs drawn darker. The layout is the same; the rasterisation isn't.

We now turn Increase Contrast and Reduce Transparency off for the test process (`UserDefaults`' argument domain, which AppKit reads them from first; the user's settings are untouched), and name each reference after the macOS minor version that drew it (`corpusTreeDrawsAsRecorded-name.macos-27-2-row-grow.png`). The dev Mac compares against its version's set and the runner against its own, still at 99.5 % of pixels, each 98 % alike: padding every tree by 1 pt still fails 11 of the 12 images.

Rejected: a tolerance wide enough for the version difference (`row-centred` would need under 87 % of pixels alike), which a 1 pt layout shift would pass too; drawing without glyphs, which would leave text, symbols and controls untested; and the runner as the only recorder, which would leave the dev Mac unable to run the snapshots.

A new runner image on another macOS minor version fails with missing references. To add its set, copy the nearest version's images under the new name in a pull request; the job fails, uploads what it drew as `swiftui-snapshot-failures`, and those images, once reviewed, are the new set. Drop a version's set when neither the dev Mac nor CI runs it.
