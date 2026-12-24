/// A key the panel can receive (the protocol's `Key`, spec §6).
public enum HostKey: Sendable, Equatable {
    case escape, `return`, tab, left, right
    case character(Character)
    /// F1, F2, …
    case function(UInt8)
}

extension HostKey {
    /// A key press, by its virtual key code and the characters it typed; `nil` for a key the core
    /// doesn't know (up and down, delete, a dead key), which stays with the view.
    public init?(keyCode: UInt16, characters: String?) {
        switch Int(keyCode) {
        case 0x35: self = .escape
        case 0x24, 0x4C: self = .return  // Return, and Enter on the keypad
        case 0x30: self = .tab
        case 0x7B: self = .left
        case 0x7C: self = .right
        default:
            if let n = Hotkey.functionKeyCodes.firstIndex(of: UInt32(keyCode)) {
                self = .function(UInt8(n + 1))
                return
            }
            // AppKit types function keys as private-use characters, and some keys as control ones.
            guard let typed = characters?.first, let scalar = typed.unicodeScalars.first,
                !scalar.properties.generalCategory.isControlOrPrivate
            else { return nil }
            self = .character(typed)
        }
    }
}

extension Unicode.GeneralCategory {
    fileprivate var isControlOrPrivate: Bool { self == .control || self == .privateUse }
}

/// What the panel adapter does about key status.
public enum KeyAction: Sendable, Equatable {
    case becomeKey
    /// Resign key status and give the keyboard back to the app that had it.
    case resignKey
    /// Send the core `Focus(focused)`.
    case reportFocus(Bool)
}

/// Where a key the key panel receives goes.
public enum KeyRoute: Sendable, Equatable {
    /// To the core as a `Key` host event.
    case core
    /// To the SwiftUI view: text editing, and Tab moving focus between controls in tree order.
    case view
}

/// When the panel holds the keyboard (spec §8.3, §15.2). The core decides when the panel is
/// focused (the hotkey, a click inside) and says so in its state frames; the host makes the panel
/// key then, and on its own only when a text field takes focus, which it reports. Collapsing gives
/// the keyboard back; the system taking it away (a click in another app) is reported as focus lost.
public struct KeyFocus: Sendable {
    public private(set) var isKey = false
    private var editing = false
    /// The system took the keyboard; focused frames the core sent before it heard are stale until
    /// one says unfocused or closed.
    private var yielded = false

    public init() {}

    /// From each state frame of the notch's display: whether the panel is open, and focused.
    public mutating func panel(open: Bool, focused: Bool) -> [KeyAction] {
        if !open || !focused { yielded = false }
        if open, focused, !isKey, !yielded {
            isKey = true
            return [.becomeKey]
        }
        guard !open, isKey else { return [] }
        isKey = false
        editing = false
        return [.resignKey]
    }

    public mutating func textField(focused: Bool) -> [KeyAction] {
        editing = focused
        guard focused, !isKey else { return [] }
        isKey = true
        return [.becomeKey, .reportFocus(true)]
    }

    /// The system took key status from the panel.
    public mutating func resignedKey() -> [KeyAction] {
        guard isKey else { return [] }
        isKey = false
        editing = false
        yielded = true
        return [.reportFocus(false)]
    }

    /// Escape always reaches the core; a focused text field keeps every other key.
    public func route(_ key: HostKey) -> KeyRoute {
        switch key {
        case .escape: .core
        case .tab: .view
        default: editing ? .view : .core
        }
    }
}
