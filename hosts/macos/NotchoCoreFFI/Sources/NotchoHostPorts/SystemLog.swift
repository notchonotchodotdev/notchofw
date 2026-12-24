import NotchoCoreFFI
import os

/// The core's and plugins' logs, in the system log under the app's subsystem: the core's in the
/// `core` category, each plugin's in its id's.
public final class SystemLog: LogPort, Sendable {
    public init() {}

    public func log(level: LogLevel, plugin: String?, message: String) {
        // Public: these lines are what Reveal Logs shows developers (spec §15.6).
        Logger(subsystem: "dev.notchonotcho.notcho", category: plugin ?? "core").log(
            level: Self.type(of: level), "\(message, privacy: .public)")
    }

    static func type(of level: LogLevel) -> OSLogType {
        switch level {
        case .debug: .debug
        case .info: .info
        case .warn: .default
        case .error: .error
        }
    }
}
