import Foundation
import NotchoCoreFFI
import NotchoHostKit

/// The core's calls the app shell's commands map to.
public protocol CoreCommands {
    func enable(plugin: String) throws
    func disable(plugin: String) throws
    func uninstall(plugin: String) throws
    func grant(plugin: String, permissions: [String]) throws
    func setSetting(key: String, value: String) throws
    func checkForUpdates() throws
    func openStore() throws
    func searchStore(text: String, category: String?) throws
    func installFromStore(plugin: String) throws
    func openLicense(plugin: String, restore: Bool) throws
}

extension Core: CoreCommands {}

extension CoreCommands {
    /// Runs a command the app shell asks for.
    public func run(_ command: CoreCommand) throws {
        switch command {
        case .enable(let plugin): try enable(plugin: plugin)
        case .disable(let plugin): try disable(plugin: plugin)
        case .uninstall(let plugin): try uninstall(plugin: plugin)
        case .grant(let plugin, let permissions): try grant(plugin: plugin, permissions: permissions)
        case .setSetting(let key, let value): try setSetting(key: key, value: value)
        case .checkForUpdates: try checkForUpdates()
        case .openStore: try openStore()
        case .searchStore(let text, let category): try searchStore(text: text, category: category)
        case .installFromStore(let plugin): try installFromStore(plugin: plugin)
        case .openLicense(let plugin, let restore): try openLicense(plugin: plugin, restore: restore)
        }
    }
}

/// Why the core refused a call, as a notice tells the user.
public func userMessage(_ error: any Error) -> String {
    guard let error = error as? CoreError else { return error.localizedDescription }
    return switch error {
    case .InvalidCommand(let message): message
    case .InvalidConfig(let message): String(localized: "the core couldn't start: \(message)", bundle: .module)
    case .Network(let message): String(localized: "the network couldn't be set up: \(message)", bundle: .module)
    case .InvalidEvent(let message): String(localized: "the core refused an event: \(message)", bundle: .module)
    case .Full: String(localized: "notcho is busy. Try again in a moment.", bundle: .module)
    case .ShutDown: String(localized: "notcho's core has stopped. Quit and reopen notcho.", bundle: .module)
    case .Developer(let message): String(localized: "the developer connection couldn't start: \(message)", bundle: .module)
    }
}
