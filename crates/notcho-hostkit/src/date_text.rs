//! What a `DateText` shows and when it must be drawn again (spec §10.5): `NotchoHostKit`'s
//! `TextFormatter.string(_:now:)` and `DateText.untilNextTick`. Times are epoch seconds.

use notcho_protocol::component::{DateStyle, DateTextProps, RelativeUnit, TextFormat};

/// The words and digits of the user's locale and time zone, read again at each draw so a change
/// shows: the OS's formatters on each host (spec §10.5). `NotchoHostKit`'s `TextFormatter`.
pub trait TextFormatter {
    /// A formatted `Text`'s text.
    fn format(&self, format: &TextFormat) -> String;
    /// The time of day at `at` in the short time style ("12:00 PM").
    fn time(&self, at: f64) -> String;
    /// `value` `unit`s from now, numeric and in full ("in 5 hours", "3 days ago", "in 0 seconds").
    fn relative(&self, value: i64, unit: RelativeUnit) -> String;
}

/// What `text` shows at `now`; nothing when it needs a `date` and has none.
pub fn date_text(text: &DateTextProps, now: f64, formatter: &dyn TextFormatter) -> String {
    if text.style == DateStyle::Clock {
        return formatter.time(now);
    }
    let Some(date) = date(text) else {
        return String::new();
    };
    match text.style {
        DateStyle::Clock | DateStyle::Time => formatter.time(date),
        // A countdown rounds up, so it shows 0:00 only once it has ended.
        DateStyle::Timer if text.counts_down => timer((date - now).ceil()),
        DateStyle::Timer => timer((now - date).floor()),
        DateStyle::Relative => {
            let distance = date - now;
            let (unit, seconds) = match distance.abs() {
                d if d < 60.0 => (RelativeUnit::Second, 1.0),
                d if d < 3_600.0 => (RelativeUnit::Minute, 60.0),
                d if d < 86_400.0 => (RelativeUnit::Hour, 3_600.0),
                _ => (RelativeUnit::Day, 86_400.0),
            };
            // Halves away from zero: 90 s ago is "2 minutes ago".
            formatter.relative((distance / seconds).round() as i64, unit)
        }
    }
}

/// How long until `text` must be drawn again: the next wall-clock second boundary, so ticks line
/// up with the system clock, or `None` when what it shows no longer changes with time (a `time`,
/// a node missing its `date`, a countdown that has reached zero). Each tick reads the clock again,
/// so a clock that jumps only moves the next boundary.
pub fn until_next_tick(text: &DateTextProps, now: f64) -> Option<f64> {
    let ticks = match (text.style, date(text)) {
        (DateStyle::Clock, _) => true,
        (DateStyle::Time, _) | (_, None) => false,
        (DateStyle::Timer, Some(date)) if text.counts_down => date > now,
        (DateStyle::Timer | DateStyle::Relative, Some(_)) => true,
    };
    ticks.then(|| 1.0 - (now - now.floor()))
}

fn date(text: &DateTextProps) -> Option<f64> {
    text.date.map(|ms| ms as f64 / 1_000.0)
}

/// `M:SS`, or `H:MM:SS` from an hour, for `seconds` held at 0 or more.
fn timer(seconds: f64) -> String {
    // Saturating: every date the protocol allows is within ±8.64e12 s.
    let total = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (total / 3_600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}
