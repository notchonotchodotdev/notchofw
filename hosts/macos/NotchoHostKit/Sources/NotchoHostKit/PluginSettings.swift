import Foundation
import Observation

/// One installed plugin as the core reports it (spec §14.1, `PluginsObserver`).
public struct InstalledPlugin: Sendable, Equatable, Identifiable, Decodable {
    public let id: String
    public let name: String
    public let version: String
    public let enabled: Bool
    /// Permissions by their manifest names.
    public let requested: [String]
    public let granted: [String]
    /// Why crashes or code that couldn't start disabled it.
    public let error: String?
    /// The guest app it runs from (spec §15.8); `nil` for one installed here.
    public let from: String?
    /// The key that signed it was revoked (ADR 0031); an older core's list leaves it out.
    public let revoked: Bool
    /// A marketplace blocked its version (ADR 0031); an older core's list leaves it out.
    public let blocked: Bool
    /// A paid plugin's license state as the core names it (ADR 0033); `nil` for a free plugin.
    public let license: String?
    /// The days a paid plugin's trial has left; `nil` otherwise, or from an older core.
    public let trialDays: Int?
    /// A paid plugin's device key's fingerprint, which the buy and restore pages show too (NOT-543); `nil` otherwise,
    /// or from an older core.
    public let device: String?

    public init(
        id: String, name: String, version: String, enabled: Bool, requested: [String], granted: [String], error: String?,
        from: String? = nil, revoked: Bool = false, blocked: Bool = false, license: String? = nil, trialDays: Int? = nil,
        device: String? = nil
    ) {
        (self.id, self.name, self.version, self.enabled) = (id, name, version, enabled)
        (self.requested, self.granted, self.error, self.from, self.revoked) = (requested, granted, error, from, revoked)
        (self.blocked, self.license, self.trialDays, self.device) = (blocked, license, trialDays, device)
    }

    private enum CodingKeys: String, CodingKey {
        case id, name, version, enabled, requested, granted, error, from, revoked, blocked, license, trialDays, device
    }

    public init(from decoder: any Decoder) throws {
        let keys = try decoder.container(keyedBy: CodingKeys.self)
        try self.init(
            id: keys.decode(String.self, forKey: .id), name: keys.decode(String.self, forKey: .name),
            version: keys.decode(String.self, forKey: .version), enabled: keys.decode(Bool.self, forKey: .enabled),
            requested: keys.decode([String].self, forKey: .requested), granted: keys.decode([String].self, forKey: .granted),
            error: keys.decodeIfPresent(String.self, forKey: .error), from: keys.decodeIfPresent(String.self, forKey: .from),
            revoked: keys.decodeIfPresent(Bool.self, forKey: .revoked) ?? false,
            blocked: keys.decodeIfPresent(Bool.self, forKey: .blocked) ?? false,
            license: keys.decodeIfPresent(String.self, forKey: .license),
            trialDays: keys.decodeIfPresent(Int.self, forKey: .trialDays),
            device: keys.decodeIfPresent(String.self, forKey: .device))
    }

    /// Shown in Settings under a paid plugin's license: its device, as the buy and restore pages show it (NOT-543).
    public var deviceLine: String? { device.map { String(localized: "This device: \($0)", bundle: .module) } }

    /// Shown under a guest app's plugin in Settings: where it comes from.
    public var source: String? { from.map { String(localized: "from \($0)", bundle: .module) } }

    /// Shown in Settings beside Uninstall… for a plugin whose key was revoked or whose version was blocked.
    public var warning: String? {
        let warnings = [
            revoked
                ? String(
                    localized:
                        "The key that signed it was revoked, so it may not be what its developer made. Uninstall it unless you trust this copy.",
                    bundle: .module) : nil,
            blocked ? String(localized: "The marketplace blocked this version. Update it, or uninstall it.", bundle: .module) : nil,
        ].compactMap { $0 }
        return warnings.isEmpty ? nil : warnings.joined(separator: "\n")
    }

