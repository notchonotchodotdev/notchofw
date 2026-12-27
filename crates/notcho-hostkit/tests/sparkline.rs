//! A `Sparkline`'s geometry in a 1 × 1 box and what assistive technology reads of it (spec §10.5,
//! §19): `NotchoHostKit`'s `SparklineTests`.

use notcho_hostkit::date_text::TextFormatter;
use notcho_hostkit::geometry::{Point, Rect};
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::render::RenderNode;
use notcho_hostkit::sparkline::{area, bars, levels, points, summary};
use notcho_protocol::component::{RelativeUnit, SparklineProps, TextFormat};
use notcho_protocol::tree::{Mode, Slot, validate};

/// Names the number it was asked to format, as the locale would write it.
struct Fake;

impl TextFormatter for Fake {
    fn format(&self, format: &TextFormat) -> String {
        match format {
            TextFormat::Number { value, .. } => format!("<{value}>"),
            other => format!("{other:?}"),
        }
    }

    fn time(&self, at: f64) -> String {
        format!("time {at}")
    }

    fn relative(&self, value: i64, unit: RelativeUnit) -> String {
        format!("{value} {unit:?}")
    }
}

/// `text` isolated, as the catalog inserts an argument.
const ISOLATED: fn(&str) -> String = |text| format!("\u{2068}{text}\u{2069}");

fn props(json: &str) -> SparklineProps {
    serde_json::from_str(json).unwrap()
}

fn node(json: &str) -> RenderNode {
    RenderNode::new(
        &validate(Slot::Expanded, json, Mode::Production)
            .unwrap()
            .root
            .unwrap(),
    )
}

#[test]
fn levels_run_from_the_lowest_to_the_highest_value() {
    assert_eq!(levels(&props(r#"{"values":[2,4,6]}"#)), [0.0, 0.5, 1.0]);
}

#[test]
fn a_given_range_places_and_holds_the_levels() {
    assert_eq!(
        levels(&props(r#"{"values":[-5,5,10,20],"min":0,"max":10}"#)),
        [0.0, 0.5, 1.0, 1.0]
    );
    assert_eq!(
        levels(&props(r#"{"values":[5,1],"min":0}"#)),
        [1.0, 0.2],
        "max is the highest"
    );
    assert_eq!(
        levels(&props(r#"{"values":[5,15],"max":10}"#)),
        [0.0, 1.0],
        "min is the lowest"
    );
}

#[test]
fn values_without_a_range_sit_at_the_middle() {
    assert_eq!(levels(&props(r#"{"values":[3,3]}"#)), [0.5, 0.5]);
    assert_eq!(levels(&props(r#"{"values":[7]}"#)), [0.5]);
    assert_eq!(levels(&props(r#"{"values":[]}"#)), Vec::<f64>::new());
}

#[test]
fn a_line_runs_from_the_left_edge_to_the_right_y_down() {
    assert_eq!(
        points(&props(r#"{"values":[0,10,5]}"#)),
        [
            Point::new(0.0, 1.0),
            Point::new(0.5, 0.0),
            Point::new(1.0, 0.5)
        ]
    );
}

#[test]
fn one_value_draws_a_flat_line_across_and_none_draws_nothing() {
    assert_eq!(
        points(&props(r#"{"values":[4]}"#)),
        [Point::new(0.0, 0.5), Point::new(1.0, 0.5)]
    );
    assert!(points(&props(r#"{"values":[]}"#)).is_empty());
}

#[test]
fn bars_draw_no_line_and_a_line_no_bars() {
    assert!(points(&props(r#"{"values":[1,2],"kind":"bar"}"#)).is_empty());
    assert!(bars(&props(r#"{"values":[1,2]}"#)).is_empty());
}

#[test]
fn a_filled_line_closes_its_area_along_the_bottom() {
    assert_eq!(
        area(&props(r#"{"values":[0,10],"fill":true}"#)),
        [
            Point::new(0.0, 1.0),
            Point::new(0.0, 1.0),
            Point::new(1.0, 0.0),
            Point::new(1.0, 1.0)
        ]
    );
    assert!(
        area(&props(r#"{"values":[0,10]}"#)).is_empty(),
        "not filled"
    );
    assert!(
        area(&props(r#"{"values":[],"fill":true}"#)).is_empty(),
        "no values"
    );
    assert!(
        area(&props(r#"{"values":[1],"kind":"bar","fill":true}"#)).is_empty(),
        "bars are filled already"
    );
}

#[test]
fn bars_share_the_width_a_fifth_of_each_share_left_as_the_gap() {
    assert_eq!(
        bars(&props(r#"{"values":[0,10],"kind":"bar"}"#)),
        [
            Rect::new(0.05, 1.0, 0.4, 0.0),
            Rect::new(0.55, 0.0, 0.4, 1.0)
        ]
    );
    assert!(bars(&props(r#"{"values":[],"kind":"bar"}"#)).is_empty());
}

#[test]
fn the_summary_reads_the_lowest_highest_and_last_in_the_locales_digits() {
    assert_eq!(
        summary(
            &props(r#"{"values":[3,9,1,4]}"#),
            &Fake,
            &HostText::new(&[])
        ),
        Some(format!(
            "Lowest {}, highest {}, last {}",
            ISOLATED("<1>"),
            ISOLATED("<9>"),
            ISOLATED("<4>")
        ))
    );
    assert_eq!(
        summary(&props(r#"{"values":[]}"#), &Fake, &HostText::new(&[])),
        None
    );
}

#[test]
fn a_sparkline_reads_its_plugins_value_else_its_summary() {
    let given =
        node(r#"{"type":"Sparkline","props":{"values":[1,2],"accessibilityValue":"Rising"}}"#);
    assert_eq!(
        given.accessibility_value(&Fake, &HostText::new(&[])),
        Some("Rising".into())
    );
    let own = node(r#"{"type":"Sparkline","props":{"values":[1,2]}}"#);
    assert_eq!(
        own.accessibility_value(&Fake, &HostText::new(&[])),
        Some(format!(
            "Lowest {}, highest {}, last {}",
            ISOLATED("<1>"),
            ISOLATED("<2>"),
            ISOLATED("<2>")
        ))
    );
    let empty = node(r#"{"type":"Sparkline","props":{"values":[]}}"#);
    assert_eq!(empty.accessibility_value(&Fake, &HostText::new(&[])), None);
}

#[test]
fn a_hidden_node_reads_no_value_and_others_only_their_own() {
    let hidden = node(r#"{"type":"Sparkline","props":{"values":[1],"accessibilityHidden":true}}"#);
    assert_eq!(hidden.accessibility_value(&Fake, &HostText::new(&[])), None);
    let text = node(r#"{"type":"Text","props":{"value":"a","accessibilityValue":"3 of 5"}}"#);
    assert_eq!(
        text.accessibility_value(&Fake, &HostText::new(&[])),
        Some("3 of 5".into())
    );
    let plain = node(r#"{"type":"Text","props":{"value":"a"}}"#);
    assert_eq!(plain.accessibility_value(&Fake, &HostText::new(&[])), None);
}
