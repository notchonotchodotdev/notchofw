import Foundation
import NotchoCoreFFI
import NotchoHostKit
import Testing

@testable import NotchoHostPorts

/// Records each call the commands make, by name and arguments.
private final class FakeCommands: CoreCommands {
    var calls: [String] = []
    var refuse: CoreError?

    private func call(_ line: String) throws {
        if let refuse { throw refuse }
        calls.append(line)
    }

    func enable(plugin: String) throws { try call("enable \(plugin)") }
    func disable(plugin: String) throws { try call("disable \(plugin)") }
    func uninstall(plugin: String) throws { try call("uninstall \(plugin)") }
    func grant(plugin: String, permissions: [String]) throws { try call("grant \(plugin) \(permissions)") }
    func setSetting(key: String, value: String) throws { try call("setSetting \(key) \(value)") }
    func checkForUpdates() throws { try call("checkForUpdates") }
    func openStore() throws { try call("openStore") }
    func searchStore(text: String, category: String?) throws { try call("searchStore \(text) \(category ?? "all")") }
    func installFromStore(plugin: String) throws { try call("installFromStore \(plugin)") }
    func openLicense(plugin: String, restore: Bool) throws { try call("openLicense \(plugin) \(restore)") }
}

@Test func eachCommandIsTheCoreCallOfItsName() throws {
    let core = FakeCommands()
    for command: CoreCommand in [
        .enable(plugin: "dev.a"), .disable(plugin: "dev.a"), .uninstall(plugin: "dev.a"),
        .grant(plugin: "dev.a", permissions: ["network", "storage"]), .setSetting(key: "hotkey", value: "null"), .checkForUpdates,
        .openStore, .searchStore(text: "fo", category: nil), .searchStore(text: "", category: "games"),
        .installFromStore(plugin: "dev.a"), .openLicense(plugin: "dev.a", restore: true),
    ] { try core.run(command) }
    #expect(
        core.calls == [
            "enable dev.a", "disable dev.a", "uninstall dev.a", #"grant dev.a ["network", "storage"]"#, "setSetting hotkey null",
            "checkForUpdates", "openStore", "searchStore fo all", "searchStore  games", "installFromStore dev.a",
            "openLicense dev.a true",
        ])
}

@Test func aCommandTheCoreRefusesThrows() {
    let core = FakeCommands()
    core.refuse = .Full
    #expect(throws: CoreError.Full) { try core.run(.enable(plugin: "dev.a")) }
}

private struct Other: Error, LocalizedError {
    var errorDescription: String? { "something else" }
}

@Test func eachCoreErrorReadsAsASentenceForTheUser() {
    #expect(userMessage(CoreError.InvalidCommand(message: "/a b.notchoplugin: not a file")) == "/a b.notchoplugin: not a file")
    #expect(userMessage(CoreError.InvalidConfig(message: "no display")) == "the core couldn't start: no display")
    #expect(userMessage(CoreError.Network(message: "no trust store")) == "the network couldn't be set up: no trust store")
    #expect(userMessage(CoreError.InvalidEvent(message: "bad json")) == "the core refused an event: bad json")
    #expect(userMessage(CoreError.Full) == "notcho is busy. Try again in a moment.")
    #expect(userMessage(CoreError.ShutDown) == "notcho's core has stopped. Quit and reopen notcho.")
    #expect(userMessage(CoreError.Developer(message: "port in use")) == "the developer connection couldn't start: port in use")
    #expect(userMessage(Other()) == "something else")
}
