import AppKit
import NotchoHostKit
import UniformTypeIdentifiers

/// The menu bar item and its menu (spec §15.6), rebuilt from `AppMenu` each time it opens. Plugin
/// packages dropped on it are opened, through a `DropTarget` over its button.
final class StatusMenu: NSObject, NSMenuDelegate {
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private let mode: AppMode
    private let run: (CoreCommand) -> Void
    private let open: ([URL]) -> Void
    private let openSettings: () -> Void
    /// Offers the bundled plugin again: Enable `<name>`… (spec §15.8).
    private let offer: () -> Void
    /// Checks for an update now: a standalone app that updates itself; `nil` for any other.
    private let checkForUpdates: (() -> Void)?
    private let plugins: PluginsSettingsModel
    private let modals: ModalQueue
    /// The latest settings the core reported.
    var settings: HostSettings?

    init(
        mode: AppMode, run: @escaping (CoreCommand) -> Void, open: @escaping ([URL]) -> Void, openSettings: @escaping () -> Void,
        offer: @escaping () -> Void, checkForUpdates: (() -> Void)?, plugins: PluginsSettingsModel, modals: ModalQueue
    ) {
        (self.mode, self.run, self.open, self.openSettings, self.offer) = (mode, run, open, openSettings, offer)
        self.checkForUpdates = checkForUpdates
        (self.plugins, self.modals) = (plugins, modals)
        super.init()
        item.button?.image = Self.icon(mode)
        let menu = NSMenu()
        menu.delegate = self
        item.menu = menu
        // Only notcho.app installs the packages dropped on it.
        if mode.managesPlugins, let button = item.button {
            // A subview of the button, which AppKit keeps across menu bar relayouts; its window,
            // and that window's delegate, are AppKit's.
            let target = DropTarget(frame: button.bounds, open: open)
            target.autoresizingMask = [.width, .height]
            button.addSubview(target)
        }
    }

    /// notcho's capsule, or a standalone app's own icon.
    private static func icon(_ mode: AppMode) -> NSImage? {
        guard !mode.managesPlugins, let app = NSApp.applicationIconImage?.copy() as? NSImage else {
            return NSImage(systemSymbolName: "capsule.fill", accessibilityDescription: mode.name)
        }
        app.size = NSSize(width: 18, height: 18)
        app.accessibilityDescription = mode.name
        return app
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.items = AppMenu.items(
            plugins: plugins.menuPlugins, developerMode: settings?.developerConnection ?? false, mode: mode,
            updates: checkForUpdates != nil
        ).map(menuItem)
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
        case .enablePlugin: offer()
        case .about:
            NSApp.activate()
            NSApp.orderFrontStandardAboutPanel(nil)
        case .checkForUpdates: checkForUpdates?()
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

    /// Takes the drags of files over the button; clicks go on to the button, which opens the menu.
    private final class DropTarget: NSView {
        private let open: ([URL]) -> Void

        init(frame: NSRect, open: @escaping ([URL]) -> Void) {
            self.open = open
            super.init(frame: frame)
            registerForDraggedTypes([.fileURL])
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { nil }

        // Drags find their destination by hit testing, so this view takes the clicks too and hands
        // them to the button, whose own tracking opens the menu.
        override func mouseDown(with event: NSEvent) { superview?.mouseDown(with: event) }

        override func rightMouseDown(with event: NSEvent) { superview?.rightMouseDown(with: event) }

        override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
            PackageOpener.accepts(files(sender)) ? .copy : []
        }

        override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
            open(files(sender))
            return true
        }

        private func files(_ drag: any NSDraggingInfo) -> [URL] {
            drag.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? []
        }
    }

    private final class Box {
        let entry: AppMenuItem
        init(_ entry: AppMenuItem) { self.entry = entry }
    }
}
