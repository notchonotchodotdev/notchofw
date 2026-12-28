import Foundation
import NotchoCoreFFI
import NotchoHostKit
import Testing
import os

@testable import NotchoHostPorts

/// Records what reaches the core; thread-safe, since ports answer from the main actor.
private final class FakeCore: HostEventSink, @unchecked Sendable {
    private let lock = NSLock()
    private var sent: [String] = []
    var refuse = false

    var events: [String] { lock.withLock { sent } }

    func send(event: String) throws {
        if refuse { throw CoreError.Full }
        lock.withLock { sent.append(event) }
    }
}

/// Fakes of the system services, on the main actor like the AppKit adapters.
@MainActor
private final class FakeSystem: TextPasteboard, URLOpening, NoticePosting, PermissionSheets {
    var text: String?
    var opened: [URL] = []
    var posted: [NoticeText] = []
    var shown: [PermissionSheet] = []
    var closed = 0
    var answer: ((Set<String>?) -> Void)?
    var onMain = true

    func readText() -> String? {
        onMain = onMain && Thread.isMainThread
        return text
    }

    func writeText(_ text: String) {
        onMain = onMain && Thread.isMainThread
        self.text = text
    }

    func open(_ url: URL) {
        onMain = onMain && Thread.isMainThread
        opened.append(url)
    }

    func post(_ notice: NoticeText) {
        onMain = onMain && Thread.isMainThread
        posted.append(notice)
    }

    func show(_ sheet: PermissionSheet, answer: @escaping @MainActor (Set<String>?) -> Void) {
        onMain = onMain && Thread.isMainThread
        shown.append(sheet)
        self.answer = answer
    }

    func close() { closed += 1 }
}

/// Waits up to 10 s for `done`, giving the ports' main-actor hops time to run.
@MainActor
private func eventually(_ done: () -> Bool) async throws {
    for _ in 0..<1000 where !done() {
        try await Task.sleep(for: .milliseconds(10))
    }
    #expect(done())
}

/// Calls `body` off the main actor, as the core's thread does.
private func fromTheCore(_ body: @escaping @Sendable () -> Void) async {
    await Task.detached(operation: body).value
}

/// Records log lines.
private final class FakeLog: LogPort, @unchecked Sendable {
    private let lock = NSLock()
    private var recorded: [String] = []

    var lines: [String] { lock.withLock { recorded } }

    func log(level: LogLevel, plugin: String?, message: String) { lock.withLock { recorded.append("\(level) \(message)") } }
}

@MainActor
@Test func thePresenterDeliversFramesOnTheMainActorInOrderAndLogsMalformedOnes() async throws {
    var frames: [Frame] = []
    let log = FakeLog()
    let presenter = PresenterPort(log: log, images: ImageStore()) { frames.append($0) }
    let state = #"{"seq":2,"display":"A","state":{"type":"idle"}}"#
    let render = #"{"seq":1,"plugin":"p","revision":1,"slots":{}}"#
    await fromTheCore {
        presenter.applyState(frame: state)
        presenter.render(frame: render)
        presenter.applyState(frame: "{")
        presenter.render(frame: "[")
    }
    try await eventually { frames.count == 2 }
    #expect(frames.map(\.json) == [state, render])
    #expect(
        log.lines == ["error a state frame without seq and display dropped: {", "error a render frame without seq and plugin dropped: ["])
}

/// Waits for everything the ports queued on the main queue so far.
private func mainQueueDrained() async {
    await withCheckedContinuation { done in DispatchQueue.main.async { done.resume() } }
}

/// An image's pixels reach the store on the main actor; pixels of the wrong size are logged and
/// dropped, so the placeholder stays.
@MainActor
@Test func thePresenterStoresImagesOnTheMainActorAndLogsMalformedOnes() async throws {
    let log = FakeLog()
    let images = ImageStore()
    let presenter = PresenterPort(log: log, images: images) { _ in }
    await fromTheCore {
        presenter.image(plugin: "p", src: "assets/a.png", width: 1, height: 1, rgba: Data([1, 2, 3, 4]))
        presenter.image(plugin: "p", src: "assets/b.png", width: 2, height: 1, rgba: Data([1, 2, 3, 4]))
    }
    await mainQueueDrained()
    #expect(images.image(plugin: "p", src: "assets/a.png")?.width == 1)
    #expect(images.image(plugin: "p", src: "assets/b.png") == nil)
    #expect(log.lines == ["error p's image assets/b.png dropped: 2 × 1 px but 4 bytes"])
}

