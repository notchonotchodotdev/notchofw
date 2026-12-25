//! What a `DateText` shows and when it ticks (spec §10.5): `NotchoHostKit`'s `TextFormatterTests`
//! for `DateText`. The locale's own words and digits ("12:00 PM", "in 5 hours") are the native
//! formatter's, so the fake shows which time and which relative value it was asked for.

use notcho_hostkit::date_text::{TextFormatter, date_text, until_next_tick};
use notcho_protocol::component::{DateTextProps, RelativeUnit, TextFormat};

/// Names what it was asked to format.
struct Fake;

impl TextFormatter for Fake {
    fn format(&self, format: &TextFormat) -> String {
        format!("{format:?}")
    }

    fn time(&self, at: f64) -> String {
        format!("time {at}")
    }

    fn relative(&self, value: i64, unit: RelativeUnit) -> String {
        format!("{value} {unit:?}")
    }
}

/// 2026-01-01 12:00:00 UTC, in seconds.
const NOON: f64 = 1_767_268_800.0;

/// A `DateText` of `style` whose date is `offset` seconds from noon, if any.
fn text(style: &str, offset: Option<f64>, counts_down: bool) -> DateTextProps {
    let date = offset.map_or(String::new(), |o| {
        format!(r#","date":{}"#, ((NOON + o) * 1000.0).round())
    });
    serde_json::from_str(&format!(
        r#"{{"style":"{style}","countsDown":{counts_down}{date}}}"#
    ))
    .unwrap()
}

fn shown(style: &str, offset: Option<f64>, counts_down: bool, now: f64) -> String {
    date_text(&text(style, offset, counts_down), now, &Fake)
}

#[test]
fn a_clock_shows_the_time_now() {
    assert_eq!(shown("clock", None, false, NOON), format!("time {NOON}"));
    assert_eq!(
        shown("clock", Some(-500.0), false, NOON + 3_600.0),
        format!("time {}", NOON + 3_600.0),
        "a clock ignores its date"
    );
}

#[test]
fn time_shows_the_dates_time_of_day() {
    assert_eq!(
        shown("time", Some(5_400.0), false, NOON),
        format!("time {}", NOON + 5_400.0)
    );
}

#[test]
fn a_date_text_without_a_date_shows_nothing() {
    for style in ["time", "timer", "relative"] {
        assert_eq!(shown(style, None, false, NOON), "", "{style}");
    }
}

#[test]
fn a_timer_counts_up_from_its_date() {
    assert_eq!(shown("timer", Some(-65.9), false, NOON), "1:05");
    assert_eq!(shown("timer", Some(-3_725.0), false, NOON), "1:02:05");
    assert_eq!(shown("timer", Some(-36_000.0), false, NOON), "10:00:00");
    assert_eq!(shown("timer", Some(-600.0), false, NOON), "10:00");
    assert_eq!(
        shown("timer", Some(10.0), false, NOON),
        "0:00",
        "not started"
    );
}

#[test]
fn a_countdown_rounds_up_and_stops_at_zero() {
    assert_eq!(shown("timer", Some(65.1), true, NOON), "1:06");
    assert_eq!(shown("timer", Some(0.1), true, NOON), "0:01");
    assert_eq!(shown("timer", Some(0.0), true, NOON), "0:00");
    assert_eq!(shown("timer", Some(-30.0), true, NOON), "0:00");
}

/// A plugin's date can be any within ±8.64e15 ms; the host draws something, never traps.
#[test]
fn a_timer_at_the_widest_date_shows_its_hours() {
    let far = |date: i64, counts_down: bool| -> DateTextProps {
        serde_json::from_str(&format!(
            r#"{{"style":"timer","date":{date},"countsDown":{counts_down}}}"#
        ))
        .unwrap()
    };
    assert_eq!(
        date_text(&far(8_640_000_000_000_000, true), 0.0, &Fake),
        "2400000000:00:00"
    );
    assert_eq!(
        date_text(&far(-8_640_000_000_000_000, false), 0.0, &Fake),
        "2400000000:00:00"
    );
}

/// The largest of second, minute, hour and day under the distance, rounded half away from zero,
/// as `NotchoHostKit` picks; "in 59 seconds", "2 minutes ago".
#[test]
fn relative_date_text_picks_its_unit_by_distance() {
    for (offset, value, unit) in [
        (59.0, 59, RelativeUnit::Second),
        (60.0, 1, RelativeUnit::Minute),
        (-90.0, -2, RelativeUnit::Minute),
        (3_599.0, 60, RelativeUnit::Minute),
        (3_600.0, 1, RelativeUnit::Hour),
        (-86_399.0, -24, RelativeUnit::Hour),
        (86_400.0, 1, RelativeUnit::Day),
        (10.0 * 86_400.0, 10, RelativeUnit::Day),
        (0.0, 0, RelativeUnit::Second),
    ] {
        assert_eq!(
            shown("relative", Some(offset), false, NOON),
            format!("{value} {unit:?}"),
            "{offset}"
        );
    }
}

fn tick(style: &str, offset: Option<f64>, counts_down: bool, now: f64) -> Option<f64> {
    until_next_tick(&text(style, offset, counts_down), now)
}

#[test]
fn ticks_land_on_wall_clock_second_boundaries() {
    assert_eq!(tick("clock", None, false, NOON + 0.25), Some(0.75));
    assert_eq!(tick("clock", None, false, NOON), Some(1.0));
    assert_eq!(tick("relative", Some(10.0), false, NOON + 0.5), Some(0.5));
    assert_eq!(tick("timer", Some(0.0), false, NOON + 0.5), Some(0.5));
    assert_eq!(
        tick("timer", Some(5.0), true, NOON + 0.5),
        Some(0.5),
        "a countdown ticks until it ends"
    );
    // Before 1970 the boundary is still the next whole second.
    assert_eq!(tick("clock", None, false, -1.25), Some(0.25));
}

#[test]
fn a_countdown_stops_ticking_once_it_reaches_zero() {
    assert_eq!(tick("timer", Some(2.0), true, NOON + 1.0), Some(1.0));
    assert_eq!(tick("timer", Some(2.0), true, NOON + 2.0), None);
    assert_eq!(tick("timer", Some(2.0), true, NOON + 3.0), None);
}

/// A countdown ending between boundaries: each tick reads the clock again, so the last one shows
/// 0:00 and stops.
#[test]
fn a_countdown_crossing_zero_shows_zero_at_its_last_tick() {
    let countdown = text("timer", Some(1.5), true);
    let mut now = NOON + 0.2;
    let mut seen = Vec::new();
    loop {
        seen.push(date_text(&countdown, now, &Fake));
        let Some(wait) = until_next_tick(&countdown, now) else {
            break;
        };
        now += wait;
    }
    assert_eq!(seen, ["0:02", "0:01", "0:00"]);
    assert_eq!(now, NOON + 2.0);
}

/// Each tick reads the clock again, so a jump back or forward only realigns the next boundary.
#[test]
fn the_clock_changing_while_showing_is_read_at_the_next_tick() {
    assert_eq!(tick("clock", None, false, NOON - 3_600.5), Some(0.5));
    let wait = tick("clock", None, false, NOON + 7_200.9).unwrap();
    assert!((wait - 0.1).abs() < 1e-6, "{wait}");
}

#[test]
fn static_date_texts_dont_tick() {
    assert_eq!(tick("time", Some(0.0), false, NOON), None);
    assert_eq!(tick("timer", None, false, NOON), None);
    assert_eq!(tick("relative", None, false, NOON), None);
    assert_eq!(
        tick("timer", Some(-5.0), false, NOON),
        Some(1.0),
        "a timer counting up ticks on"
    );
}
