import Foundation

/// The settings the host applies itself (spec §15.6), read from the JSON the core reports every
/// setting in.
public struct HostSettings: Sendable, Equatable {
    /// The `hotkey` setting; `nil` when it is cleared or names a key this host can't register.
    public let hotkey: Hotkey?
    /// The `hideFromSharing` setting: off when missing.
    public let hidesFromSharing: Bool
    /// The `developerConnection` setting (spec §13.4): off when missing.
    public let developerConnection: Bool

    /// `nil` for text that isn't a settings object, or holds either setting malformed.
    public init?(json: String) {
        guard let wire = try? JSONDecoder().decode(Wire.self, from: Data(json.utf8)) else { return nil }
        hotkey = wire.hotkey.flatMap(Hotkey.init(wire:))
        hidesFromSharing = wire.hideFromSharing ?? false
        developerConnection = wire.developerConnection ?? false
    }

    private struct Wire: Decodable {
        let hotkey: Hotkey.Wire?
        let hideFromSharing: Bool?
        let developerConnection: Bool?
    }
}

/// Applies the host's settings as the core reports them: each the first time, then only when it
/// changes, so an unchanged hotkey isn't registered again, nor its conflict reported again.
@MainActor
public final class HostSettingsApplier {
    private var applied: HostSettings?
    private let hotkey: @MainActor (Hotkey?) -> Void
    private let hidesFromSharing: @MainActor (Bool) -> Void
    /// Hears every settings object reported, changed or not: the app shell shows them.
    public var reported: (@MainActor (HostSettings) -> Void)?

    public init(hotkey: @escaping @MainActor (Hotkey?) -> Void, hidesFromSharing: @escaping @MainActor (Bool) -> Void) {
        self.hotkey = hotkey
        self.hidesFromSharing = hidesFromSharing
    }

    public func apply(_ settings: HostSettings) {
        let previous = applied
        applied = settings
        reported?(settings)
        if previous.map({ $0.hotkey != settings.hotkey }) ?? true { hotkey(settings.hotkey) }
        if previous.map({ $0.hidesFromSharing != settings.hidesFromSharing }) ?? true { hidesFromSharing(settings.hidesFromSharing) }
    }
}
