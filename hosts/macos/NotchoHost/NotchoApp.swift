import AppKit
import NotchoCoreFFI
import NotchoHostKit
import NotchoHostPorts
import NotchoViews

/// The app's entry point: a menu bar app (`LSUIElement`).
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
    private var hotkeys: Hotkeys?
    private var menu: StatusMenu?
    private var settingsWindow: SettingsWindow?
    private var developerLink: DeveloperLink?
    private var onboarding: Onboarding?
    /// Who of the notcho apps running hosts the notch (spec §15.8).
    private var handoff: Handoff?
    /// A standalone app's updates (spec §15.8); `nil` for notcho.app and an app without a feed.
    private var updater: Updater?
    /// notcho.app, or a standalone app around one plugin (spec §15.8), as the bundle's config says.
    private var mode = AppMode.shared
    /// `~/Library/Logs/<bundle id>` (in the app container under the App Sandbox), where the
    /// rotating log file goes (spec §14.1).
    private static let logsFolder = FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("Logs", isDirectory: true)  // not localized: a folder name
        .appendingPathComponent(Bundle.main.bundleIdentifier ?? "notcho", isDirectory: true)  // not localized: a folder name
    private static let systemLog = SystemLog(file: LogFile(folder: logsFolder.path))
    /// One modal at a time: prompts, notices' alerts and the Open panel, each after the caller's turn.
    private static let modals = ModalQueue { show in DispatchQueue.main.async { show() } }
    /// What the user is told; alerts wait until launch finishes.
    private let notices = Notices(outlets: NoticeSystem(systemLog: AppDelegate.systemLog), modals: AppDelegate.modals)
    /// Packages opened, which wait for the core when opened at launch.
    private lazy var packages = PackageOpener(describe: userMessage, failed: { [notices] in notices.post($0) })
    /// Runs the app shell's commands once the core is built.
    private var runCommand: (@MainActor (CoreCommand) -> Void)?

    func applicationDidFinishLaunching(_ notification: Notification) {
        do {
            mode = try Self.readMode()
        } catch {
            // not localized: written to stderr, as the app quits
            fail("notcho couldn't start: \(error.message)")
        }
        do {
            core = try startCore()
        } catch {
            // not localized: written to stderr, as the app quits
            fail("notcho couldn't start: \(userMessage(error))")
        }
        let versions = versions()
        // not localized: stderr
        let named = mode.managesPlugins ? "" : " as \(mode.name)"
        let line =
            "notcho launched\(named): host kit \(NotchoHostKit.version), core \(versions.core), "  // not localized: stderr
            + "protocol \(versions.protocol), bridge ABI \(versions.bridgeAbi)\n"  // not localized: stderr
        // The smoke test (hosts/macos/smoke.sh) waits for this line; stderr isn't buffered.
        FileHandle.standardError.write(Data(line.utf8))
        notices.ready()
    }

    private func startCore() throws -> Core {
        let displays = Displays.report(Screen.connected)
        // not localized: written to stderr, as the app quits
        guard let first = displays.first else { throw CoreError.InvalidConfig(message: "no display connected") }
        let link = CoreLink()
        let log = Self.systemLog
        let windows = Panels()
        let mouse = Mouse(panels: windows) { link.send($0) }
        mouse.screens = Screen.connected
        let images = ImageStore()
        windows.images = images
        let panels = NotchPanels(
            screens: { Screen.connected }, host: windows, icons: .bundled, images: images,
            shapeChanged: { mouse.shapeChanged(display: $0, to: $1) })
        // Every app draws once it hosts (spec §15.8): one notch, whichever notcho apps run.
        panels.drawing = false
        let keyboard = Keyboard(panels: windows) { link.send($0) }
        windows.keyDown = { keyboard.pressed($1, modifiers: $2, display: $0) }
        windows.resignedKey = { keyboard.resignedKey(display: $0) }
        let swipes = PageSwipes { link.send($0) }
        windows.scrolled = { swipes.scrolled(display: $0, $1, dx: $2, dy: $3) }
        let hotkeys = makeHotkeys(mouse: mouse, link: link)
        self.hotkeys = hotkeys
        let settings = HostSettingsApplier(
            hotkey: { [notices] in Self.register($0, with: hotkeys, notices: notices) }, hidesFromSharing: { windows.hidesFromSharing = $0 }
        )
        windows.controls = { display in
            PanelControls(
                events: ControlEvents(
                    send: { link.send($0) },
                    after: { delay, work in
                        Task {
                            try? await Task.sleep(for: .seconds(delay))
                            work()
                        }
                    }),
                textFieldFocused: { keyboard.textField(focused: $0, display: display) })
        }
        let plugins = PluginsSettingsModel { [weak self] in self?.runCommand?($0) }
        let store = mode.managesPlugins ? StoreSettingsModel { [weak self] in self?.runCommand?($0) } : nil
        let data = try dataDir()
        let core = try Core(
            config: CoreConfig(
                dataDir: data, hostVersion: hostVersion, display: json(first),
                languages: Locale.preferredLanguages, held: true),
            presenter: PresenterPort(log: log, images: images) {
                panels.present($0)
                keyboard.present($0)
                swipes.present($0)
            },
            clipboard: ClipboardPort(core: link, pasteboard: SystemPasteboard()),
            urls: UrlOpenerPort(opener: Workspace()),
            prompter: PrompterPort(core: link, sheets: AlertSheets(), modals: Self.modals),
            notifier: NotifierPort(center: notices),
            logger: log,
            settings: SettingsPort(log: log, applier: settings),
            plugins: PluginsPort(log: log, model: plugins, store: store))
        link.connect(core)
        startHandoff(core: core, panels: panels, log: log)
        // notcho.app offers its bundled plugins once the user is onboarded: their prompt follows the
        // onboarding. A standalone app offers its plugin at once.
        makeShell(core: core, data: data, settings: settings, plugins: plugins, store: store, hotkeys: hotkeys) { [weak self] in
            self?.installBundled(core, log: log)
        }
        if !mode.onboards { installBundled(core, log: log) }
        observeAppearance { link.send($0) }
        let system = SystemMonitor(readings: SystemReader(), ownPID: getpid()) { link.send($0) }
        observeSystem(system, panels: panels, mouse: mouse)
        monitorMouse(mouse)
        system.start()
        self.system = system
        return core
    }

    /// Elects among the notcho apps running (spec §15.8): a standalone app hands its plugin to the
    /// host and notcho.app joins it, and each draws once it hosts itself. An app older than the other
    /// prompts its user to update (notcho.app, without an updater, only says so). The shared folder
    /// is in the user's real home, not the App Sandbox's container. A handoff that can't start hosts
    /// alone (the core decides).
    private func startHandoff(core: Core, panels: NotchPanels, log: SystemLog) {
        let home = getpwuid(getuid())?.pointee.pw_dir.map { String(cString: $0) }
        let package = mode.managesPlugins ? nil : Bundle.main.resourceURL?.appendingPathComponent(mode.bundledPlugin).path
        let events = HandoffPort(
            center: notices, hosting: { hosting in panels.drawing = hosting },
            outdated: { [weak self] in self?.updater?.promptToUpdate() })
        let app = HandoffApp(
            name: mode.name, bundleId: Bundle.main.bundleIdentifier ?? "notcho", home: home, package: package,
            development: mode.isDevelopmentBuild)
        do { handoff = try Handoff.start(core: core, app: app, events: events) } catch {
            // not localized: a log line
            log.log(level: .error, plugin: nil, message: "the hosting handoff didn't start: \(userMessage(error))")
        }
    }

    /// The menu bar item, the Settings window and the developer connection, whose `developer.json`
    /// goes in `data`, the Application Support folder (spec §13.4); a command the core refuses is
    /// told to the user. `offer` offers the bundled plugin: once onboarded, or from a standalone app's menu.
    private func makeShell(
        core: Core, data: String, settings: HostSettingsApplier, plugins: PluginsSettingsModel, store: StoreSettingsModel?,
        hotkeys: Hotkeys,
        offer: @escaping @MainActor () -> Void
    ) {
        let failed: @MainActor (any Error) -> Void = { [notices] error in
            notices.post(NoticeText(level: .error, plugin: nil, message: userMessage(error)))
        }
        // Weak: the core holds the settings models through its settings port, and they hold `run`.
        let run: @MainActor (CoreCommand) -> Void = { [weak core] command in
            do { try core?.run(command) } catch { failed(error) }
        }
        let general = GeneralSettingsModel(
            login: LoginItems(), conflict: { hotkeys.conflict($0) }, run: run,
            later: { send in DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { send() } })
        runCommand = run
        let developer = makeDeveloper(core: core, data: data, run: run, failed: failed)
        let window = SettingsWindow(mode: mode, general: general, plugins: plugins, store: store, developer: developer)
        developer?.presented = { window.show(.developer) }
        let updater = Updater(mode: mode, info: Bundle.main.infoDictionary) { SparkleUpdates() }
        self.updater = updater
        let menu = StatusMenu(
            mode: mode, run: run,
            open: { [packages] in packages.open($0) },
            openSettings: { window.show() }, offer: offer, checkForUpdates: updater.map { updater in { updater.promptToUpdate() } },
            plugins: plugins, modals: Self.modals)
        let welcome = OnboardingWindow()
        let onboarding =
            mode.onboards ? Onboarding(show: { [weak self] in welcome.show { self?.onboarding?.gotIt() } }, run: run, done: offer) : nil
        self.onboarding = onboarding
        settings.reported = { [weak menu] in
            menu?.settings = $0
            general.settings = $0
            developer?.connectionReported($0.developerConnection)
            onboarding?.reported($0)
        }
        (self.menu, settingsWindow) = (menu, window)
        packages.install = { try core.install(path: $0) }
    }

    /// The developer connection and its Settings pane (spec §13.4), which a standalone app has only
    /// in a development build.
    private func makeDeveloper(
        core: Core, data: String, run: @escaping @MainActor (CoreCommand) -> Void, failed: @escaping @MainActor (any Error) -> Void
    ) -> DeveloperSettingsModel? {
        guard mode.hasDeveloperConnection else { return nil }
        let link = DeveloperLink(core: core, folder: data)
        let developer = DeveloperSettingsModel(
            connection: link, modals: Self.modals, run: run, revealLogs: { revealLogs(in: Self.logsFolder) })
        link.asked = { developer.asked($0) }
        link.ended = { developer.ended($0) }
        link.failed = {
            failed($0)
            developer.failed()
        }
        developerLink = link
        return developer
    }

    /// Hands the core the plugin the app bundles (spec §15.6: Focus; §15.8: a standalone app's own),
    /// which asks the user to install it unless they had it before (a standalone app's, whenever it
    /// isn't installed); a package that is missing or can't be read is logged, and the app goes on without it.
    private func installBundled(_ core: Core, log: SystemLog) {
        let name = mode.bundledPlugin
        guard let package = Bundle.main.resourceURL?.appendingPathComponent(name),
            FileManager.default.fileExists(atPath: package.path)
        else {
            log.log(level: .error, plugin: nil, message: "the bundled plugin \(name) is missing")  // not localized: a log line
            return
        }
        do { try core.installBundled(path: package.path, again: mode.offersPluginAgain) } catch {
            // not localized: a log line
            log.log(level: .error, plugin: nil, message: "the bundled plugin \(name) wasn't installed: \(userMessage(error))")
        }
    }

    /// A `.notchoplugin` double-clicked in the Finder (the app owns the file type, project.yml); a
    /// standalone app installs none.
    func application(_ application: NSApplication, open urls: [URL]) {
        guard mode.managesPlugins else { return }
        packages.open(urls)
    }

    /// The bundle's single-app config (spec §15.8); without one the app is notcho.app.
    private static func readMode() throws(AppModeError) -> AppMode {
        // not localized: a resource name
        let url = Bundle.main.url(forResource: "notcho-app", withExtension: "json")
        let config: Data?
        do { config = try url.map { try Data(contentsOf: $0) } } catch { throw .invalidConfig }
        return try AppMode.read(config: config)
    }

    func applicationWillTerminate(_ notification: Notification) {
        _ = hotkeys?.set(nil)
        // Deletes `developer.json`, so `notcho dev --app` doesn't find a stale port.
        developerLink?.stop()
        // Hands the plugin back, or stops hosting, so the others elect at once.
        handoff?.stop()
        // The log is static, so never deinitialised: its dropped-line summaries are written here.
        Self.systemLog.flush()
    }

    /// The global hotkey, registered once the core reports the `hotkey` setting (ADR 0007).
    private func makeHotkeys(mouse: Mouse, link: CoreLink) -> Hotkeys {
        let carbon = CarbonHotkeys()
        let hotkeys = Hotkeys(registrar: carbon, display: { mouse.display(at: NSEvent.mouseLocation) }, send: { link.send($0) })
        carbon.pressed = { hotkeys.pressed() }
        return hotkeys
    }

    /// Registers `hotkey`, or none when it is cleared, telling the user when it is taken.
    private static func register(_ hotkey: Hotkey?, with hotkeys: Hotkeys, notices: Notices) {
        if case .conflict(let conflict) = hotkeys.set(hotkey), let hotkey {
            notices.post(NoticeText(level: .warning, plugin: nil, message: conflict.message(hotkey)))
        }
    }

    /// The app container's Application Support folder, or the user's outside the App Sandbox.
    private func dataDir() throws -> String {
        let support = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
        // not localized: a folder name
        return support.appendingPathComponent(Bundle.main.bundleIdentifier ?? "notcho", isDirectory: true).path
    }

    /// The notcho runtime's version, not a standalone app's own (spec §15.8).
    private var hostVersion: String { AppMode.runtimeVersion(info: Bundle.main.infoDictionary) }

    private func json(_ value: some Encodable) -> String {
        // Displays are numbers and strings: encoding can't fail.
        String(decoding: try! JSONEncoder().encode(value), as: UTF8.self)
    }

    private func fail(_ message: String) -> Never {
        FileHandle.standardError.write(Data("\(message)\n".utf8))
        exit(1)
    }
}

extension IconMap {
    /// The generated `icons.json` the app bundles; without it every icon is the placeholder.
    static let bundled =
        Bundle.main.url(forResource: "icons", withExtension: "json").flatMap { try? Data(contentsOf: $0) }.flatMap(IconMap.init(json:))
        ?? IconMap()
}
