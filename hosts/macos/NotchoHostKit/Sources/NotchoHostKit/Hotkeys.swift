import Foundation

/// Carbon's modifier flags (`cmdKey`, `shiftKey`, `optionKey`, `controlKey`), as `RegisterEventHotKey`
/// takes them and `CopySymbolicHotKeys` reports them.
public struct KeyModifiers: OptionSet, Sendable, Hashable {
    public let rawValue: UInt32

    public init(rawValue: UInt32) { self.rawValue = rawValue }

    public static let command = Self(rawValue: 1 << 8)
    public static let shift = Self(rawValue: 1 << 9)
    public static let option = Self(rawValue: 1 << 11)
    public static let control = Self(rawValue: 1 << 12)

    static let all: Self = [.command, .shift, .option, .control]
}

/// The global hotkey as Carbon registers it (spec §15.2, ADR 0007): a virtual key code and modifiers.
public struct Hotkey: Sendable, Equatable, CustomStringConvertible {
    /// `⌃⌥N`.
    public static let standard = Hotkey(key: "N", modifiers: [.control, .option])!

    /// Carbon's virtual key code.
    public let keyCode: UInt32
    public let modifiers: KeyModifiers
    /// `N`, `7` or `F13`.
    private let key: String

    /// The `hotkey` setting's JSON, `{ "key", "modifiers" }` (spec §15.6); `nil` for a key that
    /// is not a letter, a digit or F1–F20, or a modifier the setting doesn't name.
    public init?(setting json: String) {
        guard let wire = try? JSONDecoder().decode(Wire.self, from: Data(json.utf8)) else { return nil }
        self.init(wire: wire)
    }

    init?(wire: Wire) {
        let names: [String: KeyModifiers] = ["control": .control, "option": .option, "shift": .shift, "command": .command]
        var modifiers: KeyModifiers = []
        for name in wire.modifiers {
            guard let modifier = names[name] else { return nil }
            modifiers.insert(modifier)
        }
        self.init(key: wire.key.uppercased(), modifiers: modifiers)
    }

    /// The key the user pressed in the hotkey recorder; `nil` for one that can't be a hotkey.
    public init?(keyCode: UInt32, modifiers: KeyModifiers) {
        guard let key = Self.keyCodes.first(where: { $0.value == keyCode })?.key else { return nil }
        self.init(key: key, modifiers: modifiers)
    }

    private init?(key: String, modifiers: KeyModifiers) {
        guard let keyCode = Self.keyCodes[key] else { return nil }
        (self.key, self.keyCode, self.modifiers) = (key, keyCode, modifiers)
    }

    /// Settings' rules (ADR 0007): `⌃` or `⌘`, alone or with `⌥`/`⇧`, or a function key with any.
    /// Shift alone and no modifier type characters; `⌥` and `⌥⇧` alone type accented ones and
    /// aren't proven to fire in the sandbox.
    public var isAllowed: Bool {
        key.count > 1 || !modifiers.isDisjoint(with: [.control, .command])
    }

    /// The way macOS shows a shortcut: `⌃⌥⇧⌘`, then the key.
    public var description: String {
        let symbols: [(KeyModifiers, String)] = [(.control, "⌃"), (.option, "⌥"), (.shift, "⇧"), (.command, "⌘")]
        return symbols.filter { modifiers.contains($0.0) }.map(\.1).joined() + key
    }

    /// The `hotkey` setting's JSON, modifiers in the order macOS shows them.
    public var settingJSON: String {
        let names: [(KeyModifiers, String)] = [(.control, "control"), (.option, "option"), (.shift, "shift"), (.command, "command")]
        let modifiers = names.filter { self.modifiers.contains($0.0) }.map { #""\#($0.1)""# }.joined(separator: ",")
        return #"{"key":"\#(key)","modifiers":[\#(modifiers)]}"#
    }

    /// Positions on the ANSI keyboard (Carbon's `kVK_ANSI_*` and `kVK_F*`).
    /// shortcut: a letter is found at its ANSI position, not the user's layout; translate through
    /// the current layout (`UCKeyTranslate`) if users of other layouts report the wrong key.
    private static let keyCodes: [String: UInt32] = {
        let letters: [Character: UInt32] = [
            "A": 0x00, "S": 0x01, "D": 0x02, "F": 0x03, "H": 0x04, "G": 0x05, "Z": 0x06, "X": 0x07, "C": 0x08, "V": 0x09,
            "B": 0x0B, "Q": 0x0C, "W": 0x0D, "E": 0x0E, "R": 0x0F, "Y": 0x10, "T": 0x11, "1": 0x12, "2": 0x13, "3": 0x14,
            "4": 0x15, "6": 0x16, "5": 0x17, "9": 0x19, "7": 0x1A, "8": 0x1C, "0": 0x1D, "O": 0x1F, "U": 0x20, "I": 0x22,
            "P": 0x23, "L": 0x25, "J": 0x26, "K": 0x28, "N": 0x2D, "M": 0x2E,
        ]
        var codes = Dictionary(uniqueKeysWithValues: letters.map { (String($0.key), $0.value) })
        for (n, code) in functionKeyCodes.enumerated() { codes["F\(n + 1)"] = code }
        return codes
    }()

    /// F1 to F20 (`kVK_F1` …).
    static let functionKeyCodes: [UInt32] = [
        0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F, 0x69, 0x6B, 0x71, 0x6A, 0x40, 0x4F, 0x50, 0x5A,
    ]

    struct Wire: Decodable {
        let key: String
        let modifiers: [String]
    }
}

/// An entry of `CopySymbolicHotKeys`: one of the system's keyboard shortcuts.
public struct SystemShortcut: Sendable, Equatable {
    public let keyCode: UInt32
    /// Carbon modifier flags, with whatever other bits the system sets.
    public let modifiers: UInt32
    public let enabled: Bool

