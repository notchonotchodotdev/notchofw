# Renderer parity

The simulator's renderer (`apps/simulator/src/render`) and the macOS SwiftUI renderer (`hosts/macos/NotchoHostKit`) draw the same trees. Both are checked against one corpus, `crates/notcho-protocol/tests/fixtures/render-corpus.json` (spec §17): each case's `expect` holds what every renderer must draw it as — the component structure, a root stack's direction, spacing, align and justify, the root's padding, width and height, and whether rows are mirrored. `LayoutTests.swift` and `apps/simulator/test/render-corpus.test.ts` check it. Image snapshots of both renderers are still to come (NOT-299).

## Known differences

- **Right-to-left.** NotchoHostKit mirrors rows for a right-to-left locale (`rightToLeft(language:)`). The simulator mirrors them when its right-to-left view toggle is on; it does not read the case's `locale`.
- **Growing children.** The simulator shares a stack's free space by each child's `grow` ratio (CSS `flex-grow`); SwiftUI shares it equally (spec §15.1). In `row-grow` (`grow` 1 and 2) the simulator gives `B` twice the space `A` gets; the Mac gives both the same (NOT-313).
- **`minWidth` above `maxWidth`.** CSS lets `minWidth` win; `Layout.clampedWidth` lets `maxWidth` win. No corpus case sets both that way yet (NOT-314).
