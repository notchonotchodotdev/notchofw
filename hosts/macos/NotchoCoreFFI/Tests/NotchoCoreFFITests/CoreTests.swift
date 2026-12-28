import Foundation
import NotchoCoreFFI
import Testing

/// Every entry point of the core's FFI, through the generated bindings, with fake ports.
private let display = """
    {"id": "37D8832A-2D66-02CA-B9F7-8F30A301B230",
     "bounds": {"x": 0, "y": 0, "width": 1512, "height": 982}, "scale": 2,
     "notch": {"x": 653, "y": 0, "width": 206, "height": 32},
     "menuBarHeight": 37, "isBuiltin": true}
    """

private let displaysChanged = #"{"type": "displaysChanged", "value": [\#(display)]}"#

/// Records every port call as text; ports run on the core's thread.
private final class FakeHost: Presenter, Clipboard, UrlOpener, PermissionPrompter, Notifier, LogPort, SettingsObserver,
    PluginsObserver,
    @unchecked Sendable
{
    private let lock = NSLock()
    private var recorded: [String] = []

    var calls: [String] { lock.withLock { recorded } }

    private func record(_ call: String) { lock.withLock { recorded.append(call) } }

    func applyState(frame: String) { record("state \(frame)") }
    func render(frame: String) { record("render \(frame)") }
    func image(plugin: String, src: String, width: UInt32, height: UInt32, rgba: Data) { record("image \(plugin) \(src)") }
    func forgetImages(plugin: String) { record("forget \(plugin)") }
    func readText(requestId: UInt64) { record("read \(requestId)") }
    func writeText(text: String) { record("write \(text)") }
    func openUrl(url: String) { record("open \(url)") }
    func prompt(request: PermissionPrompt) { record("prompt \(request.plugin)") }
    func dismiss(requestId: UInt64) { record("dismiss \(requestId)") }
    func notify(notice: Notice) { record("notice \(notice.message)") }
    func log(level: LogLevel, plugin: String?, message: String) { record("log \(message)") }
    func settingsChanged(settings: String) { record("settings \(settings)") }
    func pluginsChanged(plugins: String) { record("plugins \(plugins)") }
    func storeChanged(store: String) { record("store \(store)") }

    /// Waits up to 30 s (CI under coverage is slow) for a call starting with `prefix`.
    func waitFor(_ prefix: String) async throws -> String {
        for _ in 0..<3000 {
            if let call = calls.first(where: { $0.hasPrefix(prefix) }) { return call }
            try await Task.sleep(for: .milliseconds(10))
        }
        Issue.record("no call starting with \(prefix): \(calls)")
        return ""
    }
}

private func dataDir() -> String {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("notcho ffi \(UUID().uuidString)")
    return url.path
}

private func start(_ host: FakeHost, dataDir: String = dataDir(), display: String = display) throws -> Core {
    let config = CoreConfig(dataDir: dataDir, hostVersion: "1.0.0", display: display, languages: ["en"])
    return try Core(
        config: config, presenter: host, clipboard: host, urls: host, prompter: host, notifier: host, logger: host, settings: host,
        plugins: host)
}

@Test func versionsNameProtocolOneAndBridgeAbiOne() {
    let versions = versions()
    #expect(versions.protocol == [1])
    #expect(versions.bridgeAbi == 1)
    #expect(versions.core.split(separator: ".").count == 3)
}

@Test func displaysReachThePresenterAsAStateFrame() async throws {
    let host = FakeHost()
    let core = try start(host)
    try core.send(event: displaysChanged)
    let frame = try await host.waitFor("state ")
    #expect(frame.contains(#""state":{"type":"idle"}"#))
}

@Test func aBadConfigThrows() {
    let host = FakeHost()
    #expect(throws: CoreError.self) { try start(host, dataDir: "relative") }
    #expect(throws: CoreError.self) { try start(host, display: "{}") }
}

@Test func aMalformedEventThrowsAndANewerOneIsIgnored() throws {
    let core = try start(FakeHost())
    #expect(throws: CoreError.self) { try core.send(event: "{") }
    try core.send(event: #"{"type": "fromTheFuture"}"#)
}

@Test func afterShutdownEventsAreRefused() throws {
    let core = try start(FakeHost())
    core.shutdown()
    #expect(throws: CoreError.ShutDown) { try core.send(event: displaysChanged) }
}

@Test func callsFromBackgroundThreadsAllArrive() async throws {
    let host = FakeHost()
    let core = try start(host)
    try await withThrowingTaskGroup(of: Void.self) { group in
        for n in 0..<8 {
            group.addTask { try core.send(event: #"{"type": "focus", "value": \#(n % 2 == 0)}"#) }
        }
        try await group.waitForAll()
    }
    try core.send(event: displaysChanged)
    _ = try await host.waitFor("state ")
}

@Test func droppingTheCoreFreesThePorts() async throws {
    weak var held: FakeHost?
    do {
        let host = FakeHost()
        held = host
        let core = try start(host)
        try core.send(event: displaysChanged)
    }
    for _ in 0..<3000 where held != nil {
        try await Task.sleep(for: .milliseconds(10))
    }
    #expect(held == nil)
}

/// A data folder whose `registry.json` holds `registry`.
private func dataDir(registry: String) throws -> String {
    let dir = dataDir()
    try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
    try registry.write(toFile: dir + "/registry.json", atomically: true, encoding: .utf8)
    return dir
}

@Test func anUnreadableRegistryReachesTheNotifier() async throws {
    let host = FakeHost()
    let core = try start(host, dataDir: try dataDir(registry: #"{"schemaVersion": 99, "entries": {}}"#))
    try core.send(event: displaysChanged)
    let notice = try await host.waitFor("notice ")
    #expect(notice.contains("plugin registry"))
}

@Test func theCoreLogsThroughTheLogPort() async throws {
    let host = FakeHost()
    let registry = #"{"schemaVersion": 1, "entries": {"com.example.gone": {"enabled": true, "granted": []}}}"#
    let core = try start(host, dataDir: try dataDir(registry: registry))
    try core.send(event: displaysChanged)
    _ = try await host.waitFor("log registry entry without installed code removed")
}

@Test func theSettingsReachTheObserverAtStartAndOnAChange() async throws {
    let host = FakeHost()
    let core = try start(host)
    try core.send(event: displaysChanged)
    let start = try await host.waitFor("settings ")
    #expect(start.contains(#""hideFromSharing":false"#))
    try core.setSetting(key: "hideFromSharing", value: "true")
    let changed = #"settings {"appearance":{},"compactWidth":120.0,"developerConnection":false,"display":"builtIn","hideFromSharing":true"#
    _ = try await host.waitFor(changed)
}
