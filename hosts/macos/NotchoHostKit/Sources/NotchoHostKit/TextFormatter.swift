import Foundation

/// Formats `Text.format` and `DateText` in a locale and time zone (spec §10.5), as the simulator's
/// `Intl` does: the app passes the system's, read again at each draw so a change shows.
public struct TextFormatter: Sendable {
    public let locale: Locale
    public let timeZone: TimeZone

    public init(locale: Locale, timeZone: TimeZone) {
        (self.locale, self.timeZone) = (locale, timeZone)
    }

    /// A formatted `Text`'s text.
    public func string(_ format: Component.TextFormat) -> String {
        switch format {
        case .number(let number): string(number)
        case .date(let date):
            dateFormatter(
                date: date.dateStyle ?? (date.timeStyle == nil ? .medium : nil), time: date.timeStyle
            ).string(from: Date(epochMilliseconds: date.value))
        case .relative(let value, let unit):
            relativeFormatter.localizedString(from: unit.components(value))
        }
    }

    /// What a `DateText` shows at `now`; nothing when it needs a `date` and has none.
    public func string(_ text: Component.DateText, now: Date) -> String {
        if text.style == .clock { return dateFormatter(date: nil, time: .short).string(from: now) }
        guard let date = text.date.map(Date.init(epochMilliseconds:)) else { return "" }
        switch text.style {
        case .clock, .time: return dateFormatter(date: nil, time: .short).string(from: date)
        case .timer:
            // A countdown rounds up, so it shows 0:00 only once it has ended.
            let elapsed = text.countsDown ? (date.timeIntervalSince(now)).rounded(.up) : now.timeIntervalSince(date).rounded(.down)
            // Held inside Int: a plugin's date can be any finite number of milliseconds.
            return Self.timer(Int(min(max(0, elapsed), 1e15)))
        case .relative:
            let distance = date.timeIntervalSince(now)
            let unit = Component.TextFormat.RelativeUnit(distance: abs(distance))
            return relativeFormatter.localizedString(from: unit.components((distance / unit.seconds).rounded()))
        }
    }

    private func string(_ number: Component.TextFormat.Number) -> String {
        let defaults = defaultFractionDigits(number)
        let minimum = number.minimumFractionDigits ?? min(defaults.lowerBound, number.maximumFractionDigits ?? .max)
        let digits = minimum...max(minimum, number.maximumFractionDigits ?? defaults.upperBound)
        // Compact notation rounds on its own unless digits are given, as `Intl` does.
        let precision: NumberFormatStyleConfiguration.Precision? =
            number.notation == .compact && number.minimumFractionDigits == nil && number.maximumFractionDigits == nil
            ? nil : .fractionLength(digits)
        let compact = number.notation == .compact
        // Halves round away from zero, as `Intl` does, not to even.
        let halves = FloatingPointRoundingRule.toNearestOrAwayFromZero
        switch (number.style, number.currency) {
        case (.percent, _):
            var style = FloatingPointFormatStyle<Double>.Percent(locale: locale).rounded(rule: halves)
            if compact { style = style.notation(.compactName) }
            return number.value.formatted(precision.map(style.precision) ?? style)
        case (.currency, let code?):
            var style = FloatingPointFormatStyle<Double>.Currency(code: code, locale: locale).rounded(rule: halves)
            // shortcut: macOS 14 has no compact currencies, so they show in full there; drop with macOS 14.
            if compact, #available(macOS 15, *) { style = style.notation(.compactName) }
            return number.value.formatted(precision.map(style.precision) ?? style)
        case (.decimal, _), (.currency, nil):
            var style = FloatingPointFormatStyle<Double>(locale: locale).rounded(rule: halves)
            if compact { style = style.notation(.compactName) }
            return number.value.formatted(precision.map(style.precision) ?? style)
        }
    }

    /// `Intl`'s fraction digits when none are given: 0–3, a percent's none, a currency's own.
    private func defaultFractionDigits(_ number: Component.TextFormat.Number) -> ClosedRange<Int> {
        switch (number.style, number.currency) {
        case (.percent, _): return 0...0
        case (.currency, let code?):
            let formatter = NumberFormatter()
            (formatter.numberStyle, formatter.currencyCode) = (.currency, code)
            return formatter.minimumFractionDigits...formatter.maximumFractionDigits
        case (.decimal, _), (.currency, nil): return number.notation == .compact ? 0...0 : 0...3
        }
    }

