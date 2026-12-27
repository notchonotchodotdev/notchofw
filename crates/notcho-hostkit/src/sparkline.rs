//! A `Sparkline` (spec §10.5): its geometry in a 1 × 1 box, y down, drawn left to right in every
//! language, and what assistive technology reads of it (§19). `NotchoHostKit`'s
//! `Component.Sparkline`, so every host draws one geometry.

use notcho_protocol::component::{
    Component, Notation, NumberStyle, SparklineKind, SparklineProps, TextFormat,
};

use crate::date_text::TextFormatter;
use crate::geometry::{Point, Rect};
use crate::host_text::{HostText, Message};
use crate::render::RenderNode;

/// Each value's height, 0 at the bottom to 1 at the top: between `min` and `max`, each the values'
/// own lowest or highest when left out, held within them; at the middle when there is no range
/// (one value, or all equal).
pub fn levels(s: &SparklineProps) -> Vec<f64> {
    let low = s.min.unwrap_or_else(|| lowest(&s.values));
    let high = s.max.unwrap_or_else(|| highest(&s.values));
    s.values
        .iter()
        .map(|v| {
            if high > low {
                ((v - low) / (high - low)).clamp(0.0, 1.0)
            } else {
                0.5
            }
        })
        .collect()
}

/// A line's points, from the first value at the left edge to the last at the right; one value
/// spans the box. None for bars or no values.
pub fn points(s: &SparklineProps) -> Vec<Point> {
    if s.kind != SparklineKind::Line {
        return Vec::new();
    }
    let levels = levels(s);
    if let [one] = levels.as_slice() {
        return vec![Point::new(0.0, 1.0 - one), Point::new(1.0, 1.0 - one)];
    }
    let last = levels.len().saturating_sub(1) as f64;
    levels
        .iter()
        .enumerate()
        .map(|(i, l)| Point::new(i as f64 / last, 1.0 - l))
        .collect()
}

/// The area filled under a line when `fill`: its points closed along the bottom edge.
pub fn area(s: &SparklineProps) -> Vec<Point> {
    let points = points(s);
    if !s.fill || points.is_empty() {
        return Vec::new();
    }
    [Point::new(0.0, 1.0)]
        .into_iter()
        .chain(points)
        .chain([Point::new(1.0, 1.0)])
        .collect()
}

/// Bars sharing the width from the bottom, a fifth of each one's share left as the gap. None for
/// a line.
pub fn bars(s: &SparklineProps) -> Vec<Rect> {
    if s.kind != SparklineKind::Bar {
        return Vec::new();
    }
    let share = 1.0 / s.values.len() as f64;
    levels(s)
        .iter()
        .enumerate()
        .map(|(i, l)| Rect::new((i as f64 + 0.1) * share, 1.0 - l, 0.8 * share, *l))
        .collect()
}

/// What assistive technology reads of the values when the plugin says nothing (§19): the lowest,
/// the highest and the last, each in the locale's digits through `formatter`. `None` with no
/// values. The words are the hosts' catalog's.
pub fn summary(
    s: &SparklineProps,
    formatter: &dyn TextFormatter,
    text: &HostText,
) -> Option<String> {
    let last = *s.values.last()?;
    let number = |value| {
        formatter.format(&TextFormat::Number {
            value,
            style: NumberStyle::default(),
            currency: None,
            minimum_fraction_digits: None,
            maximum_fraction_digits: None,
            notation: Notation::default(),
        })
    };
    Some(
        text.render(
            &Message::new("sparkline-summary")
                .arg("lowest", number(lowest(&s.values)))
                .arg("highest", number(highest(&s.values)))
                .arg("last", number(last)),
        ),
    )
}

impl RenderNode {
    /// The value assistive technology reads for the node: its `accessibilityValue`, else a
    /// `Sparkline`'s summary; none while hidden.
    pub fn accessibility_value(
        &self,
        formatter: &dyn TextFormatter,
        text: &HostText,
    ) -> Option<String> {
        if self.accessibility.hidden {
            return None;
        }
        match (&self.accessibility.value, &self.component) {
            (Some(value), _) => Some(value.clone()),
            (None, Component::Sparkline(s)) => summary(s, formatter, text),
            (None, _) => None,
        }
    }
}

fn lowest(values: &[f64]) -> f64 {
    values.iter().copied().fold(f64::INFINITY, f64::min)
}

fn highest(values: &[f64]) -> f64 {
    values.iter().copied().fold(f64::NEG_INFINITY, f64::max)
}