/// Forgetting a plugin's images drops them on the main actor, after the images sent before it;
/// other plugins keep theirs, and the plugin's next images are kept again.
@MainActor
@Test func thePresenterForgetsAPluginsImagesOnTheMainActorInOrder() async throws {
    let images = ImageStore()
    let presenter = PresenterPort(log: FakeLog(), images: images) { _ in }
    let pixel = Data([1, 2, 3, 4])
    await fromTheCore {
        presenter.image(plugin: "p", src: "assets/a.png", width: 1, height: 1, rgba: pixel)
        presenter.image(plugin: "q", src: "assets/a.png", width: 1, height: 1, rgba: pixel)
        presenter.forgetImages(plugin: "p")
        presenter.image(plugin: "p", src: "assets/b.png", width: 1, height: 1, rgba: pixel)
    }
    await mainQueueDrained()
    #expect(images.image(plugin: "p", src: "assets/a.png") == nil)
    #expect(images.image(plugin: "p", src: "assets/b.png") != nil)
    #expect(images.image(plugin: "q", src: "assets/a.png") != nil)
}

@MainActor
@Test func theClipboardAnswersAReadWithThePasteboardsText() async throws {
    let core = FakeCore()
    let link = CoreLink()
    link.connect(core)
    let system = FakeSystem()
    system.text = "hello"
    let clipboard = ClipboardPort(core: link, pasteboard: system)
    await fromTheCore { clipboard.readText(requestId: 4) }
    try await eventually { !core.events.isEmpty }
    #expect(core.events == [HostEvents.clipboardText(requestId: 4, text: "hello")])
    #expect(system.onMain)
}

@MainActor
@Test func aWriteThenAReadReadsWhatWasWritten() async throws {
    let core = FakeCore()
    let link = CoreLink()
    link.connect(core)
    let system = FakeSystem()
    let clipboard = ClipboardPort(core: link, pasteboard: system)
    await fromTheCore {
        for n in 0..<100 { clipboard.writeText(text: "\(n)") }
        clipboard.readText(requestId: 1)
    }
    try await eventually { !core.events.isEmpty }
    #expect(core.events == [HostEvents.clipboardText(requestId: 1, text: "99")], "calls run in the order the core made them")
    #expect(system.onMain)
}

@MainActor
@Test func anAnswerToACoreThatIsGoneOrRefusesIsDropped() async throws {
    let system = FakeSystem()
    let unconnected = ClipboardPort(core: CoreLink(), pasteboard: system)
    let refusing = FakeCore()
    refusing.refuse = true
    let link = CoreLink()
    link.connect(refusing)
    let full = ClipboardPort(core: link, pasteboard: system)
    await fromTheCore {
        unconnected.readText(requestId: 1)
        full.readText(requestId: 2)
        unconnected.writeText(text: "done")
    }
    try await eventually { system.text == "done" }
    #expect(refusing.events.isEmpty)
}

@MainActor
@Test func theLinkHoldsTheCoreWeakly() {
    let link = CoreLink()
    weak var held: FakeCore?
    do {
        let core = FakeCore()
        held = core
        link.connect(core)
    }
    #expect(held == nil)
    link.send("ignored")
}

@MainActor
@Test func theURLOpenerOpensHttpsAndMailtoOnly() async throws {
    let system = FakeSystem()
    let opener = UrlOpenerPort(opener: system)
    await fromTheCore {
        opener.openUrl(url: "file:///etc/passwd")
        opener.openUrl(url: "https://example.com")
        opener.openUrl(url: "javascript:alert(1)")
        opener.openUrl(url: "mailto:a@example.com")
    }
    try await eventually { system.opened.count == 2 }
    #expect(system.opened.map(\.absoluteString) == ["https://example.com", "mailto:a@example.com"])
    #expect(system.onMain)
}