    public init(keyCode: UInt32, modifiers: UInt32, enabled: Bool) {
        (self.keyCode, self.modifiers, self.enabled) = (keyCode, modifiers, enabled)
    }

    func takes(_ hotkey: Hotkey) -> Bool {
        enabled && keyCode == hotkey.keyCode && KeyModifiers(rawValue: modifiers).intersection(.all) == hotkey.modifiers
    }
}

/// Registers the global hotkey with Carbon: an AppKit adapter.
@MainActor
public protocol HotkeyRegistering: AnyObject {
    /// The system's shortcuts (`CopySymbolicHotKeys`); none when they can't be read.
    func systemShortcuts() -> [SystemShortcut]
    /// `RegisterEventHotKey`'s status: 0 when registered.
    func register(_ hotkey: Hotkey) -> Int32
    /// Unregisters the hotkey, if one is registered.
    func unregister()
}

/// Why a hotkey isn't registered (ADR 0007), in the order it is checked: the system's shortcuts
/// before Carbon, so a taken hotkey is never registered.
public enum HotkeyConflict: Sendable, Equatable {
    /// Settings' rules refuse it.
    case notAllowed
    /// One of the system's enabled shortcuts uses it. Other apps' hotkeys can't be detected.
    case system
    /// Carbon refused it: `eventHotKeyExistsErr` (-9878) when we hold it already.
    case registration(status: Int32)

    /// What the user is told.
    public func message(_ hotkey: Hotkey) -> String {
        let name = String(describing: hotkey)
        return switch self {
        case .notAllowed:
            String(localized: "The hotkey \(name) needs ⌃ or ⌘, or a function key. Choose another in Settings.", bundle: .module)
        // A code, not a number to format: "-9878", not "-9,878".
        case .registration(let status):
            String(
                localized: "The hotkey \(name) couldn't be registered (error \(String(status))). Choose another in Settings.",
                bundle: .module)
        case .system: String(localized: "The hotkey \(name) is a system shortcut. Choose another in Settings.", bundle: .module)
        }
    }
}

public enum HotkeyOutcome: Sendable, Equatable {
    case registered
    case cleared
    case conflict(HotkeyConflict)
}

/// The global hotkey (spec §15.2, ADR 0007): sets it, at launch and whenever the setting changes,
/// reporting a conflict instead of registering it; a press opens the notch on the display the
/// user is on.
@MainActor
public final class Hotkeys {
    /// The hotkey registered, if any.
    public private(set) var current: Hotkey?

    private let registrar: any HotkeyRegistering
    private let display: @MainActor () -> String?
    private let send: @MainActor (String) -> Void

    /// `display` is the display the pointer is on; `send` gets each host event as protocol JSON.
    public init(
        registrar: any HotkeyRegistering, display: @escaping @MainActor () -> String?, send: @escaping @MainActor (String) -> Void
    ) {
        self.registrar = registrar
        self.display = display
        self.send = send
    }

    /// Replaces the hotkey with `hotkey`, or with none when it is `nil`. The old one goes first,
    /// so a conflict leaves no hotkey registered.
    public func set(_ hotkey: Hotkey?) -> HotkeyOutcome {
        registrar.unregister()
        current = nil
        guard let hotkey else { return .cleared }
        if let conflict = conflict(hotkey) { return .conflict(conflict) }
        let status = registrar.register(hotkey)
        guard status == 0 else { return .conflict(.registration(status: status)) }
        current = hotkey
        return .registered
    }

    /// Why `hotkey` can't be registered, as far as is known before registering it: settings'
    /// rules, then the system's shortcuts.
    public func conflict(_ hotkey: Hotkey) -> HotkeyConflict? {
        guard hotkey.isAllowed else { return .notAllowed }
        return registrar.systemShortcuts().contains(where: { $0.takes(hotkey) }) ? .system : nil
    }

    /// Carbon's `kEventHotKeyPressed`.
    public func pressed() {
        guard let display = display() else { return }
        send(HostEvents.hotkey(display: display))
    }
}
