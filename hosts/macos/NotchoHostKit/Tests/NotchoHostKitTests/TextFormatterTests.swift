import Foundation
import Testing

@testable import NotchoHostKit

private let utc = TimeZone(identifier: "UTC")!
private let english = TextFormatter(locale: Locale(identifier: "en_US"), timeZone: utc)
/// 2026-01-01 12:00:00 UTC.
private let noon = Date(timeIntervalSince1970: 1_767_268_800)

private func number(_ value: Double, _ style: Component.TextFormat.Number.Style = .decimal) -> Component.TextFormat.Number {
    Component.TextFormat.Number(value: value, style: style)
}

private func formatted(_ number: Component.TextFormat.Number, _ formatter: TextFormatter = english) -> String {
    formatter.string(.number(number))
}

@Test func numbersFollowTheLocaleWithAtMostThreeFractionDigits() {
    #expect(formatted(number(1_234_567.891_2)) == "1,234,567.891")
    #expect(formatted(number(3)) == "3")
    #expect(formatted(number(1_234.5), TextFormatter(locale: Locale(identifier: "de_DE"), timeZone: utc)) == "1.234,5")
}

@Test func percentsScaleAndRoundToWholeNumbers() {
    #expect(formatted(number(0.5, .percent)) == "50%")
    #expect(formatted(number(0.123_456, .percent)) == "12%")
}

@Test func currenciesTakeTheirOwnFractionDigits() {
    var euros = number(1_234.5, .currency)
    euros.currency = "EUR"
    #expect(formatted(euros) == "€1,234.50")
    var yen = number(1_234.5, .currency)
    yen.currency = "JPY"
    #expect(formatted(yen) == "¥1,235")
    yen.minimumFractionDigits = 1
    #expect(formatted(yen) == "¥1,234.5")
}

@Test func aCurrencyWithoutACodeFormatsAsADecimal() {
    #expect(formatted(number(1_234.5, .currency)) == "1,234.5")
}

@Test func fractionDigitsBoundTheDefaults() {
    var pi = number(3.141_59)
    pi.maximumFractionDigits = 1
    #expect(formatted(pi) == "3.1")
    var half = number(2.5)
    half.maximumFractionDigits = 0
    #expect(formatted(half) == "3")
    pi.maximumFractionDigits = nil
    pi.minimumFractionDigits = 5
    #expect(formatted(pi) == "3.14159")
    var three = number(3)
    three.minimumFractionDigits = 2
    #expect(formatted(three) == "3.00")
    var percent = number(0.5, .percent)
    percent.minimumFractionDigits = 1
    #expect(formatted(percent) == "50.0%")
}

@Test func compactNotationAbbreviates() {
    var big = number(1_234_567)
    big.notation = .compact
    #expect(formatted(big) == "1.2M")
    big.maximumFractionDigits = 2
    #expect(formatted(big) == "1.23M")
    var euros = number(1_234.5, .currency)
    (euros.currency, euros.notation) = ("EUR", .compact)
    #expect(formatted(euros) == "€1.2K")
    var half = number(0.5, .percent)
    half.notation = .compact
    #expect(formatted(half) == "50%")
}

@Test func datesDefaultToTheMediumDate() {
    let date = Component.TextFormat.Date(value: noon.timeIntervalSince1970 * 1_000)
    #expect(english.string(.date(date)) == "Jan 1, 2026")
}

typealias DateLength = Component.TextFormat.Date.Length

private let dateStyles: [(DateLength?, DateLength?, String)] = [
    (.full, nil, "Thursday, January 1, 2026"),
    (.long, nil, "January 1, 2026"),
    (.short, nil, "1/1/26"),
    (nil, .short, "12:00\u{202F}PM"),
    (nil, .medium, "12:00:00\u{202F}PM"),
    (.short, .short, "1/1/26, 12:00\u{202F}PM"),
]

@Test(arguments: dateStyles)
func datesTakeTheirStyles(dateStyle: DateLength?, timeStyle: DateLength?, text: String) {
    let date = Component.TextFormat.Date(value: noon.timeIntervalSince1970 * 1_000, dateStyle: dateStyle, timeStyle: timeStyle)
    #expect(english.string(.date(date)) == text)
}

