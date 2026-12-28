import Foundation
import NotchoCoreFFI
import NotchoHostKit
import Testing

@testable import NotchoHostPorts

/// The developer connection (spec §13.4) through the bindings: the real listener over the real
/// core, reached as `notcho dev --app` reaches it, through `developer.json`.

/// Ports that do nothing: these tests only side-load.
private final class Quiet: Presenter, Clipboard, UrlOpener, PermissionPrompter, Notifier, LogPort, SettingsObserver,
    PluginsObserver, Sendable
{
    func applyState(frame: String) {}
    func render(frame: String) {}
    func image(plugin: String, src: String, width: UInt32, height: UInt32, rgba: Data) {}
    func forgetImages(plugin: String) {}
    func readText(requestId: UInt64) {}
    func writeText(text: String) {}
    func openUrl(url: String) {}
    func prompt(request: PermissionPrompt) {}
    func dismiss(requestId: UInt64) {}
    func notify(notice: Notice) {}
    func log(level: LogLevel, plugin: String?, message: String) {}
    func settingsChanged(settings: String) {}
    func pluginsChanged(plugins: String) {}
    func storeChanged(store: String) {}
}

private func folder() -> URL {
    FileManager.default.temporaryDirectory.appendingPathComponent("notcho developer \(UUID().uuidString)")
}

private func core() throws -> Core {
    let quiet = Quiet()
    let display =
        #"{"id":"D","bounds":{"x":0,"y":0,"width":1512,"height":982},"scale":2,"notch":null,"menuBarHeight":37,"isBuiltin":true}"#
    return try Core(
        config: CoreConfig(dataDir: folder().path, hostVersion: "1.0.0", display: display, languages: ["en"]), presenter: quiet,
        clipboard: quiet, urls: quiet, prompter: quiet, notifier: quiet, logger: quiet, settings: quiet, plugins: quiet)
}

@MainActor private func eventually(_ done: () -> Bool) async throws {
    for _ in 0..<1000 where !done() {
        try await Task.sleep(for: .milliseconds(10))
    }
    #expect(done())
}

private let load = """
    {"v":1,"id":"1","type":"dev.load","payload":{"manifest":{"schemaVersion":1,"id":"com.example.dev","name":"Dev",
    "version":"1.0.0","category":"widget","presentation":"on-demand","engines":{"notcho":"^1.0.0"},"permissions":[]},
    "bundle":"export default { onLoad() {} };"}}
    """

@MainActor
@Test func aSessionAsksIsAllowedLoadsAndEndsWhenDisconnected() async throws {
    let support = folder()
    let core = try core()
    let link = DeveloperLink(core: core, folder: support.path)
    link.failed = { Issue.record("failed: \($0)") }
    var asked: [DevSession] = []
    var ended: [String] = []
    link.asked = { asked.append($0) }
    link.ended = { ended.append($0) }
    link.start()
    let file = support.appendingPathComponent("developer.json")
    let developer = try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any]
    let port = try #require(developer?["port"] as? Int)
    let token = try #require(developer?["token"] as? String)
    let url = try #require(URL(string: "ws://127.0.0.1:\(port)/developer?token=\(token)"))
    let socket = URLSession.shared.webSocketTask(with: url)
    socket.resume()
    try await socket.send(.string(load))
    try await eventually { !asked.isEmpty }
    let session = try #require(asked.first)
    #expect(session.name == "Dev")
    #expect(session.plugin == "com.example.dev")
    link.answer(session: session.id, plugin: session.plugin, approved: true)
    let answer = try await socket.receive()
    guard case .string(let text) = answer else {
        Issue.record("not text: \(answer)")
        return
    }
    #expect(text.contains(#""type":"dev.load""#))
    link.disconnect(session: session.id)
    try await eventually { ended == [session.id] }
    link.stop()
    #expect(!FileManager.default.fileExists(atPath: file.path))
    // Stopped: nothing is left to answer, disconnect or stop.
    link.answer(session: session.id, plugin: session.plugin, approved: true)
    link.disconnect(session: session.id)
    link.stop()
    withExtendedLifetime(core) {}
}

@MainActor
@Test func theLinkDoesNotKeepTheCoreAlive() throws {
    let support = folder()
    var core: Core? = try core()
    weak var held = core
    let link = DeveloperLink(core: try #require(core), folder: support.path)
    link.failed = { Issue.record("failed: \($0)") }
    core = nil
    #expect(held == nil)
    // With the core gone there is nothing to side-load into, so it doesn't listen.
    link.start()
    #expect(!FileManager.default.fileExists(atPath: support.appendingPathComponent("developer.json").path))
}

@MainActor
@Test func aConnectionThatCannotStartIsReported() throws {
    let blocker = folder()
    try Data().write(to: blocker)
    var failures: [String] = []
    let core = try core()
    let link = DeveloperLink(core: core, folder: blocker.appendingPathComponent("inside").path)
    link.failed = { failures.append("\($0)") }
    link.start()
    #expect(failures.count == 1)
    #expect(failures.first?.contains("Developer") == true)
    withExtendedLifetime(core) {}
}
