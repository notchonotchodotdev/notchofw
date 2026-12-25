import Foundation

/// What VoiceOver reads and where Tab goes (spec §19, §15.2).
extension RenderNode {
    /// What VoiceOver reads for the node: its `accessibilityLabel`, else its text content (a
    /// `Text`, a `DateText`, a `Button`'s or `Toggle`'s label, a `TextField`'s placeholder), else its
    /// children's, in tree order. Nothing for an `accessibilityHidden` subtree or a node with no text.
    public func spokenText(_ formatter: TextFormatter, now: Date) -> String? {
        if accessibilityHidden { return nil }
        if let accessibilityLabel { return accessibilityLabel }
        switch component {
        case .text(let text):
            switch text.content {
            case .value(let value): return value
            case .format(let format): return formatter.string(format)
            }
        case .dateText(let text): return formatter.string(text, now: now)
        case .button(let button): return button.label
        case .toggle(let toggle): return toggle.label
        case .textField(let field): return field.placeholder
        default: return Self.joined(children.map { $0.spokenText(formatter, now: now) })
        }
    }

    /// The compact slots as VoiceOver reads them: one element, the leading slot then the trailing.
    public static func compactSummary(_ leading: RenderNode?, _ trailing: RenderNode?, _ formatter: TextFormatter, now: Date) -> String? {
        joined([leading, trailing].map { $0?.spokenText(formatter, now: now) })
    }

    /// The controls Tab moves between, in tree order: each enabled `Button`, `Toggle`, `Slider`,
    /// `TextField` and `Pressable` (before what it holds) outside an `accessibilityHidden` subtree, as the identities from the root down.
    public var focusOrder: [[Identity]] {
        if accessibilityHidden { return [] }
        let own: [[Identity]] =
            switch component {
            case .button, .toggle, .slider, .textField, .pressable: isEnabled ? [[]] : []
            default: []
            }
        return own + children.flatMap { child in child.focusOrder.map { [child.id] + $0 } }
    }

    /// Where Tab (or Shift-Tab, `backward`) moves focus from `current`, wrapping around; from no
    /// control, or one the tree no longer has, to the first (or last). Nil when there are none.
    public func nextFocus(after current: [Identity]?, backward: Bool) -> [Identity]? {
        let order = focusOrder
        guard !order.isEmpty else { return nil }
        guard let index = current.flatMap(order.firstIndex(of:)) else { return backward ? order.last : order.first }
        return order[(index + (backward ? order.count - 1 : 1)) % order.count]
    }

    private static func joined(_ parts: [String?]) -> String? {
        let parts = parts.compactMap { $0 }
        return parts.isEmpty ? nil : parts.joined(separator: ", ")
    }
}
