import AppKit
import NotchoHostKit
import NotchoViews
import ServiceManagement
import SwiftUI

/// The app as a login item, through `SMAppService`.
final class LoginItems: LoginItem {
    var status: LoginItemStatus {
        switch SMAppService.mainApp.status {
        case .enabled: .enabled
        case .requiresApproval: .requiresApproval
        case .notFound: .notFound
        default: .notRegistered
        }
    }

    func register() throws { try SMAppService.mainApp.register() }
    func unregister() throws { try SMAppService.mainApp.unregister() }
}

/// The pane shown, which `SettingsWindow.show` can pick.
@Observable
final class SettingsSelection {
    var tab = SettingsPane.general
}

/// The Settings window (spec §15.6).
final class SettingsWindow {
    private let mode: AppMode
    private let general: GeneralSettingsModel
    private let plugins: PluginsSettingsModel
    private let store: StoreSettingsModel?
    private let developer: DeveloperSettingsModel?
    private let selection = SettingsSelection()
    private lazy var window: NSWindow = {
        let tabs = SettingsTabs(
            mode: mode, selection: selection, general: general, plugins: plugins, store: store, developer: developer)
        let window = NSWindow(contentViewController: NSHostingController(rootView: tabs))
        window.title = String(localized: "\(mode.name) Settings")
        window.styleMask = [.titled, .closable]
        window.isReleasedWhenClosed = false
        return window
    }()

    init(
        mode: AppMode, general: GeneralSettingsModel, plugins: PluginsSettingsModel, store: StoreSettingsModel?,
        developer: DeveloperSettingsModel?
    ) {
        (self.mode, self.general, self.plugins, self.store, self.developer) = (mode, general, plugins, store, developer)
    }

    /// Shows the window, on `tab` when given, else on the pane shown last.
    func show(_ tab: SettingsPane? = nil) {
        if let tab { selection.tab = tab }
        general.refreshLogin()
        NSApp.activate()
        window.center()
        window.makeKeyAndOrderFront(nil)
    }
}

/// The panes the app has (`AppMode.settingsPanes`), as tabs.
struct SettingsTabs: View {
    let mode: AppMode
    @Bindable var selection: SettingsSelection
    let general: GeneralSettingsModel
    let plugins: PluginsSettingsModel
    let store: StoreSettingsModel?
    let developer: DeveloperSettingsModel?

    var body: some View {
        TabView(selection: $selection.tab) {
            GeneralSettingsView(model: general).tabItem { Label("General", systemImage: "gearshape") }.tag(SettingsPane.general)
            PluginsSettingsView(model: plugins, manages: mode.managesPlugins)
                .tabItem { Label(mode.pluginsPaneTitle, systemImage: "puzzlepiece.extension") }
                .tag(SettingsPane.plugins)
            if let store {
                StoreSettingsView(model: store).tabItem { Label("Store", systemImage: "bag") }.tag(SettingsPane.store)
            }
            if let developer {
                DeveloperSettingsView(model: developer).tabItem { Label("Developer", systemImage: "hammer") }
                    .tag(SettingsPane.developer)
            }
        }
    }
}

/// Settings → General: raw SwiftUI, every decision in `GeneralSettingsModel`.
struct GeneralSettingsView: View {
    let model: GeneralSettingsModel

    var body: some View {
        Form {
            Picker("Display", selection: Binding(get: { model.settings.display }, set: model.setDisplay)) {
                ForEach(displays, id: \.self) { Text(name($0)).tag($0) }
            }
            LabeledContent("Hotkey") {
                VStack(alignment: .trailing) {
                    HotkeyRecorder(current: model.settings.hotkey, record: model.record)
                    if let problem = model.hotkeyProblem { Text(problem).foregroundStyle(.red).font(.caption) }
                }
            }
            Slider(
                value: Binding(get: { model.settings.compactWidth }, set: model.setCompactWidth),
                in: GeneralSettingsModel.compactWidths, step: 1
            ) { Text("Compact width") }
            Toggle("Hide in full screen", isOn: Binding(get: { model.settings.hidesInFullScreen }, set: model.setHidesInFullScreen))
            Toggle("Hide from screen sharing", isOn: Binding(get: { model.settings.hidesFromSharing }, set: model.setHidesFromSharing))
            Toggle("Launch at login", isOn: Binding(get: { model.launchesAtLogin }, set: model.setLaunchAtLogin))
            if let note = model.loginNote { Text(note).foregroundStyle(.secondary).font(.caption) }
            Section {
                Picker("Position", selection: Binding(get: { model.settings.appearance.position }, set: model.setPosition)) {
                    Text("Center").tag(NotchPosition.center)
                    Text("Left").tag(NotchPosition.left)
                    Text("Right").tag(NotchPosition.right)
                }
                ColorPicker(selection: Binding(get: { Color(model.background) }, set: setBackground)) {
                    Text("Background")
                }
            } header: {
                Text("Notch look")
            } footer: {
                Text("The position applies on displays without a notch. A plugin's own look comes first.")
                    .foregroundStyle(.secondary).font(.caption)
            }
        }
        .formStyle(.grouped)
        .frame(width: 460)
    }

