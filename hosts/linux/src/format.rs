//! The words and digits of the user's locale on Linux (spec §10.5): `TextFormatter` with the
//! locale's decimal and grouping marks for numbers, and the C library's date and time patterns
//! (`%x`, `%X`), which the shell fills in through GLib in the process's locale.

use notcho_hostkit::date_text::TextFormatter;
use notcho_hostkit::host_text::{HostText, Message};
use notcho_protocol::component::{DateLength, Notation, NumberStyle, RelativeUnit, TextFormat};

/// Fills `strftime` patterns for an epoch time in seconds.
pub type Strftime = Box<dyn Fn(f64, &str) -> String>;

pub struct Formatter {
    /// The locale's decimal mark and thousands separator (`nl_langinfo`'s `RADIXCHAR` and
    /// `THOUSEP`; empty for none).
    pub decimal: String,
    pub group: String,
    /// Whether the locale's clock has AM and PM (its `T_FMT` has `%p`, `%r` or `%I`).
    pub twelve_hour: bool,
    pub strftime: Strftime,
    /// The words of a relative time, in the user's language (`LANGUAGE`, else the messages
    /// locale), from the hosts' catalog.
    pub text: HostText,
}

impl Formatter {
    fn short_time(&self) -> &'static str {
        if self.twelve_hour {
            "%-I:%M %p"
        } else {
            "%H:%M"
        }
    }

    /// `value` rounded to at most `max` fraction digits, showing at least `min`, grouped.
    fn number(&self, value: f64, min: usize, max: usize) -> String {
        let max = max.max(min);
        let fixed = format!("{:.max$}", rounded(value.abs(), max));
        let (whole, fraction) = fixed.split_once('.').unwrap_or((&fixed, ""));
        let kept = fraction.trim_end_matches('0');
        let fraction = if kept.len() < min {
            &fraction[..min]
        } else {
            kept
        };
        let digits: Vec<char> = whole.chars().collect();
        let mut grouped = String::new();
        for (i, digit) in digits.iter().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                grouped += &self.group;
            }
            grouped.push(*digit);
        }
        let sign = if value.is_sign_negative() { "-" } else { "" };
        if fraction.is_empty() {
            format!("{sign}{grouped}")
        } else {
            format!("{sign}{grouped}{}{fraction}", self.decimal)
        }
    }
}

impl TextFormatter for Formatter {
    fn format(&self, format: &TextFormat) -> String {
        match format {
            TextFormat::Number {
                value,
                style,
                currency,
                minimum_fraction_digits,
                maximum_fraction_digits,
                notation,
            } => {
                // The fraction digits shown of `value`: at least and at most.
                let digits = |value: f64| {
                    let (min, max) = match style {
                        // Two significant digits under ten, as `Intl`'s compact notation.
                        NumberStyle::Decimal if *notation == Notation::Compact => {
                            (0, usize::from(value.abs() < 10.0))
                        }
                        NumberStyle::Decimal => (0, 3),
                        NumberStyle::Percent => (0, 0),
                        NumberStyle::Currency => (2, 2),
                    };
                    let min = minimum_fraction_digits.map_or(min, usize::from);
                    (
                        min,
                        maximum_fraction_digits.map_or(max, usize::from).max(min),
                    )
                };
                let (value, suffix) = match notation {
                    Notation::Compact => compact(*value, |v| digits(v).1),
                    Notation::Standard => (*value, ""),
                };
                let scaled = if *style == NumberStyle::Percent {
                    value * 100.0
                } else {
                    value
                };
                let (min, max) = digits(value);
                let text = self.number(scaled, min, max);
                match (style, currency) {
                    (NumberStyle::Percent, _) => format!("{text}{suffix}%"),
                    // shortcut: the ISO code, not the locale's symbol and placement.
                    (NumberStyle::Currency, Some(code)) => format!("{code}\u{a0}{text}{suffix}"),
                    _ => format!("{text}{suffix}"),
                }
            }
            TextFormat::Date {
                value,
                date_style,
                time_style,
            } => {
                let date = date_style.or(time_style.is_none().then_some(DateLength::Medium));
                let date = date.map(|style| match style {
                    DateLength::Full => "%A, %x",
                    DateLength::Long | DateLength::Medium | DateLength::Short => "%x",
                });
                let time = time_style.map(|style| match style {
                    DateLength::Short => self.short_time(),
                    DateLength::Medium => "%X",
                    DateLength::Long | DateLength::Full => "%X %Z",
                });
                let pattern: Vec<&str> = date.into_iter().chain(time).collect();
                (self.strftime)(*value as f64 / 1_000.0, &pattern.join(" "))
            }
            TextFormat::Relative { value, unit } => self.relative(value.round() as i64, *unit),
        }
    }

    fn time(&self, at: f64) -> String {
        (self.strftime)(at, self.short_time())
    }

    /// In the hosts' catalog: GLib has no relative-time formatter.
    fn relative(&self, value: i64, unit: RelativeUnit) -> String {
        let past = value < 0;
        let message = match (unit, past) {
            (RelativeUnit::Second, false) => Message::new("relative-in-seconds"),
            (RelativeUnit::Second, true) => Message::new("relative-seconds-ago"),
            (RelativeUnit::Minute, false) => Message::new("relative-in-minutes"),
            (RelativeUnit::Minute, true) => Message::new("relative-minutes-ago"),
            (RelativeUnit::Hour, false) => Message::new("relative-in-hours"),
            (RelativeUnit::Hour, true) => Message::new("relative-hours-ago"),
            (RelativeUnit::Day, false) => Message::new("relative-in-days"),
            (RelativeUnit::Day, true) => Message::new("relative-days-ago"),
            (RelativeUnit::Week, false) => Message::new("relative-in-weeks"),
            (RelativeUnit::Week, true) => Message::new("relative-weeks-ago"),
            (RelativeUnit::Month, false) => Message::new("relative-in-months"),
            (RelativeUnit::Month, true) => Message::new("relative-months-ago"),
            (RelativeUnit::Year, false) => Message::new("relative-in-years"),
            (RelativeUnit::Year, true) => Message::new("relative-years-ago"),
        };
        self.text
            .render(&message.arg("count", value.unsigned_abs()))
    }
}

/// `value` rounded to `digits` fraction digits, halves away from zero, as `Intl` rounds.
fn rounded(value: f64, digits: usize) -> f64 {
    let scale = 10f64.powi(digits as i32);
    (value * scale).round() / scale
}

/// `value` in thousands, millions, billions or trillions, with the suffix, as `Intl`'s compact
/// notation in English writes it: the unit picked after rounding to the `digits` a value in it
/// shows, so 999,999 is 1M, not 1000K.
fn compact(value: f64, digits: impl Fn(f64) -> usize) -> (f64, &'static str) {
    let units = [(1.0, ""), (1e3, "K"), (1e6, "M"), (1e9, "B"), (1e12, "T")];
    let in_unit = |unit: usize| value / units[unit].0;
    let mut unit = units
        .iter()
        .rposition(|(scale, _)| value.abs() >= *scale)
        .unwrap_or(0);
    while unit + 1 < units.len() && rounded(in_unit(unit).abs(), digits(in_unit(unit))) >= 1e3 {
        unit += 1;
    }
    (in_unit(unit), units[unit].1)
}

/// Whether a locale's time pattern (`nl_langinfo(T_FMT)`) shows a 12-hour clock.
pub fn twelve_hour(t_fmt: &str) -> bool {
    ["%p", "%r", "%I", "%l"].iter().any(|p| t_fmt.contains(p))
}
