import Foundation

/// Why the app's single-app config can't be read.
public enum AppModeError: Error, Sendable, Equatable {
    case invalidConfig

    public var message: String { String(localized: "The app's \(AppMode.configName) isn't valid.", bundle: .module) }
}

/// A pane of the Settings window (spec §15.6).
public enum SettingsPane: Sendable, Hashable {
    case general, plugins, developer
}

/// How the app runs (spec §15.8): notcho.app, which hosts the plugins the user installs, or a
/// standalone app `notcho build --app` made around one plugin, which the config it puts in the
/// bundle's resources (`notcho-app.json`) names.
public enum AppMode: Sendable, Equatable {
    case shared
    /// `name` is the app's, `plugin` its package's file name in the bundle's `Plugins`, and a
    /// development build keeps the developer connection.
    case single(name: String, plugin: String, development: Bool)

    public static let configName = "notcho-app.json"

    private struct Config: Decodable {
        let plugin: String
        let development: Bool?
    }

    /// The mode the bundle's config says, `config` being its bytes (`nil` without one: notcho.app)
    /// and `name` the bundle's display name.
    public static func read(config: Data?, name: String) throws(AppModeError) -> AppMode {
        guard let config else { return .shared }
        guard let read = try? JSONDecoder().decode(Config.self, from: config), isPackageName(read.plugin), !name.isEmpty else {
            throw .invalidConfig
        }
        return .single(name: name, plugin: read.plugin, development: read.development ?? false)
    }

    /// A file name of its own in `Plugins`, so the config can't name a file elsewhere in the bundle.
    private static func isPackageName(_ name: String) -> Bool {
        let suffix = ".\(PackageOpener.fileExtension)"
        return name.hasSuffix(suffix) && name.count > suffix.count && !name.contains(where: { "/\\:".contains($0) })
    }

    /// The name the menu bar item, Settings and About use.
    public var name: String {
        switch self {
        case .shared: "notcho"  // not localized: the brand
        case .single(let name, _, _): name
        }
    }

    /// Installs, uninstalls and orders plugins: Install Plugin…, opened packages, the menu's toggles.
    public var managesPlugins: Bool { self == .shared }

    /// Shows notcho's onboarding before offering its bundled plugin; a standalone app offers its own at once.
    public var onboards: Bool { managesPlugins }

    /// The package the app offers at launch (`Core.installBundled`), by its file name in `Plugins`.
    public var bundledPlugin: String {
        switch self {
        case .shared: "focus.notchoplugin"  // not localized: a file name
        case .single(_, let plugin, _): plugin
        }
    }

    /// Whether `notcho dev --app` can connect (spec §13.4).
    public var hasDeveloperConnection: Bool {
        switch self {
        case .shared: true
        case .single(_, _, let development): development
        }
    }

    public var settingsPanes: [SettingsPane] { [.general, .plugins] + (hasDeveloperConnection ? [.developer] : []) }

    /// A standalone app's pane shows its one plugin: its permissions and whether it runs.
    public var pluginsPaneTitle: String {
        managesPlugins ? String(localized: "Plugins", bundle: .module) : String(localized: "Plugin", bundle: .module)
    }
}