@MainActor
@Test func theNotifierPostsEachSeverity() async throws {
    let system = FakeSystem()
    let notifier = NotifierPort(center: system)
    await fromTheCore {
        notifier.notify(notice: Notice(severity: .info, plugin: nil, message: "a"))
        notifier.notify(notice: Notice(severity: .warning, plugin: "p", message: "b"))
        notifier.notify(notice: Notice(severity: .error, plugin: nil, message: "c"))
    }
    try await eventually { system.posted.count == 3 }
    #expect(
        system.posted == [
            NoticeText(level: .info, plugin: nil, message: "a"), NoticeText(level: .warning, plugin: "p", message: "b"),
            NoticeText(level: .error, plugin: nil, message: "c"),
        ])
    #expect(system.onMain)
}

@MainActor
@Test func theHandoffSaysWhetherTheAppHostsAndPostsTheHostsNotices() async throws {
    let system = FakeSystem()
    let heard = Heard()
    let handoff = HandoffPort(center: system, hosting: { heard.values.append($0) }, outdated: {})
    await fromTheCore {
        handoff.hosting(hosting: true)
        handoff.notice(notice: Notice(severity: .warning, plugin: nil, message: "refused"))
        handoff.hosting(hosting: false)
    }
    try await eventually { heard.values.count == 2 && system.posted.count == 1 }
    #expect(heard.values == [true, false])
    #expect(system.posted == [NoticeText(level: .warning, plugin: nil, message: "refused")])
}

@MainActor
@Test func anOutdatedAppPostsWhyAndPromptsItsUserToUpdate() async throws {
    let system = FakeSystem()
    let heard = Heard()
    let handoff = HandoffPort(center: system, hosting: { _ in }, outdated: { heard.values.append(true) })
    await fromTheCore {
        handoff.outdated(notice: Notice(severity: .warning, plugin: nil, message: "update notcho"))
    }
    try await eventually { heard.values.count == 1 && system.posted.count == 1 }
    #expect(system.posted == [NoticeText(level: .warning, plugin: nil, message: "update notcho")])
}

@MainActor
private final class Heard {
    var values: [Bool] = []
}

private let update = PermissionPrompt(
    id: 9, plugin: "com.example.weather", name: "Weather", author: "Ada", version: "2.0.0", permissions: ["storage", "network"],
    replaces: Replaces(version: "3.0.0", downgrade: true, paid: true), preselected: ["network"],
    signer: Signer(fingerprint: "3475 0f98 bd59 fcfc", marketplace: "M", newlySigned: true))

@MainActor
@Test func thePrompterShowsTheRequestAndSendsTheDecision() async throws {
    let core = FakeCore()
    let link = CoreLink()
    link.connect(core)
    let system = FakeSystem()
    let prompter = PrompterPort(core: link, sheets: system, modals: ModalQueue { $0() })
    await fromTheCore { prompter.prompt(request: update) }
    try await eventually { system.answer != nil }
    let request = PermissionRequest(
        id: 9, name: "Weather", author: "Ada", version: "2.0.0", permissions: ["storage", "network"], replacing: "3.0.0",
        downgrade: true, preselected: ["network"], fingerprint: "3475 0f98 bd59 fcfc", marketplace: "M", newlySigned: true,
        paid: true)
    #expect(system.shown == [PermissionSheet(request)])
    system.answer?(["network"])
    #expect(core.events == [HostEvents.permissionDecision(requestId: 9, granted: ["network"])])
    #expect(system.onMain)
}

@MainActor
@Test func thePrompterSendsACancelAsADecline() async throws {
    let core = FakeCore()
    let link = CoreLink()
    link.connect(core)
    let system = FakeSystem()
    let prompter = PrompterPort(core: link, sheets: system, modals: ModalQueue { $0() })
    await fromTheCore { prompter.prompt(request: update) }
    try await eventually { system.answer != nil }
    system.answer?(nil)
    #expect(core.events == [HostEvents.permissionCancelled(requestId: 9)])
}

