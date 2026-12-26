//! What the controls' and elements' tests share: text easy to reckon with (8 pt a character, 20 pt
//! a line), a formatter that says what it was asked, and trees as the core forwards them.
#![allow(dead_code)]

use notcho_hostkit::arrange::{Arranged, Arranger, Font, Measure, Size};
use notcho_hostkit::date_text::TextFormatter;
use notcho_hostkit::geometry::Rect;
use notcho_hostkit::layout::{Cross, Placement};
use notcho_hostkit::render::RenderNode;
use notcho_protocol::component::{RelativeUnit, TextFormat};
use notcho_protocol::tree::{Mode, Slot, validate};

pub struct Fake;

impl Measure for Fake {
    fn text(&self, text: &str, _: &Font, width: Option<f64>, _: Option<u32>) -> Size {
        let natural = 8.0 * text.chars().count() as f64;
        let wide = width.map_or(natural, |w| natural.min(w.max(8.0)));
        Size::new(wide, 20.0 * (natural / wide.max(1.0)).ceil().max(1.0))
    }

    fn image(&self, _: &str) -> Option<Size> {
        Some(Size::new(30.0, 20.0))
    }
}

pub struct Words;

impl TextFormatter for Words {
    fn format(&self, format: &TextFormat) -> String {
        match format {
            TextFormat::Number { value, .. } => format!("n{value}"),
            _ => "formatted".into(),
        }
    }

    fn time(&self, at: f64) -> String {
        format!("t{at}")
    }

    fn relative(&self, value: i64, unit: RelativeUnit) -> String {
        format!("{value} {unit:?}")
    }
}

/// `json` as the expanded slot's tree.
pub fn tree(json: &str) -> RenderNode {
    RenderNode::new(
        &validate(Slot::Expanded, json, Mode::Production)
            .unwrap()
            .root
            .unwrap(),
    )
}

/// `node` arranged at the top start of a 300 × 100 box at the origin.
pub fn arranged(node: &RenderNode) -> Arranged {
    Arranger::new(&Fake, &Words, 90.0).arrange(
        node,
        Rect::new(0.0, 0.0, 300.0, 100.0),
        Placement::new(Cross::Start, Cross::Start),
        false,
    )
}

pub fn r(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect::new(x, y, width, height)
}