@Test func datesFollowTheTimeZone() {
    let tokyo = TextFormatter(locale: Locale(identifier: "en_US"), timeZone: TimeZone(identifier: "Asia/Tokyo")!)
    let date = Component.TextFormat.Date(value: noon.timeIntervalSince1970 * 1_000, timeStyle: .short)
    #expect(tokyo.string(.date(date)) == "9:00\u{202F}PM")
}

private let relativeValues: [(Double, Component.TextFormat.RelativeUnit, String)] = [
    (-3, .day, "3 days ago"),
    (2, .week, "in 2 weeks"),
    (1, .month, "in 1 month"),
    (-1, .year, "1 year ago"),
    (5, .hour, "in 5 hours"),
    (-10, .minute, "10 minutes ago"),
    (30, .second, "in 30 seconds"),
    (0, .second, "in 0 seconds"),
]

@Test(arguments: relativeValues)
func relativeTextIsValueUnitsFromNow(value: Double, unit: Component.TextFormat.RelativeUnit, text: String) {
    #expect(english.string(.relative(value: value, unit: unit)) == text)
}

@Test(arguments: [1e300, -1e300, Double.greatestFiniteMagnitude])
func aRelativeValueTooBigForAnIntDoesNotCrash(value: Double) {
    // A plugin can send any finite number; the host must draw something, not trap.
    #expect(!english.string(.relative(value: value, unit: .day)).isEmpty)
}

@Test(arguments: [true, false])
func aTimerTooFarAwayForAnIntDoesNotCrash(countsDown: Bool) {
    let far = Component.DateText(date: countsDown ? 1e300 : -1e300, style: .timer, countsDown: countsDown)
    #expect(!english.string(far, now: Date(timeIntervalSince1970: 0)).isEmpty)
}

@Test func relativeTextFollowsTheLocale() {
    let arabic = TextFormatter(locale: Locale(identifier: "ar"), timeZone: utc)
    #expect(arabic.string(.relative(value: -3, unit: .day)) == "قبل 3 أيام")
}

// MARK: DateText

private func dateText(_ style: Component.DateText.Style, at offset: TimeInterval? = nil, countsDown: Bool = false) -> Component.DateText {
    Component.DateText(date: offset.map { (noon.timeIntervalSince1970 + $0) * 1_000 }, style: style, countsDown: countsDown)
}

@Test func aClockShowsTheTimeNow() {
    #expect(english.string(dateText(.clock), now: noon) == "12:00\u{202F}PM")
    #expect(english.string(dateText(.clock), now: noon + 3_600) == "1:00\u{202F}PM")
}

@Test func timeShowsTheDatesTimeOfDay() {
    #expect(english.string(dateText(.time, at: 90 * 60), now: noon) == "1:30\u{202F}PM")
}

@Test func theTimeZoneChangingChangesTheTimeShown() {
    let newYork = TextFormatter(locale: Locale(identifier: "en_US"), timeZone: TimeZone(identifier: "America/New_York")!)
    #expect(english.string(dateText(.clock), now: noon) == "12:00\u{202F}PM")
    #expect(newYork.string(dateText(.clock), now: noon) == "7:00\u{202F}AM")
    #expect(newYork.string(dateText(.time, at: 0), now: noon) == "7:00\u{202F}AM")
}

@Test func aDateTextWithoutADateShowsNothing() {
    for style in [Component.DateText.Style.time, .timer, .relative] {
        #expect(english.string(dateText(style), now: noon) == "")
    }
}

@Test func aTimerCountsUpFromItsDate() {
    #expect(english.string(dateText(.timer, at: -65.9), now: noon) == "1:05")
    #expect(english.string(dateText(.timer, at: -3_725), now: noon) == "1:02:05")
    #expect(english.string(dateText(.timer, at: 10), now: noon) == "0:00")
}

@Test func aCountdownRoundsUpAndStopsAtZero() {
    #expect(english.string(dateText(.timer, at: 65.1, countsDown: true), now: noon) == "1:06")
    #expect(english.string(dateText(.timer, at: 0.1, countsDown: true), now: noon) == "0:01")
    #expect(english.string(dateText(.timer, at: 0, countsDown: true), now: noon) == "0:00")
    #expect(english.string(dateText(.timer, at: -30, countsDown: true), now: noon) == "0:00")
}