    /// A paid plugin's license state for Settings, and whether it lets the plugin run; `nil` for a free plugin or a
    /// state this host doesn't know.
    public var licenseStatus: (text: String, runs: Bool)? {
        switch license {
        case "trial":
            switch trialDays {
            case 1: (String(localized: "Trial: 1 day left", bundle: .module), true)
            case let days?: (String(localized: "Trial: \(days) days left", bundle: .module), true)
            case nil: (String(localized: "Trial", bundle: .module), true)
            }
        case "licensed": (String(localized: "Licensed", bundle: .module), true)
        case "grace": (String(localized: "Licensed; the subscription's renewal is pending", bundle: .module), true)
        case "missing": (String(localized: "Needs a license: there is none on this device", bundle: .module), false)
        case "expired": (String(localized: "Its license has expired", bundle: .module), false)
        case "revoked": (String(localized: "Its license was revoked", bundle: .module), false)
        case "wrong-device": (String(localized: "Its license is for another device", bundle: .module), false)
        case "out-of-range": (String(localized: "Its license doesn't cover this version", bundle: .module), false)
        case "invalid": (String(localized: "Its license isn't valid", bundle: .module), false)
        default: nil
        }
    }

    /// The core's JSON array, highest priority first; `nil` when it doesn't parse.
    public static func list(json: String) -> [InstalledPlugin]? {
        try? JSONDecoder().decode([InstalledPlugin].self, from: Data(json.utf8))
    }

    public func isGranted(_ permission: String) -> Bool { granted.contains(permission) }
}

/// Settings → Plugins (spec §15.6): the installed plugins in priority order; each change goes to
/// the core, which reports the list again.
@MainActor
@Observable
public final class PluginsSettingsModel {
    /// The list the core reported last; `nil` until it reports one.
    public var plugins: [InstalledPlugin]? {
        didSet {
            if let asked = uninstalling, plugins?.contains(where: { $0.id == asked.id }) != true { uninstalling = nil }
        }
    }
    /// The plugin whose uninstall waits for the user's confirmation.
    public private(set) var uninstalling: InstalledPlugin?

    @ObservationIgnored private let run: @MainActor (CoreCommand) -> Void

    /// `run` sends a change to the core.
    public init(run: @escaping @MainActor (CoreCommand) -> Void) { self.run = run }

    /// The menu bar item's toggles.
    public var menuPlugins: [MenuPlugin]? {
        plugins?.map { MenuPlugin(id: $0.id, name: $0.name, enabled: $0.enabled, from: $0.from) }
    }

    /// Re-enable after an error is enabling too.
    public func setEnabled(_ on: Bool, plugin: String) { run(.setEnabled(on, plugin: plugin)) }

    /// A drag in the list: shown at once and sent as the whole `priorityOrder`.
    public func move(from source: IndexSet, to destination: Int) {
        guard let plugins else { return }
        // SwiftUI's `onMove` offsets: `destination` counts the moved rows too.
        var reordered = plugins.indices.filter { !source.contains($0) }.map { plugins[$0] }
        reordered.insert(contentsOf: source.map { plugins[$0] }, at: destination - source.count(in: 0..<destination))
        guard reordered != plugins else { return }
        self.plugins = reordered
        // An array of strings encodes: it can't fail.
        let order = String(decoding: try! JSONEncoder().encode(reordered.map(\.id)), as: UTF8.self)
        run(.setSetting(key: "priorityOrder", value: order))
    }

    /// Grants the requested permissions ticked after this change, in the requested order.
    public func setPermission(_ permission: String, granted on: Bool, plugin: InstalledPlugin) {
        let granted = plugin.requested.filter { $0 == permission ? on : plugin.isGranted($0) }
        run(.grant(plugin: plugin.id, permissions: granted))
    }

    public func askToUninstall(_ plugin: InstalledPlugin) { uninstalling = plugin }

    public func confirmUninstall() {
        guard let plugin = uninstalling else { return }
        uninstalling = nil
        run(.uninstall(plugin: plugin.id))
    }

    public func cancelUninstall() { uninstalling = nil }

    /// Buy…: the plugin's listing on the marketplace, in the browser (ADR 0033 §4).
    public func buyLicense(plugin: String) { run(.openLicense(plugin: plugin, restore: false)) }

    /// Restore Purchase…: the marketplace's page that activates this device for a license bought before.
    public func restoreLicense(plugin: String) { run(.openLicense(plugin: plugin, restore: true)) }
}
