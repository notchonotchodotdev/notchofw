//! Tree validation and frame parsing (spec §20): what the core does with every frame a plugin
//! renders, for a typical tree and for the largest ones the §10.2 limits allow.

use criterion::{Criterion, criterion_group, criterion_main};
use notcho_protocol::frame::{RenderFrame, Seq};
use notcho_protocol::tree::{MAX_DEPTH, Mode};
use serde_json::{Value, json};
use std::hint::black_box;

fn text(value: &str) -> Value {
    json!({ "type": "Text", "props": { "value": value } })
}

/// A plausible expanded view: a header, a few rows of label + button, a slider.
fn typical() -> Value {
    let rows: Vec<Value> = (0..8)
        .map(|i| {
            json!({ "type": "Stack", "props": { "direction": "row", "spacing": 4 }, "children": [
                text(&format!("Row {i}")),
                { "type": "Spacer" },
                { "type": "Button", "props": { "label": "Open" }, "handlers": { "onPress": format!("1.{i}") } },
            ] })
        })
        .collect();
    json!({ "type": "Stack", "props": { "spacing": 8 }, "children": [
        text("Now playing"),
        { "type": "Stack", "children": rows },
        { "type": "Slider", "props": { "value": 0.5, "min": 0, "max": 1 }, "handlers": { "onChange": "1.99" } },
    ] })
}

/// 1999 nodes, one under the node limit: a root holding 1998 texts.
fn wide() -> Value {
    json!({ "type": "Stack", "children": (0..1998).map(|i| text(&format!("item {i}"))).collect::<Vec<_>>() })
}

/// A chain at the depth limit.
fn deep() -> Value {
    (1..MAX_DEPTH).fold(
        text("leaf"),
        |child, _| json!({ "type": "Stack", "children": [child] }),
    )
}

fn frame(tree: Value) -> String {
    json!({ "revision": 1, "slots": { "expanded": tree } }).to_string()
}

fn parse(c: &mut Criterion) {
    for (name, tree) in [("typical", typical()), ("wide", wide()), ("deep", deep())] {
        let json = frame(tree);
        RenderFrame::parse(Seq::new(0), "p", &json, Mode::Production).expect("a valid frame");
        c.bench_function(&format!("frame_parse_{name}"), |b| {
            b.iter(|| RenderFrame::parse(Seq::new(0), "p", black_box(&json), Mode::Production))
        });
    }
}

criterion_group!(benches, parse);
criterion_main!(benches);