    private func setBackground(_ color: Color) {
        guard let rgb = NSColor(color).usingColorSpace(.sRGB) else { return }
        model.setBackground(
            red: Double(rgb.redComponent), green: Double(rgb.greenComponent), blue: Double(rgb.blueComponent),
            alpha: Double(rgb.alphaComponent))
    }

    private var displays: [DisplayChoice] {
        DisplayChoice.options(connected: Screen.connected.map(\.id), current: model.settings.display)
    }

    private func name(_ choice: DisplayChoice) -> String {
        switch choice {
        case .builtIn: String(localized: "Built-in display")
        case .main: String(localized: "Main display")
        case .all: String(localized: "All displays")
        case .id(let id): NSScreen.screens.first { Screen($0)?.id == id }?.localizedName ?? String(localized: "Disconnected display")
        }
    }
}

/// Settings → Plugins: raw SwiftUI, every decision in `PluginsSettingsModel`. A standalone app
/// (`manages` off) shows its plugin without reordering or uninstalling it.
struct PluginsSettingsView: View {
    let model: PluginsSettingsModel
    let manages: Bool

    var body: some View {
        Group {
            if let plugins = model.plugins, !plugins.isEmpty {
                List {
                    ForEach(plugins) { PluginRow(plugin: $0, model: model, manages: manages).moveDisabled(!manages) }
                        .onMove(perform: model.move)
                }
            } else {
                (model.plugins == nil ? Text("Loading plugins…") : Text("No plugins installed")).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .frame(width: 460, height: 420)
        .confirmationDialog(
            "Uninstall \(model.uninstalling?.name ?? "")?",
            isPresented: Binding(get: { model.uninstalling != nil }, set: { if !$0 { model.cancelUninstall() } })
        ) {
            Button("Uninstall", role: .destructive, action: model.confirmUninstall)
        } message: {
            Text("Its code, its stored data and its permissions are removed.")
        }
    }
}

/// One installed plugin: its toggle, permissions, last error and uninstall button.
struct PluginRow: View {
    let plugin: InstalledPlugin
    let model: PluginsSettingsModel
    let manages: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Toggle(isOn: Binding(get: { plugin.enabled }, set: { model.setEnabled($0, plugin: plugin.id) })) {
                    Text(plugin.name).font(.headline)
                    Text(verbatim: "\(plugin.id) \(plugin.version)").font(.caption).foregroundStyle(.secondary)
                    if let source = plugin.source { Text(verbatim: source).font(.caption).foregroundStyle(.secondary) }
                }
                Spacer()
                // A guest app's plugin goes with its app, and its grants are changed there (spec §15.8).
                if manages && plugin.from == nil { Button("Uninstall…") { model.askToUninstall(plugin) } }
            }
            ForEach(plugin.requested, id: \.self) { permission in
                Toggle(
                    PermissionSheet.label(permission),
                    isOn: Binding(
                        get: { plugin.isGranted(permission) }, set: { model.setPermission(permission, granted: $0, plugin: plugin) })
                )
                .toggleStyle(.checkbox).padding(.leading, 16).environment(\.isEnabled, plugin.from == nil)
            }
            if let error = plugin.error {
                HStack {
                    Text(error).foregroundStyle(.red).font(.caption)
                    Button("Re-enable") { model.setEnabled(true, plugin: plugin.id) }
                }
            }
            if let warning = plugin.warning {
                HStack {
                    Text(verbatim: warning).foregroundStyle(.red).font(.caption)
                    if manages { Button("Uninstall…") { model.askToUninstall(plugin) } }
                }
            }
            if let license = plugin.licenseStatus {
                HStack {
                    Text(verbatim: license.text).font(.caption).foregroundStyle(license.runs ? Color.secondary : Color.red)
                    if !license.runs {
                        Button("Buy…") { model.buyLicense(plugin: plugin.id) }
                        Button("Restore Purchase…") { model.restoreLicense(plugin: plugin.id) }
                    }
                }
                if let device = plugin.deviceLine { Text(verbatim: device).font(.caption).foregroundStyle(.secondary) }
            }
        }
        .padding(.vertical, 4)
    }
}

