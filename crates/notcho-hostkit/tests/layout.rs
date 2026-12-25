//! Stack layout and the shared render corpus (spec §10.6, §17): `NotchoHostKit`'s `LayoutTests`.

use notcho_hostkit::layout::{Cross, Gap, Lengths, Placement, StackPlan, WidthBounds};
use notcho_hostkit::render::{Identity, Layout, RenderNode, right_to_left};
use notcho_protocol::component::{Component, StackProps};
use notcho_protocol::tree::{Mode, Slot, validate};
use serde_json::Value;

const CORPUS: &str = include_str!("../../notcho-protocol/tests/fixtures/render-corpus.json");

fn corpus() -> Vec<Value> {
    serde_json::from_str(CORPUS).unwrap()
}

fn fixture(name: &str) -> Value {
    corpus().into_iter().find(|c| c["name"] == name).unwrap()
}

/// `tree` as the core forwards it into `slot`.
fn parse(slot: &str, tree: &Value) -> RenderNode {
    let slot = *Slot::ALL.iter().find(|s| s.name() == slot).unwrap();
    let root = validate(slot, &tree.to_string(), Mode::Production)
        .unwrap()
        .root
        .unwrap();
    RenderNode::new(&root)
}

fn node(name: &str) -> RenderNode {
    let case = fixture(name);
    parse(case["slot"].as_str().unwrap(), &case["tree"])
}

/// `json` as the expanded slot's tree.
fn tree(json: &str) -> RenderNode {
    parse("expanded", &serde_json::from_str(json).unwrap())
}

fn stack(json: &str) -> StackProps {
    serde_json::from_str(json).unwrap()
}

fn stack_of(node: &RenderNode) -> &StackProps {
    let Component::Stack(stack) = &node.component else {
        panic!("{:?} is not a stack", node.component.name())
    };
    stack
}

/// The stack plan of a fixture whose root is a `Stack`.
fn plan(name: &str) -> StackPlan {
    let root = node(name);
    StackPlan::new(stack_of(&root), &root.children)
}

/// The component names of `node` and its descendants, e.g. `Stack(Icon,Text)`.
fn structure(node: &RenderNode) -> String {
    let name = node.component.name().to_string();
    if node.children.is_empty() {
        return name;
    }
    let children: Vec<_> = node.children.iter().map(structure).collect();
    format!("{name}({})", children.join(","))
}

fn floats(value: &Value) -> Vec<f64> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}

fn cross_name(cross: Cross) -> &'static str {
    match cross {
        Cross::Start => "start",
        Cross::Center => "center",
        Cross::End => "end",
    }
}

/// Each tree matches the corpus's renderer-independent expectations (spec §17, renderer parity).
#[test]
fn each_corpus_tree_meets_its_expectations() {
    let cases = corpus();
    assert_eq!(cases.len(), 39);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let expect = &case["expect"];
        let root = parse(case["slot"].as_str().unwrap(), &case["tree"]);
        assert_eq!(structure(&root), expect["structure"], "{name}");
        let stack = match &root.component {
            // The corpus writes whole numbers, which serde_json keeps apart from floats.
            Component::Stack(s) => serde_json::json!({
                "direction": s.direction, "spacing": s.spacing as u64, "align": s.align, "justify": s.justify,
            }),
            _ => Value::Null,
        };
        assert_eq!(stack, expect["stack"], "{name}");
        let boxed = &expect["box"];
        let float = |v: &Value| v.as_f64();
        assert_eq!(
            (
                root.layout.padding,
                root.layout.clamped_width(),
                root.layout.height
            ),
            (
                float(&boxed["padding"]),
                float(&boxed["width"]),
                float(&boxed["height"])
            ),
            "{name}"
        );
        assert_eq!(
            right_to_left(case["locale"].as_str()),
            expect["rightToLeft"].as_bool().unwrap_or(false),
            "{name}"
        );
        for share in expect["shares"].as_array().into_iter().flatten() {
            let plan = StackPlan::new(stack_of(&root), &root.children);
            let available = share["available"].as_f64().unwrap();
            let bases = floats(&share["bases"]);
            let minimums = if share["minimums"].is_null() {
                vec![0.0; bases.len()]
            } else {
                floats(&share["minimums"])
            };
            let filling = share["filling"].as_array().cloned().unwrap_or_default();
            // A child that takes the whole stack as its own size, as a slider does.
            let bases: Vec<f64> = bases
                .iter()
                .enumerate()
                .map(|(i, &b)| {
                    if filling.contains(&i.into()) {
                        b.max(available)
                    } else {
                        b
                    }
                })
                .collect();
            let lengths = plan.lengths(&bases, &minimums, Some(available));
            assert_eq!(lengths.children, floats(&share["lengths"]), "{name}");
        }
        if !expect["place"].is_null() {
            let place = root.placement();
            assert_eq!(
                [cross_name(place.horizontal), cross_name(place.vertical)],
                [&expect["place"]["horizontal"], &expect["place"]["vertical"]],
                "{name}"
            );
        }
        for fit in expect["fits"].as_array().into_iter().flatten() {
            let width = root
                .layout
                .width_bounds()
                .width(fit["content"].as_f64().unwrap(), fit["offered"].as_f64());
            assert_eq!(width, fit["width"].as_f64().unwrap(), "{name}");
        }
    }
}