    func dateFormatter(date: Component.TextFormat.Date.Length?, time: Component.TextFormat.Date.Length?) -> DateFormatter {
        let (dateStyle, timeStyle) = (date?.style ?? .none, time?.style ?? .none)
        let key = "\(locale.identifier)|\(timeZone.identifier)|\(dateStyle.rawValue)|\(timeStyle.rawValue)"
        return Self.dateFormatters.formatter(key) {
            let formatter = DateFormatter()
            (formatter.locale, formatter.timeZone) = (locale, timeZone)
            (formatter.dateStyle, formatter.timeStyle) = (dateStyle, timeStyle)
            return formatter
        }
    }

    var relativeFormatter: RelativeDateTimeFormatter {
        Self.relativeFormatters.formatter(locale.identifier) {
            let formatter = RelativeDateTimeFormatter()
            (formatter.locale, formatter.dateTimeStyle, formatter.unitsStyle) = (locale, .numeric, .full)
            return formatter
        }
    }

    private static let dateFormatters = Formatters<DateFormatter>()
    private static let relativeFormatters = Formatters<RelativeDateTimeFormatter>()

    /// `M:SS`, or `H:MM:SS` from an hour.
    private static func timer(_ total: Int) -> String {
        let (hours, minutes, seconds) = (total / 3_600, total / 60 % 60, total % 60)
        let pad = { (n: Int) in n < 10 ? "0\(n)" : "\(n)" }
        return hours > 0 ? "\(hours):\(pad(minutes)):\(pad(seconds))" : "\(minutes):\(pad(seconds))"
    }
}

/// Formatters built once per key and kept for the app's lifetime: there are a few locales, time
/// zones and styles. Formatting with them is thread-safe; the lock guards building them.
private final class Formatters<Formatter: AnyObject>: @unchecked Sendable {
    private let lock = NSLock()
    private var built: [String: Formatter] = [:]

    func formatter(_ key: String, build: () -> Formatter) -> Formatter {
        lock.withLock {
            if let formatter = built[key] { return formatter }
            let formatter = build()
            built[key] = formatter
            return formatter
        }
    }
}

extension Component.DateText {
    /// How long until this `DateText` must be drawn again: the next wall-clock second boundary, so
    /// ticks line up with the system clock, or `nil` when what it shows no longer changes with time
    /// (a `time`, a node missing its `date`, a countdown that has reached zero). Each tick reads the
    /// clock again, so a clock that jumps only moves the next boundary.
    public func untilNextTick(at now: Date) -> TimeInterval? {
        if style == .time || (style != .clock && date == nil) { return nil }
        if style == .timer, countsDown, let date, Date(epochMilliseconds: date) <= now { return nil }
        let seconds = now.timeIntervalSince1970
        return 1 - (seconds - seconds.rounded(.down))
    }
}

extension Component.TextFormat.Date.Length {
    fileprivate var style: DateFormatter.Style {
        switch self {
        case .full: .full
        case .long: .long
        case .medium: .medium
        case .short: .short
        }
    }
}

extension Component.TextFormat.RelativeUnit {
    /// The largest of second, minute, hour and day under `distance` seconds, as the simulator picks.
    fileprivate init(distance: TimeInterval) {
        self = distance < 60 ? .second : distance < 3_600 ? .minute : distance < 86_400 ? .hour : .day
    }

    fileprivate var seconds: TimeInterval {
        switch self {
        case .second: 1
        case .minute: 60
        case .hour: 3_600
        default: 86_400
        }
    }

    /// shortcut: a fractional `value` is rounded to whole units (`Intl` shows "in 1.5 days"); format
    /// the number ourselves if a plugin needs fractions.
    fileprivate func components(_ value: Double) -> DateComponents {
        // Held well inside Int: a plugin may send any finite number, and Int(_:) traps outside it.
        let whole = Int(min(max(value.rounded(), -1e15), 1e15))
        return switch self {
        case .second: DateComponents(second: whole)
        case .minute: DateComponents(minute: whole)
        case .hour: DateComponents(hour: whole)
        case .day: DateComponents(day: whole)
        case .week: DateComponents(weekOfMonth: whole)
        case .month: DateComponents(month: whole)
        case .year: DateComponents(year: whole)
        }
    }
}

extension Date {
    init(epochMilliseconds: Double) {
        self.init(timeIntervalSince1970: epochMilliseconds / 1_000)
    }
}
