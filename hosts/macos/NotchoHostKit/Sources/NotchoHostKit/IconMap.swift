import Foundation

/// Icon names to SF Symbols (spec §10.5), read from the protocol's generated `icons.json`, which the
/// app bundles.
public struct IconMap: Sendable, Equatable {
    /// Drawn for a name the map doesn't have.
    public static let placeholder = "questionmark.square.dashed"

    private let symbols: [String: String]

    /// `nil` for JSON that isn't an icon map.
    public init?(json: Data) {
        guard let icons = try? JSONDecoder().decode([String: Icon].self, from: json) else { return nil }
        symbols = icons.mapValues(\.sfSymbol)
    }

    /// No icons: every name draws the placeholder.
    public init() {
        symbols = [:]
    }

    public func symbol(_ name: String) -> String {
        symbols[name] ?? Self.placeholder
    }

    /// The map a decoder was given in its `userInfo`, else an empty one.
    static func of(_ decoder: any Decoder) -> IconMap {
        decoder.userInfo[.icons] as? IconMap ?? IconMap()
    }

    private struct Icon: Decodable {
        let sfSymbol: String
    }
}

extension CodingUserInfoKey {
    /// The `IconMap` a `RenderFrame` maps icon names with.
    static let icons = CodingUserInfoKey(rawValue: "icons")!
}

/// The appearance the notch is drawn in (spec §10.5, §15.5): always dark, whatever the system's,
/// and the high-contrast dark one under Increase Contrast, so semantic colours take their
/// high-contrast variants. The raw values are AppKit's appearance names.
public enum PanelAppearance: String, Sendable {
    case dark = "NSAppearanceNameDarkAqua"
    case highContrastDark = "NSAppearanceNameAccessibilityHighContrastDarkAqua"

    public init(increaseContrast: Bool) {
        self = increaseContrast ? .highContrastDark : .dark
    }
}

/// Whether rows run right to left (spec §10.6): when the user's first preferred language is
/// written right to left, whatever languages the app itself is localised in.
public func rightToLeft(language: String?) -> Bool {
    language.map { Locale.Language(identifier: $0).characterDirection == .rightToLeft } ?? false
}
