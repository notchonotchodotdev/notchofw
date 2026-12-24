/// How serious a notice is: the core's `Severity`.
public enum NoticeLevel: Sendable {
    case info, warning, error
}

/// A notice (an install result, error or warning) as the user sees it.
public struct NoticeText: Sendable, Equatable {
    public let level: NoticeLevel
    public let title: String
    /// The plugin it is about, if any.
    public let subtitle: String?
    public let body: String

    public init(level: NoticeLevel, plugin: String?, message: String) {
        self.level = level
        title =
            switch level {
            case .info: String(localized: "Notcho", bundle: .module)
            case .warning: String(localized: "Notcho warning", bundle: .module)
            case .error: String(localized: "Notcho error", bundle: .module)
            }
        subtitle = plugin
        body = message
    }
}
