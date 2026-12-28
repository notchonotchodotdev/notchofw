/// A change the app shell asks the core for (spec §15.6), by the core's command it maps to.
public enum CoreCommand: Sendable, Equatable {
    case enable(plugin: String)
    case disable(plugin: String)
    case uninstall(plugin: String)
    /// `Core.grant`: the whole granted set, by manifest names.
    case grant(plugin: String, permissions: [String])
    /// `Core.setSetting`: `value` is JSON as the settings file stores it.
    case setSetting(key: String, value: String)
    /// `Core.checkForUpdates`: the installed plugins' update feeds, now; a notice says what came of it.
    case checkForUpdates
    /// `Core.openStore`: the in-app store's catalog, unless one still fresh is shown (spec §13.6).
    case openStore
    /// `Core.searchStore`: the store's listings with `text`, in `category` when given.
    case searchStore(text: String, category: String?)
    /// `Core.installFromStore`: installs or updates `plugin` from the store.
    case installFromStore(plugin: String)
    /// `Core.openLicense`: the paid plugin's page to buy it, or (`restore`) to restore a purchase on this device.
    case openLicense(plugin: String, restore: Bool)

    /// Enables or disables `plugin`.
    public static func setEnabled(_ on: Bool, plugin: String) -> CoreCommand {
        on ? .enable(plugin: plugin) : .disable(plugin: plugin)
    }

    /// Turns the `developerConnection` setting on or off.
    public static func developerConnection(_ on: Bool) -> CoreCommand {
        .setSetting(key: "developerConnection", value: on ? "true" : "false")
    }
}

/// One installed plugin as the menu bar item lists it.
public struct MenuPlugin: Sendable, Equatable {
    public let id: String
    public let name: String
    public let enabled: Bool
    /// The guest app it runs from (spec §15.8); `nil` for one installed here.
    public let from: String?

    public init(id: String, name: String, enabled: Bool, from: String? = nil) {
        (self.id, self.name, self.enabled, self.from) = (id, name, enabled, from)
    }
}

/// An item of the menu bar item's menu (spec §15.6).
public enum AppMenuItem: Sendable, Equatable {
    /// Enables or disables the plugin.
    case plugin(MenuPlugin)
    case noPlugins
    case separator
    case settings
    case installPlugin
    /// Checks the installed plugins' update feeds now (spec §13.6).
    case checkForPluginUpdates
    /// A standalone app's plugin, not installed: asks for it again (spec §15.8).
    case enablePlugin(app: String)
    case developerMode(on: Bool)
    /// The app's About panel.
    case about(app: String)
    /// Checks the app's update feed now (a standalone app's `Updater`).
    case checkForUpdates
    case quit(app: String)

    public var title: String {
        switch self {
        case .plugin(let plugin): plugin.name
        case .noPlugins: String(localized: "No Plugins Installed", bundle: .module)
        case .separator: ""
        case .settings: String(localized: "Settings…", bundle: .module)
        case .installPlugin: String(localized: "Install Plugin…", bundle: .module)
        case .checkForPluginUpdates: String(localized: "Check for Plugin Updates…", bundle: .module)
        case .enablePlugin(let app): String(localized: "Enable \(app)…", bundle: .module)
        case .developerMode: String(localized: "Developer Mode", bundle: .module)
        case .about(let app): String(localized: "About \(app)", bundle: .module)
        case .checkForUpdates: String(localized: "Check for Updates…", bundle: .module)
        case .quit(let app): String(localized: "Quit \(app)", bundle: .module)
        }
    }

    /// Shown with ⌘.
    public var keyEquivalent: String {
        switch self {
        case .settings: ","
        case .quit: "q"
        default: ""
        }
    }

    /// Shown checked.
    public var isOn: Bool {
        switch self {
        case .plugin(let plugin): plugin.enabled
        case .developerMode(let on): on
        default: false
        }
    }

    /// Can be chosen: String(localized: "No Plugins Installed", bundle: .module) only says so.
    public var isEnabled: Bool { self != .noPlugins }

    /// What choosing it asks the core; `nil` for the items the app shell handles itself.
    public var command: CoreCommand? {
        switch self {
        case .plugin(let plugin): .setEnabled(!plugin.enabled, plugin: plugin.id)
        case .developerMode(let on): .developerConnection(!on)
        case .checkForPluginUpdates: .checkForUpdates
        default: nil
        }
    }
}

public enum AppMenu {
    /// The menu: one toggle per plugin, in the order given, then the app's items. `plugins` is
    /// `nil` while the list isn't known, which leaves the plugin section out rather than claim
    /// there are none. A long list scrolls: AppKit scrolls a menu taller than the screen. A
    /// standalone app (spec §15.8) has no Install Plugin…, but its About, and Developer Mode only in
    /// a development build, and Check for Updates… when it `updates` itself; its plugin section toggles
    /// only the other apps' plugins it hosts, after Enable `<name>`… while the list says its own isn't installed,
    /// and its own while disabled (by a block, ADR 0031), so it can be enabled again.
    public static func items(plugins: [MenuPlugin]?, developerMode: Bool, mode: AppMode, updates: Bool = false) -> [AppMenuItem] {
        let developer: [AppMenuItem] = mode.hasDeveloperConnection ? [.developerMode(on: developerMode)] : []
        guard mode.managesPlugins else {
            let declined = plugins?.allSatisfy { $0.from != nil } ?? false
            let toggles = (plugins ?? []).filter { $0.from != nil || !$0.enabled }.map(AppMenuItem.plugin)
            let section = (declined ? [.enablePlugin(app: mode.name)] : []) + toggles
            let check: [AppMenuItem] = updates ? [.checkForUpdates] : []
            return section + (section.isEmpty ? [] : [.separator]) + [.settings, .about(app: mode.name)] + check + developer + [
                .separator, .quit(app: mode.name),
            ]
        }
        let section: [AppMenuItem]? = plugins.map { $0.isEmpty ? [.noPlugins] : $0.map(AppMenuItem.plugin) }
        let app: [AppMenuItem] = [.settings, .installPlugin, .checkForPluginUpdates] + developer + [.separator, .quit(app: mode.name)]
        return (section.map { $0 + [.separator] } ?? []) + app
    }
}
