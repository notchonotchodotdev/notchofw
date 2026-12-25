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

/// A `Sparkline`: `Component.Sparkline`'s line, area or bars scaled to its box, 64 × 20 pt unless the
/// layout sizes it, never mirrored (spec §10.5). The line strokes past the box's edges, as the
/// simulator's SVG does. VoiceOver reads it as an image with the plugin's value, else its summary.
struct SparklineView: View {
    let sparkline: Component.Sparkline
    let node: RenderNode

    var body: some View {
        let color = sparkline.color.map(Color.init) ?? .accentColor
        ZStack {
            Polygon(points: sparkline.area, closed: true).fill(color.opacity(0.25))
            Bars(bars: sparkline.bars).fill(color)
            Polygon(points: sparkline.points, closed: false)
                .stroke(color, style: StrokeStyle(lineWidth: sparkline.lineWidth, lineCap: .round, lineJoin: .round))
        }
        // SwiftUI mirrors a shape in a right-to-left language; time runs left to right in every one.
        .environment(\.layoutDirection, .leftToRight)
        .frame(width: node.layout.width == nil ? 64 : nil, height: node.layout.height == nil ? 20 : nil)
        .accessibilityElement()
        .accessibilityAddTraits(.isImage)
        .accessibilityValue(node.accessibilityValue ?? sparkline.summary ?? "")
    }
}

/// `points` in a 1 × 1 box, scaled to the shape's.
private struct Polygon: Shape {
    let points: [CGPoint]
    let closed: Bool

    func path(in rect: CGRect) -> Path {
        var path = Path()
        path.addLines(points.map { CGPoint(x: rect.minX + $0.x * rect.width, y: rect.minY + $0.y * rect.height) })
        if closed { path.closeSubpath() }
        return path
    }
}

private struct Bars: Shape {
    let bars: [CGRect]

    func path(in rect: CGRect) -> Path {
        Path { path in
            for bar in bars {
                path.addRect(
                    CGRect(
                        x: rect.minX + bar.minX * rect.width, y: rect.minY + bar.minY * rect.height, width: bar.width * rect.width,
                        height: bar.height * rect.height))
            }
        }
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