private let relativeOffsets: [(TimeInterval, String)] = [
    (59, "in 59 seconds"),
    (60, "in 1 minute"),
    (-90, "2 minutes ago"),
    (3_599, "in 60 minutes"),
    (3_600, "in 1 hour"),
    (-86_399, "24 hours ago"),
    (86_400, "in 1 day"),
    (10 * 86_400, "in 10 days"),
    (0, "in 0 seconds"),
]

@Test(arguments: relativeOffsets)
func relativeDateTextPicksItsUnitByDistance(offset: TimeInterval, text: String) {
    #expect(english.string(dateText(.relative, at: offset), now: noon) == text)
}

@Test func ticksLandOnWallClockSecondBoundaries() {
    #expect(dateText(.clock).untilNextTick(at: noon + 0.25) == 0.75)
    #expect(dateText(.clock).untilNextTick(at: noon) == 1)
    #expect(dateText(.relative, at: 10).untilNextTick(at: noon + 0.5) == 0.5)
    #expect(dateText(.timer, at: 0).untilNextTick(at: noon + 0.5) == 0.5)
    // Before 1970 the boundary is still the next whole second.
    #expect(dateText(.clock).untilNextTick(at: Date(timeIntervalSince1970: -1.25)) == 0.25)
}

@Test func aCountdownStopsTickingOnceItReachesZero() {
    let countdown = dateText(.timer, at: 2, countsDown: true)
    #expect(countdown.untilNextTick(at: noon + 1) == 1)
    #expect(countdown.untilNextTick(at: noon + 2) == nil)
    #expect(countdown.untilNextTick(at: noon + 3) == nil)
}

@Test func aCountdownCrossingZeroShowsZeroAtItsLastTick() {
    // A countdown ending between boundaries: each tick reads the clock again, so the last one shows 0:00 and stops.
    let countdown = dateText(.timer, at: 1.5, countsDown: true)
    var now = noon + 0.2
    var shown: [String] = []
    while true {
        shown.append(english.string(countdown, now: now))
        guard let wait = countdown.untilNextTick(at: now) else { break }
        now += wait
    }
    #expect(shown == ["0:02", "0:01", "0:00"])
    #expect(now == noon + 2)
}

@Test func theClockChangingWhileShowingIsReadAtTheNextTick() {
    // Each tick reads the clock again, so a jump back or forward only realigns the next boundary.
    let clock = dateText(.clock)
    #expect(clock.untilNextTick(at: noon - 3_600.5) == 0.5)
    #expect(english.string(clock, now: noon - 3_600.5 + 0.5) == "11:00\u{202F}AM")
    #expect(clock.untilNextTick(at: noon + 7_200.9)?.rounded(toPlaces: 6) == 0.1)
}

@Test func staticDateTextsDontTick() {
    #expect(dateText(.time, at: 0).untilNextTick(at: noon) == nil)
    #expect(dateText(.timer).untilNextTick(at: noon) == nil)
    #expect(dateText(.relative).untilNextTick(at: noon) == nil)
}

extension Double {
    fileprivate func rounded(toPlaces places: Int) -> Double {
        let scale = pow(10, Double(places))
        return (self * scale).rounded() / scale
    }
}

/// Every `DateText` ticks each second: formatters are built once per locale, time zone and style,
/// not per draw (200 rows would build 200 a second).
@Test func formattersAreBuiltOncePerLocaleTimeZoneAndStyle() {
    let again = TextFormatter(locale: Locale(identifier: "en_US"), timeZone: utc)
    #expect(english.dateFormatter(date: nil, time: .short) === again.dateFormatter(date: nil, time: .short))
    #expect(english.dateFormatter(date: nil, time: .short) !== english.dateFormatter(date: .short, time: .short))
    let tokyo = TextFormatter(locale: Locale(identifier: "en_US"), timeZone: TimeZone(identifier: "Asia/Tokyo")!)
    #expect(english.dateFormatter(date: nil, time: .short) !== tokyo.dateFormatter(date: nil, time: .short))
    #expect(english.relativeFormatter === again.relativeFormatter)
    let german = TextFormatter(locale: Locale(identifier: "de_DE"), timeZone: utc)
    #expect(english.relativeFormatter !== german.relativeFormatter)
}
