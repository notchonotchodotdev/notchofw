//! The words and digits of the user's locale on Linux (spec §10.5): `TextFormatter` with the
//! locale's decimal and grouping marks for numbers, and the C library's date and time patterns
//! (`%x`, `%X`), which the shell fills in through GLib in the process's locale.

use notcho_hostkit::date_text::TextFormatter;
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
        // Halves away from zero, as `Intl` rounds.
        let scale = 10f64.powi(max as i32);
        let fixed = format!("{:.max$}", (value.abs() * scale).round() / scale);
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
                let (min, max) = (
                    minimum_fraction_digits.map(usize::from),
                    maximum_fraction_digits.map(usize::from),
                );
                let (value, suffix) = match notation {
                    Notation::Compact => compact(*value),
                    Notation::Standard => (*value, ""),
                };
                let (scaled, default_min, default_max) = match style {
                    // Two significant digits under ten, as `Intl`'s compact notation.
                    NumberStyle::Decimal if *notation == Notation::Compact => {
                        (value, 0, usize::from(value.abs() < 10.0))
                    }
                    NumberStyle::Decimal => (value, 0, 3),
                    NumberStyle::Percent => (value * 100.0, 0, 0),
                    NumberStyle::Currency => (value, 2, 2),
                };
                let text = self.number(
                    scaled,
                    min.unwrap_or(default_min),
                    max.unwrap_or(default_max),
                );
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

    // shortcut: English; GLib has no relative-time formatter, so localize with the app's strings.
    fn relative(&self, value: i64, unit: RelativeUnit) -> String {
        let unit = match unit {
            RelativeUnit::Second => "second",
            RelativeUnit::Minute => "minute",
            RelativeUnit::Hour => "hour",
            RelativeUnit::Day => "day",
            RelativeUnit::Week => "week",
            RelativeUnit::Month => "month",
            RelativeUnit::Year => "year",
        };
        let count = value.unsigned_abs();
        let plural = if count == 1 { "" } else { "s" };
        if value < 0 {
            format!("{count} {unit}{plural} ago")
        } else {
            format!("in {count} {unit}{plural}")
        }
    }
}

/// `value` in thousands, millions, billions or trillions, with the suffix, as `Intl`'s compact
/// notation in English writes it.
fn compact(value: f64) -> (f64, &'static str) {
    [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "K")]
        .into_iter()
        .find(|(scale, _)| value.abs() >= *scale)
        .map_or((value, ""), |(scale, suffix)| (value / scale, suffix))
}

/// Whether a locale's time pattern (`nl_langinfo(T_FMT)`) shows a 12-hour clock.
pub fn twelve_hour(t_fmt: &str) -> bool {
    ["%p", "%r", "%I", "%l"].iter().any(|p| t_fmt.contains(p))
}
