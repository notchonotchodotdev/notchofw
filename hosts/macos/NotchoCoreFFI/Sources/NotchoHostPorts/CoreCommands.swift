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
        }
    }
}

/// Why the core refused a call, as a notice tells the user.
public func userMessage(_ error: any Error) -> String {
    guard let error = error as? CoreError else { return error.localizedDescription }
    return switch error {
    case .InvalidCommand(let message): message
    case .InvalidConfig(let message): "the core couldn't start: \(message)"
    case .Network(let message): "the network couldn't be set up: \(message)"
    case .InvalidEvent(let message): "the core refused an event: \(message)"
    case .Full: "Notcho is busy. Try again in a moment."
    case .ShutDown: "Notcho's core has stopped. Quit and reopen Notcho."
    case .Developer(let message): "the developer connection couldn't start: \(message)"
    }
}
