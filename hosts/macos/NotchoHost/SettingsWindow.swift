import AppKit
import NotchoHostKit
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

/// The Settings window (spec §15.6).
final class SettingsWindow {
    private let general: GeneralSettingsModel
    private lazy var window: NSWindow = {
        let window = NSWindow(contentViewController: NSHostingController(rootView: GeneralSettingsView(model: general)))
        window.title = "Notcho Settings"
        window.styleMask = [.titled, .closable]
        window.isReleasedWhenClosed = false
        return window
    }()

    init(general: GeneralSettingsModel) { self.general = general }

    func show() {
        general.refreshLogin()
        NSApp.activate()
        window.center()
        window.makeKeyAndOrderFront(nil)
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
        }
        .formStyle(.grouped)
        .frame(width: 460)
    }

    private var displays: [DisplayChoice] {
        DisplayChoice.options(connected: Screen.connected.map(\.id), current: model.settings.display)
    }

    private func name(_ choice: DisplayChoice) -> String {
        switch choice {
        case .builtIn: "Built-in display"
        case .main: "Main display"
        case .all: "All displays"
        case .id(let id): NSScreen.screens.first { Screen($0)?.id == id }?.localizedName ?? "Disconnected display"
        }
    }
}

/// A button that records the next key pressed as the hotkey; Escape cancels.
struct HotkeyRecorder: View {
    let current: Hotkey?
    let record: (UInt32, KeyModifiers) -> Void
    @State private var monitor: Any?

    var body: some View {
        Button(monitor == nil ? current.map(String.init(describing:)) ?? "None" : "Press keys…") {
            monitor == nil ? start() : stop()
        }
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