fn fixed(length: f64) -> Option<Gap> {
    Some(Gap {
        length,
        flexible: false,
    })
}

fn flexible(length: f64) -> Option<Gap> {
    Some(Gap {
        length,
        flexible: true,
    })
}

fn gaps(plan: &StackPlan) -> Vec<Option<Gap>> {
    plan.entries.iter().map(|e| e.gap).collect()
}

/// A fixture's gaps, cross alignment, whether it stretches, and its placement.
type Expected = (&'static str, Vec<Option<Gap>>, Cross, bool, Placement);

/// What each corpus tree lays out as (spec §10.6): a stack is as large as its children, as a flex
/// box is; only `between` spreads them, so only it fills its axis.
#[test]
fn each_corpus_stack_lays_out_as_the_flex_box_does() {
    use Cross::{Center, End, Start};
    let plans: [Expected; 10] = [
        (
            "column-defaults",
            vec![None, None],
            Start,
            false,
            Placement::new(Start, Start),
        ),
        (
            "row-centred",
            vec![None, fixed(6.0)],
            Center,
            false,
            Placement::new(Center, Center),
        ),
        (
            "row-between",
            vec![None, flexible(4.0), flexible(4.0)],
            Start,
            false,
            Placement::new(Start, Start),
        ),
        ("row-end", vec![None], End, false, Placement::new(End, End)),
        (
            "column-stretch",
            vec![None, fixed(8.0), fixed(8.0)],
            Center,
            true,
            Placement::new(Start, Start),
        ),
        (
            "row-grow",
            vec![None, fixed(2.0)],
            Start,
            false,
            Placement::new(Center, Start),
        ),
        (
            "row-spacer",
            vec![None, None, None],
            Start,
            false,
            Placement::new(End, Start),
        ),
        (
            "sizes-and-padding",
            vec![None],
            Start,
            false,
            Placement::new(Start, Start),
        ),
        (
            "nested-keyed",
            vec![None, fixed(10.0), fixed(10.0)],
            Start,
            false,
            Placement::new(Start, Start),
        ),
        (
            "row-right-to-left",
            vec![None, fixed(8.0)],
            Start,
            false,
            Placement::new(Start, Start),
        ),
    ];
    for (name, expected, cross, stretches, placement) in plans {
        let plan = plan(name);
        assert_eq!(gaps(&plan), expected, "{name}");
        assert_eq!(plan.cross, cross, "{name}");
        assert_eq!(plan.stretches, stretches, "{name}");
        assert_eq!(node(name).placement(), placement, "{name}");
    }
}

/// Justify places the children inside a box larger than they need, along the stack; align places
/// them across it.
#[test]
fn a_stack_places_its_children_by_justify_and_align() {
    use Cross::{Center, End, Start};
    for (props, placement) in [
        (
            r#"{"direction":"row","align":"end","justify":"center"}"#,
            Placement::new(Center, End),
        ),
        (
            r#"{"direction":"column","align":"center","justify":"end"}"#,
            Placement::new(Center, End),
        ),
        (
            r#"{"direction":"column","align":"stretch","justify":"between"}"#,
            Placement::new(Start, Start),
        ),
        (
            r#"{"direction":"row","align":"start","justify":"start"}"#,
            Placement::new(Start, Start),
        ),
        (
            r#"{"direction":"row","align":"stretch","justify":"end"}"#,
            Placement::new(End, Start),
        ),
        (
            r#"{"direction":"column","align":"end","justify":"between"}"#,
            Placement::new(End, Start),
        ),
    ] {
        assert_eq!(StackPlan::placement(&stack(props)), placement, "{props}");
    }
}

#[test]
fn a_node_that_is_not_a_stack_or_an_overlay_sits_at_the_start() {
    assert_eq!(
        node("list-with-dividers").placement(),
        Placement::new(Cross::Start, Cross::Start)
    );
}

/// An `Overlay` places its children by its `align` in its whole box (spec §10.5).
#[test]
fn an_overlay_places_its_children_by_its_align() {
    use Cross::{Center, End, Start};
    for (align, placement) in [
        ("topStart", Placement::new(Start, Start)),
        ("top", Placement::new(Center, Start)),
        ("topEnd", Placement::new(End, Start)),
        ("start", Placement::new(Start, Center)),
        ("center", Placement::new(Center, Center)),
        ("end", Placement::new(End, Center)),
        ("bottomStart", Placement::new(Start, End)),
        ("bottom", Placement::new(Center, End)),
        ("bottomEnd", Placement::new(End, End)),
    ] {
        let overlay = tree(&format!(
            r#"{{"type":"Overlay","props":{{"align":"{align}"}}}}"#
        ));
        assert_eq!(overlay.placement(), placement, "{align}");
    }
}

/// Children are drawn by their identity, so a change of spacing, justify or grow keeps each one's
/// state. The core keeps the first of two repeated keys (spec §10.2).
#[test]
fn entries_are_identified_by_their_children() {
    let nested = plan("nested-keyed");
    let ids: Vec<_> = nested.entries.iter().map(|e| e.id.clone()).collect();
    assert_eq!(
        ids,
        [
            Identity::Key("header".into()),
            Identity::Key("dup".into()),
            Identity::Position(2)
        ]
    );
    let indices: Vec<_> = nested.entries.iter().map(|e| e.index).collect();
    assert_eq!(indices, [0, 1, 2]);
}

fn fills(plan: &StackPlan) -> Vec<(bool, bool)> {
    plan.entries
        .iter()
        .map(|e| (e.fills_width, e.fills_height))
        .collect()
}

/// Which children fill the stack's width or height: a growing one along it, every one across it
/// under `align: stretch`.
#[test]
fn growing_children_fill_along_and_stretched_ones_across() {
    assert_eq!(fills(&plan("row-grow")), [(true, false), (true, false)]);
    assert_eq!(
        fills(&plan("row-spacer")),
        [(false, false), (true, false), (false, false)],
        "a Spacer grows"
    );
    assert_eq!(fills(&plan("column-stretch")), [(true, false); 3]);
    let grown_column = StackPlan::new(&stack("{}"), &node("row-grow").children);
    assert_eq!(fills(&grown_column), [(false, true), (false, true)]);
}

/// As in CSS, `align: stretch` leaves a child with its own size across at that size; a growing
/// child grows along whatever its size.
#[test]
fn stretch_skips_a_child_sized_across() {
    let column = StackPlan::new(
        &stack(r#"{"align":"stretch"}"#),
        &node("column-controls-fill").children,
    );
    let widths: Vec<_> = column.entries.iter().map(|e| e.fills_width).collect();
    assert_eq!(widths, [true, true, false], "the slider has a width");
    let row = StackPlan::new(
        &stack(r#"{"direction":"row","align":"stretch"}"#),
        &node("row-fixed-width").children,
    );
    let heights: Vec<_> = row.entries.iter().map(|e| e.fills_height).collect();
    assert_eq!(heights, [true, true]);
    let tall = tree(
        r#"{"type":"Stack","props":{},"children":[{"type":"Divider","props":{"height":4,"width":4,"grow":1}}]}"#,
    )
    .children;
    let row = StackPlan::new(&stack(r#"{"direction":"row","align":"stretch"}"#), &tall);
    assert_eq!(fills(&row), [(true, false)]);
    let column = StackPlan::new(&stack(r#"{"align":"stretch"}"#), &tall);
    assert_eq!(fills(&column), [(false, true)]);
}

#[test]
fn corpus_directions_sizes_and_padding() {
    let boxed = node("sizes-and-padding");
    assert_eq!(
        boxed.layout,
        Layout {
            padding: Some(12.0),
            width: Some(200.0),
            height: Some(40.0),
            min_width: Some(100.0),
            max_width: Some(150.0),
            grow: None,
        }
    );
    assert_eq!(
        boxed.layout.clamped_width(),
        Some(150.0),
        "maxWidth holds width"
    );
    assert_eq!(
        boxed.children[0].layout,
        Layout {
            min_width: Some(50.0),
            max_width: Some(80.0),
            ..Layout::default()
        }
    );
    assert_eq!(boxed.children[0].layout.clamped_width(), None);
    let grow: Vec<_> = node("row-grow")
        .children
        .iter()
        .map(|c| c.layout.grow)
        .collect();
    assert_eq!(grow, [Some(1.0), Some(2.0)]);
    let list = node("list-with-dividers");
    let ids: Vec<_> = list.children.iter().map(|c| c.id.clone()).collect();
    assert_eq!(
        ids,
        [
            Identity::Key("a".into()),
            Identity::Position(1),
            Identity::Key("b".into())
        ]
    );
    let nested = node("nested-keyed");
    assert_eq!(nested.id, Identity::Key("root".into()));
    let ids: Vec<_> = nested.children[0]
        .children
        .iter()
        .map(|c| c.id.clone())
        .collect();
    assert_eq!(
        ids,
        [Identity::Key("icon".into()), Identity::Key("title".into())]
    );
}

#[test]
fn between_spreads_two_or_more_children_only() {
    let one = node("row-end").children;
    let between = stack(r#"{"justify":"between"}"#);
    assert_eq!(
        gaps(&StackPlan::new(&between, &one)),
        [None],
        "between with one child is start"
    );
    assert!(StackPlan::new(&between, &[]).entries.is_empty());
    assert_eq!(
        gaps(&StackPlan::new(&stack(r#"{"spacing":3}"#), &one)),
        [None],
        "no gap before the first child"
    );
}

#[test]
fn a_zero_grow_does_not_grow() {
    let still = tree(
        r#"{"type":"Stack","props":{},"children":[{"type":"Divider","props":{"grow":0}},{"type":"Divider","props":{}}]}"#,
    );
    let between = stack(r#"{"justify":"between"}"#);
    assert_eq!(
        gaps(&StackPlan::new(&between, &still.children)),
        [None, flexible(0.0)]
    );
    assert_eq!(
        gaps(&StackPlan::new(&between, &node("row-grow").children)),
        [None, None],
        "growing children take the free space, so between spreads nothing"
    );
}

/// `minWidth` and `maxWidth` bound the width only when there is no `width`, which they hold already.
#[test]
fn width_bounds_apply_without_a_width() {
    let bounded = Layout {
        min_width: Some(10.0),
        max_width: Some(20.0),
        ..Layout::default()
    };
    assert_eq!(
        bounded.width_bounds(),
        WidthBounds {
            min: Some(10.0),
            max: Some(20.0)
        }
    );
    let sized = Layout {
        width: Some(15.0),
        ..bounded
    };
    assert_eq!(
        sized.width_bounds(),
        WidthBounds {
            min: None,
            max: None
        }
    );
}

fn bounds(min: Option<f64>, max: Option<f64>) -> WidthBounds {
    WidthBounds { min, max }
}

/// A bounded box offers its content the width it is offered, held between its bounds; an
/// ideal-size offer (`None`) passes unchanged.
#[test]
fn a_bounded_box_offers_its_width_held_between_its_bounds() {
    let b = bounds(Some(24.0), Some(40.0));
    assert_eq!(b.offer(None), None);
    assert_eq!(b.offer(Some(10.0)), Some(24.0));
    assert_eq!(b.offer(Some(30.0)), Some(30.0));
    assert_eq!(b.offer(Some(60.0)), Some(40.0));
    assert_eq!(bounds(None, None).offer(Some(5.0)), Some(5.0));
}

/// A bounded box is as wide as its content within its bounds and narrower when offered less, as
/// CSS's shrink-to-fit width: a `maxWidth` caps it but never grows it to the offer (spec §10.6),
/// and `minWidth` wins over a smaller `maxWidth`.
#[test]
fn a_bounded_box_is_sized_by_its_content_within_its_bounds() {
    let (none, min24, max150, max40) = (
        bounds(None, None),
        bounds(Some(24.0), None),
        bounds(None, Some(150.0)),
        bounds(None, Some(40.0)),
    );
    let crossed = bounds(Some(40.0), Some(20.0));
    for (b, content, offered, width) in [
        (none, 50.0, Some(320.0), 50.0),
        (none, 50.0, Some(30.0), 50.0),
        (min24, 10.0, Some(320.0), 24.0),
        (min24, 50.0, Some(320.0), 50.0),
        (min24, 50.0, Some(30.0), 30.0),
        (min24, 50.0, None, 50.0),
        (max150, 50.0, Some(320.0), 50.0),
        (max150, 50.0, Some(100.0), 50.0),
        (max150, 10.0, Some(320.0), 10.0),
        (max150, 200.0, Some(320.0), 150.0),
        (max150, 200.0, Some(100.0), 100.0),
        (crossed, 10.0, Some(320.0), 40.0),
        (crossed, 50.0, Some(320.0), 40.0),
        (max150, 50.0, None, 50.0),
        (max40, 50.0, None, 40.0),
    ] {
        assert_eq!(
            b.width(content, offered),
            width,
            "{b:?} {content} {offered:?}"
        );
    }
}

fn width(width: f64, min_width: Option<f64>, max_width: Option<f64>) -> Option<f64> {
    Layout {
        width: Some(width),
        min_width,
        max_width,
        ..Layout::default()
    }
    .clamped_width()
}

#[test]
fn width_is_held_between_its_bounds() {
    assert_eq!(width(10.0, Some(20.0), None), Some(20.0));
    assert_eq!(width(30.0, Some(20.0), Some(40.0)), Some(30.0));
    assert_eq!(width(50.0, None, Some(40.0)), Some(40.0));
    assert_eq!(width(50.0, None, None), Some(50.0));
}

/// A `minWidth` above the `maxWidth` wins, as in CSS, whether the `width` is below, between or
/// above both. The core rejects such a tree (spec §10.6).
#[test]
fn a_min_width_above_the_max_width_wins() {
    for w in [10.0, 30.0, 50.0] {
        assert_eq!(width(w, Some(40.0), Some(20.0)), Some(40.0), "{w}");
    }
}

#[test]
fn a_node_is_sized_by_a_width_or_a_height() {
    let bare = Layout {
        padding: Some(4.0),
        min_width: Some(10.0),
        max_width: Some(20.0),
        ..Layout::default()
    };
    assert!(!bare.is_sized());
    assert!(
        Layout {
            width: Some(1.0),
            ..Layout::default()
        }
        .is_sized()
    );
    assert!(
        Layout {
            height: Some(1.0),
            ..Layout::default()
        }
        .is_sized()
    );
}

/// A child's share of the free space: its `grow`, 1 for a `Spacer`, 0 for any other child.
#[test]
fn each_child_grows_by_its_grow() {
    let grows = |name| -> Vec<f64> { plan(name).entries.iter().map(|e| e.grow).collect() };
    assert_eq!(grows("row-grow"), [1.0, 2.0]);
    assert_eq!(grows("row-spacer"), [0.0, 1.0, 0.0]);
}

// The lengths along a stack (spec §10.6), as the simulator's flex box resolves them.

const ROW: &str = r#"{"direction":"row","spacing":2}"#;

/// `Divider`s with each `grow` and `maxWidth`.
fn children(grow: &[Option<f64>], max_width: &[Option<f64>]) -> Vec<RenderNode> {
    let nodes: Vec<String> = grow
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let props: Vec<String> = [
                g.map(|g| format!(r#""grow":{g}"#)),
                max_width
                    .get(i)
                    .copied()
                    .flatten()
                    .map(|m| format!(r#""maxWidth":{m}"#)),
            ]
            .into_iter()
            .flatten()
            .collect();
            format!(r#"{{"type":"Divider","props":{{{}}}}}"#, props.join(","))
        })
        .collect();
    tree(&format!(
        r#"{{"type":"Stack","props":{{}},"children":[{}]}}"#,
        nodes.join(",")
    ))
    .children
}

fn lengths(plan: &StackPlan, bases: &[f64], minimums: &[f64], available: Option<f64>) -> Vec<f64> {
    plan.lengths(bases, minimums, available).children
}

#[test]
fn an_ideal_or_unbounded_stack_draws_each_child_at_its_own_size() {
    let plan = StackPlan::new(&stack(ROW), &children(&[Some(1.0), None], &[]));
    for available in [None, Some(f64::INFINITY)] {
        assert_eq!(
            plan.lengths(&[10.0, 20.0], &[0.0, 0.0], available),
            Lengths {
                children: vec![10.0, 20.0],
                gaps: vec![0.0, 2.0]
            }
        );
    }
}

#[test]
fn growing_children_share_the_free_space_by_their_grow() {
    let plan = StackPlan::new(&stack(ROW), &children(&[Some(1.0), None, Some(2.0)], &[]));
    assert_eq!(
        lengths(&plan, &[10.0, 5.0, 20.0], &[0.0; 3], Some(99.0)),
        [30.0, 5.0, 60.0]
    );
}

/// As in CSS, grows adding up to less than 1 share only that fraction of the free space.
#[test]
fn grows_below_one_share_only_their_fraction() {
    let plan = StackPlan::new(&stack(ROW), &children(&[Some(0.25), Some(0.5)], &[]));
    assert_eq!(
        lengths(&plan, &[10.0, 10.0], &[0.0; 2], Some(62.0)),
        [20.0, 30.0]
    );
}

/// Grows adding up to exactly 1 share all of it.
#[test]
fn grows_of_one_share_all_of_it() {
    let plan = StackPlan::new(&stack(ROW), &children(&[Some(0.5), Some(0.5)], &[]));
    assert_eq!(
        lengths(&plan, &[10.0, 10.0], &[0.0; 2], Some(62.0)),
        [30.0, 30.0]
    );
}

#[test]
fn with_room_and_nothing_growing_each_child_keeps_its_size() {
    let plan = StackPlan::new(&stack(ROW), &children(&[None, None], &[]));
    let kept = Lengths {
        children: vec![10.0, 20.0],
        gaps: vec![0.0, 2.0],
    };
    assert_eq!(plan.lengths(&[10.0, 20.0], &[0.0; 2], Some(100.0)), kept);
    assert_eq!(
        plan.lengths(&[10.0, 20.0], &[0.0; 2], Some(32.0)),
        kept,
        "it just fits"
    );
}

/// A growing child stops at its `maxWidth`, and the others share what it can't take, as CSS's
/// flexible lengths freeze it.
#[test]
fn a_growing_child_stops_at_its_maximum() {
    let plan = StackPlan::new(
        &stack(ROW),
        &children(
            &[Some(1.0), Some(1.0), Some(1.0)],
            &[Some(20.0), None, Some(15.0)],
        ),
    );
    // 100 - 4 of gaps - 30 of bases leaves 66: 22 each, but the first stops at 20 and the third at 15.
    assert_eq!(
        lengths(&plan, &[10.0; 3], &[0.0; 3], Some(100.0)),
        [20.0, 61.0, 15.0]
    );
    let all = StackPlan::new(
        &stack(ROW),
        &children(&[Some(1.0), Some(1.0)], &[Some(20.0), Some(15.0)]),
    );
    assert_eq!(
        lengths(&all, &[10.0; 2], &[0.0; 2], Some(100.0)),
        [20.0, 15.0],
        "the rest stays free"
    );
    let alone = StackPlan::new(
        &stack(ROW),
        &children(&[Some(1.0), None], &[Some(20.0), None]),
    );
    assert_eq!(
        lengths(&alone, &[10.0; 2], &[0.0; 2], Some(100.0)),
        [20.0, 10.0],
        "a child that doesn't grow keeps its size once the growing one stops"
    );
}

/// A growing child already past its maximum is held to it, and the others share what it gives
/// back too.
#[test]
fn a_growing_child_past_its_maximum_is_held_to_it() {
    let plan = StackPlan::new(
        &stack(ROW),
        &children(&[Some(1.0), Some(1.0)], &[Some(5.0), None]),
    );
    assert_eq!(
        lengths(&plan, &[10.0; 2], &[0.0; 2], Some(62.0)),
        [5.0, 55.0]
    );
}

/// A child that reaches its maximum exactly isn't frozen early, so nothing changes.
#[test]
fn a_child_reaching_its_maximum_exactly_keeps_it() {
    let plan = StackPlan::new(
        &stack(ROW),
        &children(&[Some(1.0), Some(1.0)], &[Some(30.0), None]),
    );
    assert_eq!(
        lengths(&plan, &[10.0; 2], &[0.0; 2], Some(62.0)),
        [30.0, 30.0]
    );
}

/// Once one stops, grows below 1 share no more than their fraction of the first free space.
#[test]
fn grows_below_one_keep_their_fraction_after_one_stops() {
    let plan = StackPlan::new(
        &stack(ROW),
        &children(&[Some(0.5), Some(0.25)], &[Some(12.0), None]),
    );
    assert_eq!(
        lengths(&plan, &[10.0; 2], &[0.0; 2], Some(62.0)),
        [12.0, 20.0]
    );
}

/// `maxWidth` bounds a column's children across it, not along.
#[test]
fn a_columns_children_grow_past_their_max_width() {
    let plan = StackPlan::new(
        &stack(r#"{"spacing":2}"#),
        &children(&[Some(1.0), Some(1.0)], &[Some(20.0), None]),
    );
    assert_eq!(
        lengths(&plan, &[10.0; 2], &[0.0; 2], Some(100.0)),
        [49.0, 49.0]
    );
}

/// `between` with nothing growing shares the free space among its gaps, each at least `spacing`.
#[test]
fn between_shares_the_free_space_among_its_gaps() {
    let plan = StackPlan::new(
        &stack(r#"{"direction":"row","spacing":2,"justify":"between"}"#),
        &children(&[None, None, None], &[]),
    );
    assert_eq!(
        plan.lengths(&[10.0; 3], &[0.0; 3], Some(50.0)),
        Lengths {
            children: vec![10.0; 3],
            gaps: vec![0.0, 10.0, 10.0]
        }
    );
    assert_eq!(
        plan.lengths(&[10.0; 3], &[0.0; 3], None),
        Lengths {
            children: vec![10.0; 3],
            gaps: vec![0.0, 2.0, 2.0]
        }
    );
}

/// Short of space, each child gives up a share of the overflow in proportion to its size.
#[test]
fn short_of_space_children_shrink_in_proportion_to_their_size() {
    let plan = StackPlan::new(&stack(ROW), &children(&[None, Some(1.0)], &[]));
    assert_eq!(
        lengths(&plan, &[40.0, 80.0], &[0.0; 2], Some(62.0)),
        [20.0, 40.0]
    );
}

/// A child never shrinks below its minimum; the others give up what it can't.
#[test]
fn a_shrinking_child_stops_at_its_minimum() {
    let plan = StackPlan::new(
        &stack(r#"{"direction":"row"}"#),
        &children(&[None, None, None], &[]),
    );
    assert_eq!(
        lengths(&plan, &[40.0; 3], &[30.0, 0.0, 0.0], Some(90.0)),
        [30.0, 30.0, 30.0]
    );
    assert_eq!(
        lengths(&plan, &[40.0; 3], &[35.0, 30.0, 0.0], Some(75.0)),
        [35.0, 30.0, 10.0]
    );
    let two = StackPlan::new(
        &stack(r#"{"direction":"row"}"#),
        &children(&[None, None], &[]),
    );
    assert_eq!(
        lengths(&two, &[40.0; 2], &[40.0; 2], Some(10.0)),
        [40.0, 40.0],
        "it overflows"
    );
}

/// A child whose share of the overflow leaves it above its minimum shrinks as the others do.
#[test]
fn a_child_above_its_minimum_shrinks_with_the_others() {
    let plan = StackPlan::new(
        &stack(r#"{"direction":"row"}"#),
        &children(&[None, None], &[]),
    );
    assert_eq!(
        lengths(&plan, &[40.0, 40.0], &[10.0, 0.0], Some(60.0)),
        [30.0, 30.0]
    );
}

/// A child shrunk to exactly its minimum isn't frozen early, so nothing changes.
#[test]
fn a_child_shrinking_to_its_minimum_exactly_keeps_it() {
    let plan = StackPlan::new(
        &stack(r#"{"direction":"row"}"#),
        &children(&[None, None], &[]),
    );
    assert_eq!(
        lengths(&plan, &[40.0, 40.0], &[30.0, 0.0], Some(60.0)),
        [30.0, 30.0]
    );
}

#[test]
fn children_of_no_size_stay_empty_when_short() {
    let plan = StackPlan::new(&stack(ROW), &children(&[None, None], &[]));
    assert_eq!(lengths(&plan, &[0.0; 2], &[0.0; 2], Some(1.0)), [0.0, 0.0]);
}
