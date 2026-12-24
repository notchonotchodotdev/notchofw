import AppKit
import NotchoHostKit
import SwiftUI

// `Text` and `DateText` (spec §10.5): the text from NotchoHostKit's `TextFormatter`, the ticks from
// `DateText.untilNextTick`. Raw SwiftUI calls only; drawn by the snapshot tests.

extension TextFormatter {
    /// The system's locale and time zone, which follow the user's settings as they change.
    static var system: TextFormatter { TextFormatter(locale: .autoupdatingCurrent, timeZone: .autoupdatingCurrent) }
}

/// A `Text`: its value, or its format in the `textFormatter` locale, drawn as it is drawn and not redrawn.
struct TextView: View {
    let text: Component.Text
    @Environment(\.textFormatter) private var formatter

    var body: some View {
        Text(string)
            .textStyle(text.style, text.weight, text.color, tabularDigits: text.tabularDigits)
            .lineLimit(text.lines)
    }

    private var string: String {
        switch text.content {
        case .value(let value): value
        case .format(let format): formatter.string(format)
        }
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
