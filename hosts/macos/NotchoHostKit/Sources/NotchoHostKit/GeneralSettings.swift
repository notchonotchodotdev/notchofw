import Foundation
import Observation

/// The `display` setting (spec §15.6): where the notch is shown.
public enum DisplayChoice: Sendable, Hashable, Decodable {
    case builtIn
    case main
    case all
    /// A display by its UUID.
    case id(String)

    public init(from decoder: any Decoder) throws {
        let value = try decoder.singleValueContainer()
        if let named = try? value.decode(String.self) {
            switch named {
            case "builtIn": self = .builtIn
            case "main": self = .main
            case "all": self = .all
            // not localized: a decoding error, which is logged
            default: throw DecodingError.dataCorruptedError(in: value, debugDescription: "unknown display \(named)")
            }
        } else {
            self = .id(try value.decode(Named.self).id)
        }
    }

    private struct Named: Decodable {
        let id: String
    }

    /// As the settings file stores it.
    public var json: String {
        switch self {
        case .builtIn: #""builtIn""#
        case .main: #""main""#
        case .all: #""all""#
        // A string encodes: it can't fail.
        case .id(let id): #"{"id":\#(String(decoding: try! JSONEncoder().encode(id), as: UTF8.self))}"#
        }
    }

    /// What Settings offers: the named choices, each connected display, and the current choice
    /// when it names a display that isn't connected, so it still shows.
    public static func options(connected: [String], current: DisplayChoice) -> [DisplayChoice] {
        let options = [.builtIn, .main, .all] + connected.map(DisplayChoice.id)
        return options.contains(current) ? options : options + [current]
    }
}

/// `SMAppService`'s status of the app as a login item.
public enum LoginItemStatus: Sendable {
    case enabled
    case notRegistered
    case requiresApproval
    case notFound
}

/// The app as a login item (`SMAppService.mainApp`): an AppKit adapter.
@MainActor
public protocol LoginItem: AnyObject {
    var status: LoginItemStatus { get }
    func register() throws
    func unregister() throws
}

/// Settings → General (spec §15.6): shows the settings the core reports and sends each change to
/// the core, which applies it live; launch at login is the system's, shown as it actually is.
@MainActor
@Observable
public final class GeneralSettingsModel {
    /// The compact widths the core takes, in points.
    public static let compactWidths = 24.0...120.0

    /// The settings the core reported last; the report replaces a colour still being picked.
    public var settings = HostSettings.defaults { didSet { picked = nil } }
    /// Why the hotkey recorded last wasn't used.
    public private(set) var hotkeyProblem: String?
    public private(set) var loginStatus: LoginItemStatus
    private var loginError: String?
    /// The colour picked and not yet reported back.
    private var picked: NotchColor?
    @ObservationIgnored private var picks = 0

    @ObservationIgnored private let login: any LoginItem
    @ObservationIgnored private let conflict: @MainActor (Hotkey) -> HotkeyConflict?
    @ObservationIgnored private let run: @MainActor (CoreCommand) -> Void
    @ObservationIgnored private let later: @MainActor (@escaping @MainActor () -> Void) -> Void

    /// `conflict` checks a recorded hotkey (`Hotkeys.conflict`); `run` sends a change to the core;
    /// `later` runs a picked colour's send once the picker has rested (a fraction of a second, in the app).
    public init(
        login: any LoginItem, conflict: @escaping @MainActor (Hotkey) -> HotkeyConflict?,
        run: @escaping @MainActor (CoreCommand) -> Void, later: @escaping @MainActor (@escaping @MainActor () -> Void) -> Void
    ) {
        (self.login, self.conflict, self.run, self.later) = (login, conflict, run, later)
        loginStatus = login.status
    }

    public func setDisplay(_ choice: DisplayChoice) { set("display", choice.json) }

    /// Out of range (`compactWidths`) is not sent: the core would refuse it.
    public func setCompactWidth(_ width: Double) {
        guard Self.compactWidths.contains(width) else { return }
        set("compactWidth", "\(width)")
    }

    public func setHidesInFullScreen(_ on: Bool) { set("hideInFullScreen", "\(on)") }

    public func setHidesFromSharing(_ on: Bool) { set("hideFromSharing", "\(on)") }

    /// Sent as the user's look with only the position changed.
    public func setPosition(_ position: NotchPosition) { set("appearance", settings.appearance.setting("position", position.rawValue)) }

    /// The colour the picker shows: the one being picked, until the core reports the look.
    public var background: NotchColor { picked ?? settings.appearance.background }

    /// The colour picker's sRGB components, each clamped to 0–1, sent as `#RRGGBBAA` in the user's
    /// look. A drag picks many: only the last is sent, once `later` runs with no pick after it.
    public func setBackground(red: Double, green: Double, blue: Double, alpha: Double) {
        let hex = "#" + [red, green, blue, alpha].map { String(format: "%02X", Int((min(max($0, 0), 1) * 255).rounded())) }.joined()
        picked = NotchColor(hex)
        picks += 1
        later { [self, pick = picks] in
            if pick == picks { set("appearance", settings.appearance.setting("background", hex)) }
        }
    }

    /// The hotkey recorder's key press: sent as the hotkey unless it can't be one or conflicts.
    public func record(keyCode: UInt32, modifiers: KeyModifiers) {
        guard let hotkey = Hotkey(keyCode: keyCode, modifiers: modifiers) else {
            hotkeyProblem = String(localized: "That key can't be a hotkey: use a letter, a digit or F1–F20.", bundle: .module)
            return
        }
        hotkeyProblem = conflict(hotkey).map { $0.message(hotkey) }
        if hotkeyProblem == nil { set("hotkey", hotkey.settingJSON) }
    }

    /// On only when the system will launch the app at login.
    public var launchesAtLogin: Bool { loginStatus == .enabled }

    /// Why launch at login isn't as the user set it, if it isn't.
    public var loginNote: String? {
        if let loginError { return loginError }
        return switch loginStatus {
        case .requiresApproval:
            String(localized: "Allow notcho in System Settings → General → Login Items to launch it at login.", bundle: .module)
        case .notFound: String(localized: "Launch at login needs notcho in the Applications folder.", bundle: .module)
        case .enabled, .notRegistered: nil
        }
    }

    public func setLaunchAtLogin(_ on: Bool) {
        do {
            try on ? login.register() : login.unregister()
            loginError = nil
        } catch {
            loginError = String(localized: "Launch at login couldn't be changed: \(error.localizedDescription)", bundle: .module)
        }
        refreshLogin()
    }

    /// Reads the status again: the user can change it in System Settings at any time.
    public func refreshLogin() { loginStatus = login.status }

    private func set(_ key: String, _ value: String) { run(.setSetting(key: key, value: value)) }
}
