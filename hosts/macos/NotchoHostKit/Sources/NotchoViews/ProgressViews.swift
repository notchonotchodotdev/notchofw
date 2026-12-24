import NotchoHostKit
import SwiftUI

// `ProgressBar`, `ProgressRing` and `List` (spec §10.5): how full and the indeterminate arc from
// NotchoHostKit's `fraction` and `arc`. Raw SwiftUI calls only; drawn by the snapshot tests.

/// The system's linear progress bar; an indeterminate one animates on its own.
struct ProgressBarView: View {
    let bar: Component.ProgressBar

    var body: some View {
        Group {
            if let fraction = bar.fraction {
                ProgressView(value: fraction)
            } else {
                ProgressView()
            }
        }
        .progressViewStyle(.linear)
        .tint(bar.color.map(Color.init))
    }
}

/// A track and an arc from the top, clockwise; an indeterminate ring spins a quarter arc, which
/// holds still under Reduce Motion.
struct ProgressRingView: View {
    let ring: Component.ProgressRing
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let color = ring.color.map(Color.init) ?? .accentColor
        let stroke = StrokeStyle(lineWidth: ring.lineWidth, lineCap: .round)
        TimelineView(.animation(paused: ring.fraction != nil || reduceMotion)) { context in
            let turn =
                ring.fraction == nil && !reduceMotion ? context.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 1) : 0
            ZStack {
                Circle().inset(by: ring.lineWidth / 2).stroke(color.opacity(0.25), style: stroke)
                Circle().inset(by: ring.lineWidth / 2).trim(from: 0, to: ring.arc).stroke(color, style: stroke)
                    .rotationEffect(.degrees(turn * 360 - 90))
            }
        }
        .frame(width: ring.size, height: ring.size)
        .accessibilityElement()
        .accessibilityAddTraits(.updatesFrequently)
        .accessibilityValue(ring.fraction.map { $0.formatted(.percent.precision(.fractionLength(0))) } ?? "")
    }
}

/// A `List`'s rows, scrolling when they are taller than the space the panel gives it.
struct ListView: View {
    let rows: [RenderNode]

    var body: some View {
        ScrollView(.vertical) {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(rows) { NodeView(node: $0) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .scrollBounceBehavior(.basedOnSize)
    }
}
