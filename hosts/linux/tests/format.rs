//! The words and digits of the user's locale on Linux (spec §10.5): numbers with the locale's
//! separators, dates and times through the C library's patterns, which GLib fills in.

use notcho_hostkit::date_text::TextFormatter;
use notcho_linux::format::Formatter;
use notcho_protocol::component::{RelativeUnit, TextFormat};

/// A formatter with `decimal` and `group` marks whose clock writes the pattern and the time.
fn formatter(decimal: &str, group: &str, twelve_hour: bool) -> Formatter {
    Formatter {
        decimal: decimal.into(),
        group: group.into(),
        twelve_hour,
        strftime: Box::new(|at, pattern| format!("{pattern}@{at}")),
    }
}

fn english() -> Formatter {
    formatter(".", ",", true)
}

fn number(json: &str) -> TextFormat {
    serde_json::from_str(&format!(r#"{{"number":{json}}}"#)).unwrap()
}

#[test]
fn a_decimal_has_up_to_three_fraction_digits_and_grouped_thousands() {
    let f = english();
    assert_eq!(
        f.format(&number(r#"{"value":1234567.891}"#)),
        "1,234,567.891"
    );
    assert_eq!(f.format(&number(r#"{"value":0.12349}"#)), "0.123");
    assert_eq!(f.format(&number(r#"{"value":-1234.5}"#)), "-1,234.5");
    assert_eq!(f.format(&number(r#"{"value":999}"#)), "999");
    assert_eq!(f.format(&number(r#"{"value":-0.0001}"#)), "-0");
    let german = formatter(",", ".", false);
    assert_eq!(german.format(&number(r#"{"value":1234.5}"#)), "1.234,5");
    let ungrouped = formatter(".", "", false);
    assert_eq!(ungrouped.format(&number(r#"{"value":12345}"#)), "12345");
}

#[test]
fn fraction_digits_hold_between_their_minimum_and_maximum() {
    let f = english();
    assert_eq!(
        f.format(&number(r#"{"value":2,"minimumFractionDigits":2}"#)),
        "2.00"
    );
    assert_eq!(
        f.format(&number(r#"{"value":2.345,"maximumFractionDigits":1}"#)),
        "2.3"
    );
    assert_eq!(
        f.format(&number(r#"{"value":2.5,"maximumFractionDigits":0}"#)),
        "3"
    );
    assert_eq!(
        f.format(&number(
            r#"{"value":2.5,"minimumFractionDigits":2,"maximumFractionDigits":3}"#
        )),
        "2.50"
    );
    // A minimum above the default maximum raises it.
    assert_eq!(
        f.format(&number(r#"{"value":1.23456,"minimumFractionDigits":5}"#)),
        "1.23456"
    );
}

#[test]
fn a_percent_is_a_hundredfold_with_no_fraction_by_default() {
    let f = english();
    assert_eq!(
        f.format(&number(r#"{"value":0.256,"style":"percent"}"#)),
        "26%"
    );
    assert_eq!(
        f.format(&number(
            r#"{"value":0.2567,"style":"percent","maximumFractionDigits":1}"#
        )),
        "25.7%"
    );
}

#[test]
fn a_currency_has_two_fraction_digits_after_its_code() {
    let f = english();
    assert_eq!(
        f.format(&number(
            r#"{"value":1234.5,"style":"currency","currency":"EUR"}"#
        )),
        "EUR\u{a0}1,234.50"
    );
}

#[test]
fn compact_notation_counts_in_thousands_millions_billions_and_trillions() {
    let f = english();
    let compact = |v: &str| f.format(&number(&format!(r#"{{"value":{v},"notation":"compact"}}"#)));
    assert_eq!(compact("999"), "999");
    assert_eq!(compact("1234"), "1.2K");
    assert_eq!(compact("12345"), "12K");
    assert_eq!(compact("1500000"), "1.5M");
    assert_eq!(compact("-2000000000"), "-2B");
    assert_eq!(compact("3e15"), "3,000T");
    assert_eq!(compact("1.25"), "1.3");
    assert_eq!(
        f.format(&number(
            r#"{"value":1234,"notation":"compact","maximumFractionDigits":2}"#
        )),
        "1.23K"
    );
}

/// The unit is picked after rounding, as `Intl` picks it: a number that rounds up to a thousand
/// of one unit is one of the next.
#[test]
fn compact_notation_picks_the_unit_after_rounding() {
    let f = english();
    let compact = |v: &str| f.format(&number(&format!(r#"{{"value":{v},"notation":"compact"}}"#)));
    assert_eq!(compact("999.4"), "999");
    assert_eq!(compact("999.5"), "1K");
    assert_eq!(compact("-999.5"), "-1K");
    assert_eq!(compact("999499"), "999K");
    assert_eq!(compact("999500"), "1M");
    assert_eq!(compact("999999"), "1M");
    assert_eq!(compact("999499999"), "999M");
    assert_eq!(compact("999999999"), "1B");
    assert_eq!(compact("999999999999"), "1T");
    assert_eq!(
        compact("999999999999999"),
        "1,000T",
        "no unit after trillions"
    );
    let digits = |v: &str| {
        f.format(&number(&format!(
            r#"{{"value":{v},"notation":"compact","maximumFractionDigits":2}}"#
        )))
    };
    assert_eq!(digits("999990"), "999.99K");
    assert_eq!(digits("999995"), "1M");
    assert_eq!(
        f.format(&number(
            r#"{"value":999600,"notation":"compact","minimumFractionDigits":1}"#
        )),
        "999.6K",
        "rounded to the digits the minimum asks"
    );
}

#[test]
fn times_take_the_locales_clock() {
    assert_eq!(english().time(60.0), "%-I:%M %p@60");
    assert_eq!(formatter(",", ".", false).time(60.0), "%H:%M@60");
}

#[test]
fn a_date_takes_its_styles_patterns() {
    let f = english();
    let date = |json: &str| {
        f.format(&serde_json::from_str(&format!(r#"{{"date":{{"value":2000{json}}}}}"#)).unwrap())
    };
    assert_eq!(date(""), "%x@2");
    assert_eq!(date(r#","dateStyle":"full""#), "%A, %x@2");
    assert_eq!(date(r#","dateStyle":"long""#), "%x@2");
    assert_eq!(
        date(r#","dateStyle":"short","timeStyle":"short""#),
        "%x %-I:%M %p@2"
    );
    assert_eq!(date(r#","timeStyle":"medium""#), "%X@2");
    assert_eq!(date(r#","timeStyle":"full""#), "%X %Z@2");
    assert_eq!(date(r#","timeStyle":"long""#), "%X %Z@2");
}

#[test]
fn relative_time_is_said_in_full() {
    let f = english();
    assert_eq!(f.relative(5, RelativeUnit::Hour), "in 5 hours");
    assert_eq!(f.relative(1, RelativeUnit::Minute), "in 1 minute");
    assert_eq!(f.relative(-3, RelativeUnit::Day), "3 days ago");
    assert_eq!(f.relative(-1, RelativeUnit::Week), "1 week ago");
    assert_eq!(f.relative(0, RelativeUnit::Second), "in 0 seconds");
    assert_eq!(f.relative(2, RelativeUnit::Month), "in 2 months");
    assert_eq!(f.relative(-2, RelativeUnit::Year), "2 years ago");
    let relative = serde_json::from_str(r#"{"relative":{"value":-1.4,"unit":"day"}}"#).unwrap();
    assert_eq!(f.format(&relative), "1 day ago");
}

#[test]
fn a_locale_whose_time_pattern_has_am_and_pm_keeps_a_twelve_hour_clock() {
    use notcho_linux::format::twelve_hour;
    assert!(twelve_hour("%r"));
    assert!(twelve_hour("%I:%M:%S %p"));
    assert!(twelve_hour("%l:%M"));
    assert!(twelve_hour("%p %I"));
    assert!(!twelve_hour("%T"));
    assert!(!twelve_hour("%H:%M:%S"));
}
