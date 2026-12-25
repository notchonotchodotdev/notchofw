import AppKit
import NotchoHostKit
import UniformTypeIdentifiers

/// The menu bar item and its menu (spec §15.6), rebuilt from `AppMenu` each time it opens. Plugin
/// packages dropped on it are opened: its window, the item's, forwards the drag to its delegate.
final class StatusMenu: NSObject, NSMenuDelegate, NSWindowDelegate, NSDraggingDestination {
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private let run: (CoreCommand) -> Void
    private let open: ([URL]) -> Void
    private let openSettings: () -> Void
    private let plugins: PluginsSettingsModel
    private let modals: ModalQueue
    /// The latest settings the core reported.
    var settings: HostSettings?

    init(
        run: @escaping (CoreCommand) -> Void, open: @escaping ([URL]) -> Void, openSettings: @escaping () -> Void,
        plugins: PluginsSettingsModel, modals: ModalQueue
    ) {
        (self.run, self.open, self.openSettings, self.plugins, self.modals) = (run, open, openSettings, plugins, modals)
        super.init()
        item.button?.image = NSImage(systemSymbolName: "capsule.fill", accessibilityDescription: String(localized: "notcho"))
        let menu = NSMenu()
        menu.delegate = self
        item.menu = menu
        item.button?.window?.registerForDraggedTypes([.fileURL])
        item.button?.window?.delegate = self
    }

    func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
        PackageOpener.accepts(files(sender)) ? .copy : []
    }

    func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        open(files(sender))
        return true
    }

    private func files(_ drag: any NSDraggingInfo) -> [URL] {
        drag.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? []
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.items = AppMenu.items(plugins: plugins.menuPlugins, developerMode: settings?.developerConnection ?? false).map(menuItem)
    }

    private func menuItem(_ entry: AppMenuItem) -> NSMenuItem {
        if entry == .separator { return .separator() }
        // No action: the menu disables it.
        let menuItem = NSMenuItem(
            title: entry.title, action: entry.isEnabled ? #selector(chose(_:)) : nil, keyEquivalent: entry.keyEquivalent)
        menuItem.target = self
        menuItem.state = entry.isOn ? .on : .off
        menuItem.representedObject = Box(entry)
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
        panel.allowedContentTypes = [UTType(filenameExtension: PackageOpener.fileExtension) ?? .data]
        panel.allowsMultipleSelection = true
        // Its own modal loop: it waits for a prompt or notice up to close, and they for it.
        modals.enqueue { [modals, open] turn in
            NSApp.activate()
            let chosen = panel.runModal() == .OK
            modals.end(turn)
            if chosen { open(panel.urls) }
        }
    }

    private final class Box {
        let entry: AppMenuItem
        init(_ entry: AppMenuItem) { self.entry = entry }
    }
}
