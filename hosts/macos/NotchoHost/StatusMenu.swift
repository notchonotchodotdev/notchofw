import AppKit
import NotchoCoreFFI
import NotchoHostKit
import UniformTypeIdentifiers

/// The menu bar item and its menu (spec §15.6), rebuilt from `AppMenu` each time it opens.
final class StatusMenu: NSObject, NSMenuDelegate {
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private let run: (CoreCommand) -> Void
    private let install: (URL) -> Void
    private let openSettings: () -> Void
    private let plugins: PluginsSettingsModel
    /// The latest settings the core reported.
    var settings: HostSettings?

    init(
        run: @escaping (CoreCommand) -> Void, install: @escaping (URL) -> Void, openSettings: @escaping () -> Void,
        plugins: PluginsSettingsModel
    ) {
        (self.run, self.install, self.openSettings, self.plugins) = (run, install, openSettings, plugins)
        super.init()
        item.button?.image = NSImage(systemSymbolName: "capsule.fill", accessibilityDescription: "Notcho")
        let menu = NSMenu()
        menu.delegate = self
        item.menu = menu
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.items = AppMenu.items(plugins: plugins.menuPlugins, developerMode: settings?.developerConnection ?? false).map(menuItem)
    }

    private func menuItem(_ entry: AppMenuItem) -> NSMenuItem {
        if entry == .separator { return .separator() }
        let menuItem = NSMenuItem(title: entry.title, action: #selector(chose(_:)), keyEquivalent: entry.keyEquivalent)
        menuItem.target = self
        menuItem.state = entry.isOn ? .on : .off
        menuItem.representedObject = Box(entry)
        menuItem.isEnabled = entry != .noPlugins
        return menuItem
    }

    @objc private func chose(_ sender: NSMenuItem) {
        guard let entry = (sender.representedObject as? Box)?.entry else { return }
        if let command = entry.command { return run(command) }
        switch entry {
        case .settings: openSettings()
        case .installPlugin: choosePackage()
        case .quit: NSApp.terminate(nil)
        default: break
        }
    }

    private func choosePackage() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [UTType(filenameExtension: "notchoplugin") ?? .data]
        NSApp.activate()
        guard panel.runModal() == .OK, let url = panel.url else { return }
        install(url)
    }

    private final class Box {
        let entry: AppMenuItem
        init(_ entry: AppMenuItem) { self.entry = entry }
    }
}

extension Core {
    /// Runs a command the app shell asks for.
    func run(_ command: CoreCommand) throws {
        switch command {
        case .enable(let plugin): try enable(plugin: plugin)
        case .disable(let plugin): try disable(plugin: plugin)
        case .uninstall(let plugin): try uninstall(plugin: plugin)
        case .grant(let plugin, let permissions): try grant(plugin: plugin, permissions: permissions)
        case .setSetting(let key, let value): try setSetting(key: key, value: value)
        }
    }
}