@MainActor
@Test func aNewInstallReplacesNothing() async throws {
    let system = FakeSystem()
    let prompter = PrompterPort(core: CoreLink(), sheets: system, modals: ModalQueue { $0() })
    let install = PermissionPrompt(
        id: 1, plugin: "p", name: "P", author: nil, version: "1.0.0", permissions: [], replaces: nil, preselected: [],
        signer: nil)
    await fromTheCore { prompter.prompt(request: install) }
    try await eventually { !system.shown.isEmpty }
    #expect(system.shown.first?.confirm == "Install")
    #expect(system.shown.first?.message.hasPrefix("notcho can't tell who made this plugin") == true)
}

@MainActor
@Test func theCoreDismissingAPromptClosesIt() async throws {
    for _ in 0..<50 {
        let system = FakeSystem()
        let prompter = PrompterPort(core: CoreLink(), sheets: system, modals: ModalQueue { $0() })
        await fromTheCore {
            prompter.prompt(request: update)
            prompter.dismiss(requestId: 9)
        }
        try await eventually { system.closed == 1 }
    }
}

@MainActor
@Test func theSettingsPortAppliesSettingsOnTheMainActorAndLogsMalformedOnes() async throws {
    var applied: [String] = []
    let log = FakeLog()
    let applier = HostSettingsApplier(
        hotkey: { applied.append("hotkey \($0.map(String.init(describing:)) ?? "none") \(Thread.isMainThread)") },
        hidesFromSharing: { applied.append("sharing \($0) \(Thread.isMainThread)") })
    let port = SettingsPort(log: log, applier: applier)
    await fromTheCore {
        port.settingsChanged(settings: "{")
        port.settingsChanged(settings: #"{"hotkey":{"key":"N","modifiers":["control"]},"hideFromSharing":true}"#)
    }
    try await eventually { applied.count == 2 }
    #expect(applied == ["hotkey ⌃N true", "sharing true true"])
    #expect(log.lines == ["error settings that don't parse dropped: {"])
}

@MainActor
@Test func thePluginsPortShowsTheListOnTheMainActorAndLogsMalformedOnes() async throws {
    let log = FakeLog()
    let model = PluginsSettingsModel { _ in }
    let port = PluginsPort(log: log, model: model)
    let list = #"[{"id":"dev.a","name":"A","version":"1.0.0","enabled":true,"requested":[],"granted":[],"error":null}]"#
    await fromTheCore {
        port.pluginsChanged(plugins: "{")
        port.pluginsChanged(plugins: list)
    }
    try await eventually { model.plugins != nil }
    #expect(model.plugins?.map(\.id) == ["dev.a"])
    #expect(log.lines == ["error plugin list that doesn't parse dropped: {"])
}

@MainActor
@Test func thePluginsPortShowsTheStoreOnTheMainActorAndLogsMalformedOnes() async throws {
    let log = FakeLog()
    let store = StoreSettingsModel { _ in }
    let port = PluginsPort(log: log, model: PluginsSettingsModel { _ in }, store: store)
    let report = #"{"state":"loading","error":null,"marketplace":null,"query":"","category":null,"categories":[],"listings":[]}"#
    await fromTheCore {
        port.storeChanged(store: "{")
        port.storeChanged(store: report)
    }
    try await eventually { store.store != nil }
    #expect(store.store?.state == .loading)
    #expect(log.lines == ["error store that doesn't parse dropped: {"])
}

/// A standalone app has no store: the core's reports of it are dropped.
@Test func aPluginsPortWithoutAStoreDropsItsReports() async {
    let log = FakeLog()
    let port = PluginsPort(log: log, model: await PluginsSettingsModel { _ in })
    await fromTheCore { port.storeChanged(store: "{") }
    #expect(log.lines.isEmpty)
}

@Test(arguments: [
    (LogLevel.debug, OSLogType.debug), (.info, .info), (.warn, .default), (.error, .error),
])
func logLevelsMapToTheSystemLogs(level: LogLevel, type: OSLogType) {
    #expect(SystemLog.type(of: level) == type)
}

@Test func theSystemLogTakesCoreAndPluginLines() async {
    let log = SystemLog()
    await fromTheCore {
        log.log(level: .info, plugin: nil, message: "core line")
        log.log(level: .error, plugin: "com.example.a", message: "plugin line")
    }
    log.notice(NoticeText(level: .warning, plugin: nil, message: "no file"))
}

@Test(arguments: [(NoticeLevel.info, LogLevel.info), (.warning, .warn), (.error, .error)])
func noticeLevelsMapToLogLevels(notice: NoticeLevel, level: LogLevel) {
    #expect(SystemLog.level(of: notice) == level)
}

/// The lines of the log file in `folder`, without their times.
private func logged(in folder: URL) throws -> [Substring] {
    try String(contentsOf: folder.appendingPathComponent("notcho.log"), encoding: .utf8)
        .split(separator: "\n").map { $0.dropFirst(25) }
}

@MainActor
@Test func theSystemLogAlsoWritesLogsAndNoticesToTheLogFile() async throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("notcho logs \(UUID().uuidString)")
    let log = SystemLog(file: LogFile(folder: folder.path))
    await fromTheCore {
        log.log(level: .debug, plugin: nil, message: "too fine for the file")
        log.log(level: .warn, plugin: "com.example.a", message: "plugin line")
    }
    log.notice(NoticeText(level: .error, plugin: "com.example.a", message: "not installed: refused"))
    log.notice(NoticeText(level: .info, plugin: nil, message: "installed"))
    #expect(
        try logged(in: folder) == [
            "WARN  com.example.a plugin line", "ERROR com.example.a not installed: refused", "INFO  core installed",
        ])
}

