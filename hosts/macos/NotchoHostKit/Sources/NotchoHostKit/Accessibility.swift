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
        case .menu(let menu): return menu.label
        case .menuItem(let item): return item.label
        case .toggle(let toggle): return toggle.label
        case .textField(let field): return field.placeholder
        default: return Self.joined(children.map { $0.spokenText(formatter, now: now) })
        }
    }

    /// The compact slots as VoiceOver reads them: one element, the leading slot then the trailing.
    public static func compactSummary(_ leading: RenderNode?, _ trailing: RenderNode?, _ formatter: TextFormatter, now: Date) -> String? {
        joined([leading, trailing].map { $0?.spokenText(formatter, now: now) })
    }

    /// What VoiceOver is told of the node besides what it reads: its role, whether it is selected
    /// (`selected`, or `checked` on a checkbox or radio), dimmed and its value. Nil when it is hidden
    /// (`accessibilityHidden` wins) or sets none of them. `disabled` dims a node that isn't a control:
    /// SwiftUI reads only a disabled view as dimmed, so on a control it would stop input too.
    public var accessibilityDescription: AccessibilityDescription? {
        let state = accessibilityState
        guard !accessibilityHidden, accessibilityRole != nil || state != AccessibilityState() || accessibilityValue != nil else {
            return nil
        }
        let checkable = accessibilityRole == .checkbox || accessibilityRole == .radio
        return AccessibilityDescription(
            role: accessibilityRole,
            selected: state.selected == true || (checkable && state.checked == true),
            dimmed: state.disabled == true && !isControl,
            value: accessibilityValue)
    }

    /// The components that take input.
    public var isControl: Bool {
        switch component {
        case .button, .toggle, .slider, .textField, .pressable, .menu: true
        default: false
        }
    }

    /// The controls Tab moves between, in tree order: each enabled `Button`, `Toggle`, `Slider`,
    /// `TextField`, `Menu` (not its items, in its popup) and `Pressable` (before what it holds) outside an `accessibilityHidden` subtree, as the identities from the root down.
    public var focusOrder: [[Identity]] {
        if accessibilityHidden { return [] }
        let own: [[Identity]] = isControl && isEnabled ? [[]] : []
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

/// What a node is to assistive technology (spec §19), as the protocol spells it.
public enum AccessibilityRole: String, Sendable, Decodable {
    case button, checkbox, radio, tab, link, header, image, progressbar, adjustable, alert
}

/// A node's `accessibilityState`; a key left out is not said.
public struct AccessibilityState: Sendable, Equatable, Decodable {
    public var selected: Bool?
    public var checked: Bool?
    public var disabled: Bool?

    public init(selected: Bool? = nil, checked: Bool? = nil, disabled: Bool? = nil) {
        (self.selected, self.checked, self.disabled) = (selected, checked, disabled)
    }
}

/// `RenderNode.accessibilityDescription`.
public struct AccessibilityDescription: Sendable, Equatable {
    public var role: AccessibilityRole?
    public var selected: Bool
    public var dimmed: Bool
    public var value: String?

    public init(role: AccessibilityRole?, selected: Bool, dimmed: Bool, value: String?) {
        (self.role, self.selected, self.dimmed, self.value) = (role, selected, dimmed, value)
    }
}
