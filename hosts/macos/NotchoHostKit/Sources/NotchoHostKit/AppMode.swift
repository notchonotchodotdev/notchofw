import Foundation

/// Why the app's single-app config can't be read.
public enum AppModeError: Error, Sendable, Equatable {
    case invalidConfig

    public var message: String { String(localized: "The app's \(AppMode.configName) isn't valid.", bundle: .module) }
}

/// A pane of the Settings window (spec §15.6).
public enum SettingsPane: Sendable, Hashable {
    case general, plugins, store, developer
}

/// How the app runs (spec §15.8): notcho.app, which hosts the plugins the user installs, or a
/// standalone app `notcho build --app` made around one plugin, which the config it puts in the
/// bundle's resources (`notcho-app.json`, spec §15.8) names with the app's name.
public enum AppMode: Sendable, Equatable {
    case shared
    /// `name` is the app's, `plugin` its package's path in the bundle's resources
    /// (`Plugins/<file>.notchoplugin`), and a development build keeps the developer connection.
    case single(name: String, plugin: String, development: Bool)

    public static let configName = "notcho-app.json"

    /// `{ "plugin": "Plugins/<file>.notchoplugin", "app": { "name", … } }`, as `notcho build --app`
    /// writes it; the rest of `app` is in the Info.plist already. `development` is optional.
    private struct Config: Decodable {
        struct App: Decodable { let name: String }
        let plugin: String
        let app: App
        let development: Bool?
    }

    /// The mode the bundle's config says, `config` being its bytes (`nil` without one: notcho.app).
    public static func read(config: Data?) throws(AppModeError) -> AppMode {
        guard let config else { return .shared }
        guard let read = try? JSONDecoder().decode(Config.self, from: config), isPackagePath(read.plugin), !read.app.name.isEmpty
        else { throw .invalidConfig }
        return .single(name: read.app.name, plugin: read.plugin, development: read.development ?? false)
    }

    /// The notcho runtime the app embeds, from its Info.plist `info`: `NotchoRuntimeVersion`, the build's
    /// `MARKETING_VERSION` (project.yml), which `notcho build --app` keeps while it sets the app's own
    /// version, shown in About only. The core checks `engines.notcho` and the ABI and ranks the handoff by it.
    public static func runtimeVersion(info: [String: Any]?) -> String {
        info?["NotchoRuntimeVersion"] as? String ?? "0.0.0"  // not localized: a key and a version
    }

    private static let plugins = "Plugins/"  // not localized: a folder name

    /// A file of its own in `Plugins`, so the config can't name a file elsewhere in the bundle.
    private static func isPackagePath(_ path: String) -> Bool {
        let suffix = ".\(PackageOpener.fileExtension)"
        guard path.hasPrefix(plugins) else { return false }
        let name = path.dropFirst(plugins.count)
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

    /// Offers its bundled plugin whenever it isn't installed, at launch and from the menu, even once
    /// declined: a standalone app has nothing else to show (spec §15.8). notcho.app offers Focus once.
    public var offersPluginAgain: Bool { !managesPlugins }

    /// Shows notcho's onboarding before offering its bundled plugin; a standalone app offers its own at once.
    public var onboards: Bool { managesPlugins }

    /// The package the app offers at launch (`Core.installBundled`), by its path in the bundle's resources.
    public var bundledPlugin: String {
        switch self {
        case .shared: "Plugins/focus.notchoplugin"  // not localized: a path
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

    /// A standalone app's development build (`notcho dev --standalone`), which hosts its own plugin
    /// and takes no part in the hosting handoff (spec §15.8).
    public var isDevelopmentBuild: Bool { !managesPlugins && hasDeveloperConnection }

    /// notcho has the in-app store (spec §13.6); a standalone app doesn't.
    public var settingsPanes: [SettingsPane] {
        [.general, .plugins] + (managesPlugins ? [.store] : []) + (hasDeveloperConnection ? [.developer] : [])
    }

    /// A standalone app's pane shows its one plugin: its permissions and whether it runs.
    public var pluginsPaneTitle: String {
        managesPlugins ? String(localized: "Plugins", bundle: .module) : String(localized: "Plugin", bundle: .module)
    }
}