@MainActor
@Test func aNoticeAboutAPluginReachesTheLogFileAfterItsLinesUsedUpTheirBudget() async throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("notcho logs \(UUID().uuidString)")
    let log = SystemLog(file: LogFile(folder: folder.path))
    await fromTheCore {
        // 1,024-byte lines fill the plugin's 64 KB to the byte.
        for _ in 0..<64 { log.log(level: .info, plugin: "com.example.a", message: String(repeating: "x", count: 978)) }
    }
    log.notice(NoticeText(level: .error, plugin: "com.example.a", message: "crashed"))
    #expect(try logged(in: folder).last == "ERROR com.example.a crashed")
}

/// The app keeps its log file to the end, so quitting flushes the summaries still waiting.
@MainActor
@Test func flushingTheSystemLogWritesTheLogFilesWaitingSummaries() async throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("notcho logs \(UUID().uuidString)")
    let log = SystemLog(file: LogFile(folder: folder.path))
    await fromTheCore {
        // 1,024-byte lines: the 65th is past the plugin's 64 KB.
        for _ in 0..<65 { log.log(level: .info, plugin: "com.example.a", message: String(repeating: "x", count: 978)) }
    }
    log.flush()
    SystemLog().flush()
    #expect(try logged(in: folder).last == "WARN  com.example.a wrote 1 lines too many to the log; dropped")
}

private func display() -> String {
    #"{"id":"D","bounds":{"x":0,"y":0,"width":1512,"height":982},"scale":2,"notch":null,"menuBarHeight":37,"isBuiltin":true}"#
}

/// The real core with these ports: it answers through the link, and the link doesn't keep it alive.
@MainActor
@Test func theRealCoreRunsWithThePortsAndIsFreedWhenDropped() async throws {
    let system = FakeSystem()
    let link = CoreLink()
    var frames: [Frame] = []
    var hidden: Bool?
    let installed = PluginsSettingsModel { _ in }
    weak var held: Core?
    do {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("notcho ports \(UUID().uuidString)").path
        let core = try Core(
            config: CoreConfig(dataDir: dir, hostVersion: "1.0.0", display: display(), languages: ["en"]),
            presenter: PresenterPort(log: FakeLog(), images: ImageStore()) { frames.append($0) },
            clipboard: ClipboardPort(core: link, pasteboard: system),
            urls: UrlOpenerPort(opener: system), prompter: PrompterPort(core: link, sheets: system, modals: ModalQueue { $0() }),
            notifier: NotifierPort(center: system), logger: SystemLog(),
            settings: SettingsPort(log: FakeLog(), applier: HostSettingsApplier(hotkey: { _ in }, hidesFromSharing: { hidden = $0 })),
            plugins: PluginsPort(log: FakeLog(), model: installed))
        held = core
        link.connect(core)
        try core.send(event: #"{"type":"displaysChanged","value":[\#(display())]}"#)
        try await eventually { !frames.isEmpty && hidden == false && installed.plugins == [] }
    }
    try await eventually { held == nil }
}
