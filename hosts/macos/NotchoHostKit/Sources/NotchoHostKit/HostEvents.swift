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

    /// The connected displays (spec §15.3).
    public static func displaysChanged(_ displays: [Display]) -> String {
        json(type: "displaysChanged", value: displays)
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
