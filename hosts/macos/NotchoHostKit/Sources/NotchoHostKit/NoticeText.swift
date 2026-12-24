/// How serious a notice is: the core's `Severity`.
public enum NoticeLevel: Sendable {
    case info, warning, error
}

/// A notice (an install result, error or warning) as the user sees it.
public struct NoticeText: Sendable, Equatable {
    public let title: String
    /// The plugin it is about, if any.
    public let subtitle: String?
    public let body: String

    public init(title: String, subtitle: String?, body: String) {
        self.title = title
        self.subtitle = subtitle
        self.body = body
    }

    public init(level: NoticeLevel, plugin: String?, message: String) {
        let title =
            switch level {
            case .info: "Notcho"
            case .warning: "Notcho warning"
            case .error: "Notcho error"
            }
        self.init(title: title, subtitle: plugin, body: message)
    }
}