/// Settings → Store (spec §13.6): raw SwiftUI, every decision in the core and `StoreSettingsModel`.
/// Opening the pane fetches the catalog unless a fresh one is shown.
struct StoreSettingsView: View {
    let model: StoreSettingsModel
    @State private var text = ""

    var body: some View {
        Group {
            switch model.store?.state {
            case .ready?: ready
            case .unavailable?:
                Text("The store isn't available in this version of notcho: it needs the marketplace's key, which a later version ships.")
                    .foregroundStyle(.secondary).padding()
            case .failed?:
                VStack {
                    Text(verbatim: model.store?.failure ?? "").foregroundStyle(.red)
                    Button("Try Again", action: model.open)
                }
                .padding()
            default: Text("Loading the store…").foregroundStyle(.secondary)
            }
        }
        .frame(width: 460, height: 420)
        .onAppear(perform: model.open)
    }

    private var ready: some View {
        VStack(alignment: .leading) {
            HStack {
                TextField(String(localized: "Search the store"), text: $text)
                    .onChange(of: text) { _, typed in model.search(typed) }
                if let categories = model.store?.categories, !categories.isEmpty {
                    Picker("Category", selection: Binding(get: { model.store?.category }, set: model.choose)) {
                        Text("All").tag(String?.none)
                        ForEach(categories, id: \.self) { Text(verbatim: $0).tag(String?.some($0)) }
                    }
                    .fixedSize()
                }
            }
            .padding([.horizontal, .top])
            if let listings = model.store?.listings, !listings.isEmpty {
                List(listings) { StoreRow(listing: $0, badge: model.store?.badge, install: model.install) }
            } else {
                Text("No plugins found").foregroundStyle(.secondary).frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }
}

/// One listing: its name, version, summary, badges, rating, permissions and button.
struct StoreRow: View {
    let listing: StoreListing
    let badge: String?
    let install: (StoreListing) -> Void

    var body: some View {
        HStack(alignment: .top) {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: listing.name).font(.headline)
                Text(verbatim: "\(listing.id) \(listing.version)").font(.caption).foregroundStyle(.secondary)
                if let summary = listing.summary { Text(verbatim: summary).font(.caption) }
                ForEach([badge, listing.domain, listing.ratingText, listing.asks].compactMap { $0 }, id: \.self) {
                    Text(verbatim: $0).font(.caption).foregroundStyle(.secondary)
                }
            }
            Spacer()
            switch listing.action {
            case .install: Button("Install") { install(listing) }.accessibilityLabel(Text("Install \(listing.name)"))
            case .update: Button("Update") { install(listing) }.accessibilityLabel(Text("Update \(listing.name)"))
            case .installed: Text("Installed").foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, 4)
    }
}

/// A button that records the next key pressed as the hotkey; Escape cancels.
struct HotkeyRecorder: View {
    let current: Hotkey?
    let record: (UInt32, KeyModifiers) -> Void
    @State private var monitor: Any?

    var body: some View {
        Button(monitor == nil ? current.map(String.init(describing:)) ?? String(localized: "None") : String(localized: "Press keys…")) {
            monitor == nil ? start() : stop()
        }
        // A monitor left behind would swallow every key press after Settings closes.
        .onDisappear(perform: stop)
    }

    private func start() {
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            // Escape (kVK_Escape) cancels.
            if event.keyCode != 0x35 { record(UInt32(event.keyCode), KeyModifiers(event.modifierFlags)) }
            stop()
            return nil
        }
    }

    private func stop() {
        monitor.map(NSEvent.removeMonitor)
        monitor = nil
    }
}
