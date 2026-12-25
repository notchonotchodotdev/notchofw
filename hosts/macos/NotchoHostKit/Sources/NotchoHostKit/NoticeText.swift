/// How serious a notice is: the core's `Severity`, least serious first.
public enum NoticeLevel: Sendable, Comparable {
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
            case .info: String(localized: "notcho", bundle: .module)
            case .warning: String(localized: "notcho warning", bundle: .module)
            case .error: String(localized: "notcho error", bundle: .module)
            }
        subtitle = plugin
        body = message
    }

    /// The notices shown together, in one alert: one is itself; more are titled by the most serious,
    /// each on a line after its plugin, the first ten and a count of the rest, which the log has.
    public init(batch notices: [NoticeText]) {
        guard notices.count > 1 else {
            self = notices[0]
            return
        }
        let lines = notices.prefix(10).map { notice in notice.subtitle.map { "\($0): \(notice.body)" } ?? notice.body }
        let more = notices.count - lines.count
        self.init(
            level: notices.map(\.level).max()!, plugin: nil,
            message: (lines + (more > 0 ? [String(localized: "And \(more) more, in notcho's log.", bundle: .module)] : []))
                .joined(separator: "\n"))
    }
}
