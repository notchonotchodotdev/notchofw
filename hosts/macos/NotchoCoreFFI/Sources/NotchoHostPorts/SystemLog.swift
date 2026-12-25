import NotchoCoreFFI
import NotchoHostKit
import os

/// The core's and plugins' logs, and the notices the user is told, in the system log under the
/// app's subsystem (the core's in the `core` category, notices without a plugin in `notices`, the
/// rest in their plugin id's), and in the rotating log file from `info` up (spec §14.1).
public final class SystemLog: LogPort, Sendable {
    private let file: LogFile?

    public init(file: LogFile? = nil) {
        self.file = file
    }

    public func log(level: LogLevel, plugin: String?, message: String) {
        // Public: these lines are what Reveal Logs shows developers (spec §15.6).
        Logger(subsystem: "dev.notchonotcho.notcho", category: plugin ?? "core").log(
            level: Self.type(of: level), "\(message, privacy: .public)")
        file?.log(level: level, plugin: plugin, message: message)
    }

    public func notice(_ notice: NoticeText) {
        Logger(subsystem: "dev.notchonotcho.notcho", category: notice.subtitle ?? "notices").log(
            level: notice.level.logType, "\(notice.title, privacy: .public): \(notice.body, privacy: .public)")
        file?.notice(level: Self.level(of: notice.level), plugin: notice.subtitle, message: notice.body)
    }

    /// Writes the log file's summaries still waiting; the app calls it as it quits, since it keeps
    /// this log, and so the file, to the end.
    public func flush() {
        file?.flush()
    }

    static func type(of level: LogLevel) -> OSLogType {
        switch level {
        case .debug: .debug
        case .info: .info
        case .warn: .default
        case .error: .error
        }
    }

    static func level(of notice: NoticeLevel) -> LogLevel {
        switch notice {
        case .info: .info
        case .warning: .warn
        case .error: .error
        }
    }
}
