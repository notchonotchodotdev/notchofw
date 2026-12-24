import AppKit
import NotchoCoreFFI
import NotchoHostKit
import NotchoHostPorts

/// The app's entry point: a menu bar app (`LSUIElement`) with no window yet.
@main
enum NotchoApp {
    private static let delegate = AppDelegate()

    static func main() {
        let app = NSApplication.shared
        app.delegate = delegate
        app.run()
    }
}

/// The composition root: builds the core with the host ports over the system services.
final class AppDelegate: NSObject, NSApplicationDelegate {
    private var core: Core?
    private var system: SystemMonitor?

    func applicationDidFinishLaunching(_ notification: Notification) {
        do {
            core = try startCore()
        } catch {
            fail("Notcho couldn't start its core: \(error)")
        }
        let versions = versions()
        let line =
            "Notcho launched: host kit \(NotchoHostKit.version), core \(versions.core), "
            + "protocol \(versions.protocol), bridge ABI \(versions.bridgeAbi)\n"
        // The smoke test (hosts/macos/smoke.sh) waits for this line; stderr isn't buffered.
        FileHandle.standardError.write(Data(line.utf8))
    }

    private func startCore() throws -> Core {
        let displays = Displays.report(Screen.connected)
        guard let first = displays.first else { throw CoreError.InvalidConfig(message: "no display connected") }
        let link = CoreLink()
        let log = SystemLog()
        let windows = Panels()
        let mouse = Mouse(panels: windows) { link.send($0) }
        mouse.screens = Screen.connected
        let panels = NotchPanels(
            screens: { Screen.connected }, host: windows, shapeChanged: { mouse.shapeChanged(display: $0, to: $1) })
        let core = try Core(
            config: CoreConfig(dataDir: try dataDir(), hostVersion: hostVersion, display: json(first)),
            presenter: PresenterPort(log: log) { panels.present($0) },
            clipboard: ClipboardPort(core: link, pasteboard: SystemPasteboard()),
            urls: UrlOpenerPort(opener: Workspace()),
            prompter: PrompterPort(core: link, sheets: AlertSheets()),
            notifier: NotifierPort(center: UserNotices()),
            logger: log)
        link.connect(core)
        let system = SystemMonitor(readings: SystemReader(), ownPID: getpid()) { link.send($0) }
        observeSystem(system, panels: panels, mouse: mouse)
        monitorMouse(mouse)
        system.start()
        self.system = system
        return core
    }

    /// The app container's Application Support folder, or the user's outside the App Sandbox.
    private func dataDir() throws -> String {
        let support = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
        return support.appendingPathComponent(Bundle.main.bundleIdentifier ?? "Notcho", isDirectory: true).path
    }

    private var hostVersion: String { Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0.0.0" }

    private func json(_ value: some Encodable) -> String {
        // Displays are numbers and strings: encoding can't fail.
        String(decoding: try! JSONEncoder().encode(value), as: UTF8.self)
    }

    private func fail(_ message: String) -> Never {
        FileHandle.standardError.write(Data("\(message)\n".utf8))
        exit(1)
    }
}
