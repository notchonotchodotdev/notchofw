import AppKit
import NotchoHostKit
import SwiftUI

// `Text` and `DateText` (spec §10.5): the text from NotchoHostKit's `TextFormatter`, the ticks from
// `DateText.untilNextTick`. Raw SwiftUI calls only; drawn by the snapshot tests.

extension TextFormatter {
    /// The system's locale and time zone, which follow the user's settings as they change.
    static var system: TextFormatter { TextFormatter(locale: .autoupdatingCurrent, timeZone: .autoupdatingCurrent) }
}

/// A `Text`: its value, or its format in the `textFormatter` locale, drawn as it is drawn and not
/// redrawn; with a `marquee`, on one line that scrolls while it doesn't fit.
struct TextView: View {
    let text: Component.Text
    @Environment(\.textFormatter) private var formatter

    var body: some View {
        let styled = Text(string).textStyle(text.style, text.weight, text.color, tabularDigits: text.tabularDigits)
        if let marquee = text.marquee {
            MarqueeView(text: styled, marquee: marquee)
        } else {
            styled.lineLimit(text.lines)
        }
    }

    private var string: String {
        switch text.content {
        case .value(let value): value
        case .format(let format): formatter.string(format)
        }
    }
}

/// A marquee `Text` (`Component.Text.Marquee`): one line as wide as the text or its box, whichever
/// is less, the text moving toward its start while it overflows, a copy following. It ticks only
/// while it overflows and is drawn: the expanded slot's view leaves when the panel collapses, and
/// starts again from its delay when it shows. Under Reduce Motion it stays still, truncated; in
/// snapshots (`fixedNow`) it is drawn at its start. A custom layout mirrors in a right-to-left
/// language, so there it starts at the right and moves right.
private struct MarqueeView: View {
    let text: Text
    let marquee: Component.Text.Marquee
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.fixedNow) private var fixedNow
    @State private var widths = (text: CGFloat(0), box: CGFloat(0))
    @State private var start = Date()

    var body: some View {
        if reduceMotion {
            text.lineLimit(1).truncationMode(.tail)
        } else {
            let still = fixedNow != nil || !marquee.scrolls(textWidth: widths.text, boxWidth: widths.box)
            TimelineView(.animation(paused: still)) { context in
                MarqueeLayout(marquee: marquee, elapsed: still ? 0 : context.date.timeIntervalSince(start)) {
                    text.fixedSize()
                    text.fixedSize().accessibilityHidden(true)
                }
            }
            .clipped()
            .background { text.fixedSize().hidden().onGeometryChange(for: CGFloat.self, of: \.size.width) { widths.text = $0 } }
            .onGeometryChange(for: CGFloat.self, of: \.size.width) { widths.box = $0 }
            .onAppear { start = Date() }
        }
    }
}

/// The text, then its copy `Marquee.gap` behind, moved by `Marquee.offset`; as wide as the text, at
/// most what it is offered.
private struct MarqueeLayout: SwiftUI.Layout {
    let marquee: Component.Text.Marquee
    let elapsed: TimeInterval

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let text = subviews[0].sizeThatFits(.unspecified)
        return CGSize(width: min(text.width, proposal.width ?? text.width), height: text.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let width = subviews[0].sizeThatFits(.unspecified).width
        let x = bounds.minX - marquee.offset(elapsed: elapsed, textWidth: width, boxWidth: bounds.width)
        subviews[0].place(at: CGPoint(x: x, y: bounds.minY), proposal: .unspecified)
        subviews[1].place(at: CGPoint(x: x + width + Component.Text.Marquee.gap, y: bounds.minY), proposal: .unspecified)
    }
}

/// A `DateText`, redrawn on each wall-clock second while it changes, and at once when the system
/// clock or time zone does.
struct DateTextView: View {
    let text: Component.DateText
    @Environment(\.textFormatter) private var formatter
    @Environment(\.fixedNow) private var fixedNow
    @State private var now = Date()

    var body: some View {
        Text(formatter.string(text, now: fixedNow ?? now))
            .textStyle(text.textStyle, text.weight, text.color, tabularDigits: text.tabularDigits)
            .task(id: text) {
                now = Date()
                while let wait = text.untilNextTick(at: now) {
                    do { try await Task.sleep(for: .seconds(wait)) } catch { return }
                    now = Date()
                }
            }
            .onReceive(NotificationCenter.default.publisher(for: .NSSystemClockDidChange)) { _ in now = Date() }
            .onReceive(NotificationCenter.default.publisher(for: .NSSystemTimeZoneDidChange)) { _ in now = Date() }
    }
}

extension Text {
    /// The text props `Text` and `DateText` share (spec §10.5).
    fileprivate func textStyle(
        _ style: Component.Text.Style, _ weight: Component.Text.Weight, _ color: NotchColor?, tabularDigits: Bool
    ) -> Text {
        let text = font(style.font.weight(weight.font)).foregroundStyle(color.map(Color.init) ?? .primary)
        return tabularDigits ? text.monospacedDigit() : text
    }
}

extension Component.Text.Style {
    fileprivate var font: Font {
        switch self {
        case .largeTitle: .largeTitle
        case .title: .title
        case .headline: .headline
        case .body: .body
        case .callout: .callout
        case .subheadline: .subheadline
        case .footnote: .footnote
        case .caption: .caption
        }
    }
}

extension Component.Text.Weight {
    fileprivate var font: Font.Weight {
        switch self {
        case .regular: .regular
        case .medium: .medium
        case .semibold: .semibold
        case .bold: .bold
        }
    }
}
