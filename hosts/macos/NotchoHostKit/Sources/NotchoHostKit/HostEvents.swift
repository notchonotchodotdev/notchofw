import CoreGraphics
import Foundation

/// The host events the host ports answer the core with, as the protocol JSON `Core.send` takes
/// (spec §14.1, §14.2).
public enum HostEvents {
    /// The answer to the clipboard port's `readText`; `nil` when the pasteboard holds no text.
    public static func clipboardText(requestId: UInt64, text: String?) -> String {
        json(type: "clipboardText", value: ClipboardText(requestId: requestId, text: text))
    }

    /// The answer to a permission prompt: the permissions granted, by their manifest names.
    public static func permissionDecision(requestId: UInt64, granted: [String]) -> String {
        json(type: "permissionDecision", value: PermissionDecision(requestId: requestId, granted: granted))
    }

    /// The user cancelled the permission prompt: the install is declined (spec §12.3).
    public static func permissionCancelled(requestId: UInt64) -> String {
        json(type: "permissionCancelled", value: ["requestId": requestId])
    }

    /// The user clicked `plugin`'s page dot (spec §9.2).
    public static func selectPage(plugin: String) -> String {
        json(type: "selectPage", value: ["plugin": plugin])
    }

    /// The connected displays (spec §15.3).
    public static func displaysChanged(_ displays: [Display]) -> String {
        json(type: "displaysChanged", value: displays)
    }

    /// Pointer input on `display`'s notch; points are display-local.
    public static func pointer(display: String, _ kind: PointerKind) -> String {
        json(type: "pointer", value: Pointing(display: display, kind: kind))
    }

    /// The global hotkey, pressed with the pointer on `display`.
    public static func hotkey(display: String) -> String {
        json(type: "hotkey", value: ["display": display])
    }

    /// A key the key panel got, for the core (spec §15.2).
    public static func key(_ key: HostKey, modifiers: KeyModifiers) -> String {
        json(type: "key", value: Keying(key: key, modifiers: Held(modifiers)))
    }

    /// The panel took the keyboard for a text field (`true`), or another app took it (`false`).
    public static func focus(_ focused: Bool) -> String {
        json(type: "focus", value: focused)
    }

    /// The system settings that change how the notch is drawn, and the preferences plugins read; `locale` and
    /// `languages` are BCP 47, the first preferred language first.
    public static func appearanceChanged(
        reduceMotion: Bool, increaseContrast: Bool, locale: String, rightToLeft: Bool, languages: [String], dark: Bool
    ) -> String {
        json(
            type: "appearanceChanged",
            value: Appearance(
                reduceMotion: reduceMotion, increaseContrast: increaseContrast, locale: locale, rightToLeft: rightToLeft,
                languages: languages, colorScheme: dark ? "dark" : "light"))
    }

    /// A control's handler fired, from the tree at `revision` (spec §10.3).
    public static func uiEvent(revision: UInt64, handler: String, value: UiValue) -> String {
        json(type: "uiEvent", value: Firing(revision: revision, handler: handler, value: value))
    }

    public static func system(_ event: SystemEvent) -> String {
        json(type: "system", value: event)
    }

    static func json(type: String, value: some Encodable) -> String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys  // the same event is always the same text
        // Encoding strings and numbers can't fail.
        return String(decoding: try! encoder.encode(Event(type: type, value: value)), as: UTF8.self)
    }

    private struct Event<Value: Encodable>: Encodable {
        let type: String
        let value: Value
    }

    private struct ClipboardText: Encodable {
        let requestId: UInt64
        let text: String?

        private enum CodingKeys: String, CodingKey {
            case requestId, text
        }

        /// `text` is written as `null` rather than left out (`string | null` in the protocol).
        func encode(to encoder: any Encoder) throws {
            var container = encoder.container(keyedBy: CodingKeys.self)
            try container.encode(requestId, forKey: .requestId)
            try container.encode(text, forKey: .text)
        }
    }

    private struct Firing: Encodable {
        let revision: UInt64
        let handler: String
        let value: UiValue
    }

    private struct Pointing: Encodable {
        let display: String
        let kind: PointerKind
    }

    private struct Keying: Encodable {
        let key: HostKey
        let modifiers: Held
    }

    private struct Held: Encodable {
        let control, option, shift, command: Bool

        init(_ modifiers: KeyModifiers) {
            (control, option, shift, command) = (
                modifiers.contains(.control), modifiers.contains(.option), modifiers.contains(.shift), modifiers.contains(.command)
            )
        }
    }

    private struct Appearance: Encodable {
        let reduceMotion, increaseContrast: Bool
        let locale: String
        let rightToLeft: Bool
        let languages: [String]
        let colorScheme: String
    }

    private struct PermissionDecision: Encodable {
        let requestId: UInt64
        let granted: [String]
    }
}

extension SystemEvent: Encodable {
    private enum CodingKeys: String, CodingKey {
        case type, value
    }

    private struct FullScreen: Encodable {
        let display: String
        let on: Bool
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .willSleep: try container.encode("willSleep", forKey: .type)
        case .didWake: try container.encode("didWake", forKey: .type)
        case .screenLocked: try container.encode("screenLocked", forKey: .type)
        case .screenUnlocked: try container.encode("screenUnlocked", forKey: .type)
        case .clockChanged: try container.encode("clockChanged", forKey: .type)
        case .fullScreenChanged(let display, let on):
            try container.encode("fullScreenChanged", forKey: .type)
            try container.encode(FullScreen(display: display, on: on), forKey: .value)
        }
    }
}

/// The protocol's `PointerKind`.
public enum PointerKind: Sendable, Equatable, Encodable {
    case enter, exit
    /// Moved on the shape.
    case move(CGPoint)
    case click(CGPoint)
    case clickOutside

    private enum CodingKeys: String, CodingKey {
        case type, value
    }

    private struct Point: Encodable {
        let x: CGFloat
        let y: CGFloat
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .enter: try container.encode("enter", forKey: .type)
        case .exit: try container.encode("exit", forKey: .type)
        case .clickOutside: try container.encode("clickOutside", forKey: .type)
        case .move(let point):
            try container.encode("move", forKey: .type)
            try container.encode(Point(x: point.x, y: point.y), forKey: .value)
        case .click(let point):
            try container.encode("click", forKey: .type)
            try container.encode(Point(x: point.x, y: point.y), forKey: .value)
        }
    }
}

extension HostKey: Encodable {
    private enum CodingKeys: String, CodingKey {
        case type, value
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .escape: try container.encode("escape", forKey: .type)
        case .return: try container.encode("return", forKey: .type)
        case .tab: try container.encode("tab", forKey: .type)
        case .left: try container.encode("left", forKey: .type)
        case .right: try container.encode("right", forKey: .type)
        case .character(let character):
            try container.encode("character", forKey: .type)
            try container.encode(String(character), forKey: .value)
        case .function(let n):
            try container.encode("function", forKey: .type)
            try container.encode(n, forKey: .value)
        }
    }
}
