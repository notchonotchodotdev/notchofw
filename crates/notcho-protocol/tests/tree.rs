//! Tree validation (spec §10.1, §10.2): every rule a plugin's render tree must meet before the core
//! forwards it.

use notcho_protocol::component::Component;
use notcho_protocol::tree::{
    MAX_DEPTH, MAX_NODES, MAX_STRING_BYTES, MAX_TREE_BYTES, Mode, Node, Slot, TreeError, Validated,
    validate,
};
use serde_json::{Value, json};

fn ok(slot: Slot, tree: &Value) -> Validated {
    validate(slot, &tree.to_string(), Mode::Dev).unwrap_or_else(|e| panic!("should pass: {e}"))
}

fn root(tree: &Value) -> Node {
    ok(Slot::Expanded, tree).root.expect("a root node")
}

fn err(slot: Slot, tree: &Value, mode: Mode) -> TreeError {
    match validate(slot, &tree.to_string(), mode) {
        Ok(v) => panic!("{tree} should be rejected, got {v:?}"),
        Err(e) => e,
    }
}

fn rejects(tree: &Value) -> TreeError {
    err(Slot::Expanded, tree, Mode::Dev)
}

fn stack(children: Vec<Value>) -> Value {
    json!({ "type": "Stack", "children": children })
}

fn text(value: &str) -> Value {
    json!({ "type": "Text", "props": { "value": value } })
}

// ---- Shape --------------------------------------------------------------------------------------

#[test]
fn an_empty_tree_is_valid() {
    let v = ok(Slot::CompactLeading, &Value::Null);
    assert_eq!(v.root, None);
    assert!(v.warnings.is_empty());
}

#[test]
fn a_tree_parses_into_nodes() {
    let node = root(&json!({
        "type": "Stack",
        "key": "top",
        "props": { "spacing": 4 },
        "children": [
            { "type": "Button", "props": { "label": "Go" }, "handlers": { "onPress": "h1" } },
            { "type": "Spacer" },
        ],
    }));
    assert_eq!(node.component.name(), "Stack");
    assert_eq!(node.key.as_deref(), Some("top"));
    assert!(node.handlers.is_empty());
    assert_eq!(node.children.len(), 2);
    let button = &node.children[0];
    assert!(matches!(button.component, Component::Button(_)));
    assert_eq!(button.key, None);
    assert_eq!(button.handlers["onPress"].as_str(), "h1");
    assert!(node.children[1].children.is_empty());
}

#[test]
fn text_that_is_not_json_is_rejected() {
    for bad in [
        "",
        "{",
        "NaN",
        "Infinity",
        r#"{"type":"Spacer","props":{"minLength":NaN}}"#,
    ] {
        let e = validate(Slot::Expanded, bad, Mode::Dev).unwrap_err();
        assert_eq!(e.path, "expanded", "{bad}");
        assert!(e.message.contains("JSON"), "{bad}: {e}");
    }
}

#[test]
fn a_number_out_of_range_is_rejected() {
    // JSON has no infinity; 1e400 is how it would arrive, and it must not become f64::INFINITY.
    let e = validate(
        Slot::Expanded,
        r#"{"type":"Spacer","props":{"minLength":1e400}}"#,
        Mode::Dev,
    )
    .unwrap_err();
    assert!(e.message.contains("JSON"), "{e}");
}

#[test]
fn malformed_nodes_are_rejected_with_their_path() {
    let cases = [
        (json!(5), "expanded > [0]", "a node must be an object"),
        (json!({ "props": {} }), "expanded > [0]", "`type`"),
        (json!({ "type": 5 }), "expanded > [0]", "`type`"),
        (
            json!({ "type": "Stack", "key": 5 }),
            "expanded > Stack[0]",
            "`key`",
        ),
        (
            json!({ "type": "Stack", "props": [] }),
            "expanded > Stack[0]",
            "object",
        ),
        (
            json!({ "type": "Stack", "handlers": [] }),
            "expanded > Stack[0]",
            "`handlers`",
        ),
        (
            json!({ "type": "Stack", "children": {} }),
            "expanded > Stack[0]",
            "`children`",
        ),
        (
            stack(vec![json!(null)]),
            "expanded > Stack[0] > [0]",
            "a node must be an object",
        ),
    ];
    for (tree, path, message) in cases {
        let e = rejects(&tree);
        assert_eq!(e.path, path, "{tree}");
        assert!(e.message.contains(message), "{tree}: {e}");
    }
}

#[test]
fn an_unknown_node_field_is_dropped_with_a_warning() {
    let v = ok(
        Slot::Expanded,
        &json!({ "type": "Spacer", "animation": "fade" }),
    );
    assert!(v.root.is_some());
    assert_eq!(
        v.warnings,
        ["expanded > Spacer[0]: unknown field `animation` dropped"]
    );
}

// ---- Forward compatibility ----------------------------------------------------------------------

#[test]
fn an_unknown_component_is_dropped_with_its_children() {
    let v = ok(
        Slot::Expanded,
        &stack(vec![
            text("a"),
            json!({ "type": "Chart", "children": [text("inside")] }),
            text("b"),
        ]),
    );
    let node = v.root.unwrap();
    assert_eq!(node.children.len(), 2);
    assert_eq!(
        v.warnings,
        ["expanded > Stack[0] > Chart[1]: unknown component `Chart` dropped"]
    );
}

#[test]
fn an_unknown_root_component_leaves_an_empty_tree() {
    let v = ok(Slot::Expanded, &json!({ "type": "Chart" }));
    assert_eq!(v.root, None);
    assert_eq!(v.warnings.len(), 1);
}

#[test]
fn an_unknown_prop_is_dropped_and_the_node_kept() {
    let v = ok(
        Slot::Expanded,
        &json!({ "type": "Text", "props": { "value": "hi", "glow": true } }),
    );
    assert!(matches!(v.root.unwrap().component, Component::Text(_)));
    assert_eq!(
        v.warnings,
        ["expanded > Text[0].glow: unknown prop dropped"]
    );
}

// ---- Props --------------------------------------------------------------------------------------

#[test]
fn an_invalid_prop_names_the_node_path_and_the_prop() {
    let e = rejects(&stack(vec![
        text("a"),
        text("b"),
        json!({ "type": "Button", "props": { "label": 5 } }),
    ]));
    assert_eq!(e.path, "expanded > Stack[0] > Button[2]");
    assert_eq!(e.prop.as_deref(), Some("label"));
    assert!(
        e.to_string()
            .starts_with("expanded > Stack[0] > Button[2].label: "),
        "{e}"
    );
}

#[test]
fn a_rule_across_props_names_the_prop_it_blames() {
    let e = rejects(&json!({ "type": "Slider", "props": { "value": 5, "min": 0, "max": 1 } }));
    assert_eq!(e.prop.as_deref(), Some("value"));
    assert_eq!(e.path, "expanded > Slider[0]");
}

#[test]
fn an_error_without_a_prop_shows_only_the_path() {
    let e = rejects(&json!({ "type": "Icon" }));
    assert_eq!(e.prop, None);
    assert!(e.to_string().starts_with("expanded > Icon[0]: "), "{e}");
    assert!(e.message.contains("name"), "{e}");
}

#[test]
fn a_string_prop_is_limited_to_4_kb_counted_in_bytes() {
    assert_eq!(MAX_STRING_BYTES, 4096);
    assert!(
        validate(
            Slot::Expanded,
            &text(&"a".repeat(4096)).to_string(),
            Mode::Dev
        )
        .is_ok()
    );
    let e = rejects(&text(&"a".repeat(4097)));
    assert_eq!(e.prop.as_deref(), Some("value"));
    assert!(e.message.contains("4096"), "{e}");
    // "é" is two bytes: 2048 of them are exactly 4 KB, one more is over.
    assert!(
        validate(
            Slot::Expanded,
            &text(&"é".repeat(2048)).to_string(),
            Mode::Dev
        )
        .is_ok()
    );
    rejects(&text(&format!("{}a", "é".repeat(2048))));
}

#[test]
fn a_long_string_in_a_nested_prop_is_caught_too() {
    let long = "a".repeat(4097);
    let e = rejects(
        &json!({ "type": "Text", "props": { "value": "x", "future": { "deep": [long] } } }),
    );
    assert_eq!(e.prop.as_deref(), Some("future"));
}

// ---- Handlers -----------------------------------------------------------------------------------

#[test]
fn a_handler_on_a_non_interactive_component_is_rejected() {
    let e = rejects(
        &json!({ "type": "Text", "props": { "value": "hi" }, "handlers": { "onPress": "h1" } }),
    );
    assert_eq!(e.path, "expanded > Text[0]");
    assert!(e.message.contains("takes no handlers"), "{e}");
}

#[test]
fn an_empty_handlers_map_is_fine_anywhere() {
    root(&json!({ "type": "Spacer", "handlers": {} }));
}

#[test]
fn an_unknown_handler_on_an_interactive_component_is_dropped_with_a_warning() {
    let v = ok(
        Slot::Expanded,
        &json!({ "type": "Button", "props": { "label": "Go" }, "handlers": { "onPress": "h1", "onHover": "h2" } }),
    );
    let node = v.root.unwrap();
    assert_eq!(node.handlers.keys().collect::<Vec<_>>(), ["onPress"]);
    assert_eq!(
        v.warnings,
        ["expanded > Button[0]: unknown handler `onHover` dropped"]
    );
}

#[test]
fn a_handler_id_must_be_a_non_blank_string() {
    for id in [json!(" "), json!(7)] {
        let e = rejects(
            &json!({ "type": "Button", "props": { "label": "Go" }, "handlers": { "onPress": id } }),
        );
        assert_eq!(e.path, "expanded > Button[0]");
        assert!(e.message.contains("onPress"), "{e}");
    }
}

// ---- Keys ---------------------------------------------------------------------------------------

fn keyed(key: &str) -> Value {
    json!({ "type": "Spacer", "key": key })
}

#[test]
fn duplicate_sibling_keys_are_rejected_in_dev_mode() {
    let e = err(
        Slot::Expanded,
        &stack(vec![keyed("a"), keyed("b"), keyed("a")]),
        Mode::Dev,
    );
    assert_eq!(e.path, "expanded > Stack[0] > Spacer[2]");
    assert!(e.message.contains("duplicate key `a`"), "{e}");
}

#[test]
fn duplicate_sibling_keys_fall_back_to_the_index_in_production() {
    let v = validate(
        Slot::Expanded,
        &stack(vec![keyed("a"), keyed("a")]).to_string(),
        Mode::Production,
    )
    .unwrap();
    let keys: Vec<_> = v
        .root
        .unwrap()
        .children
        .into_iter()
        .map(|c| c.key)
        .collect();
    assert_eq!(keys, [Some("a".to_owned()), None]);
    assert_eq!(
        v.warnings,
        ["expanded > Stack[0] > Spacer[1]: duplicate key `a`, index used"]
    );
}

#[test]
fn the_same_key_under_different_parents_is_allowed() {
    root(&stack(vec![
        json!({ "type": "Stack", "key": "a", "children": [keyed("x")] }),
        json!({ "type": "Stack", "key": "b", "children": [keyed("x")] }),
    ]));
}

// ---- Slots --------------------------------------------------------------------------------------

#[test]
fn an_expanded_only_component_is_rejected_in_a_compact_slot() {
    let button = json!({ "type": "Button", "props": { "label": "Go" } });
    for (slot, name) in [
        (Slot::CompactLeading, "compactLeading"),
        (Slot::CompactTrailing, "compactTrailing"),
    ] {
        let e = err(slot, &stack(vec![button.clone()]), Mode::Dev);
        assert_eq!(e.path, format!("{name} > Stack[0] > Button[0]"));
        assert!(e.message.contains("expanded"), "{e}");
    }
    ok(Slot::Expanded, &stack(vec![button]));
    ok(Slot::CompactTrailing, &text("fine"));
}

// ---- Limits -------------------------------------------------------------------------------------

#[test]
fn a_tree_may_have_at_most_2000_nodes() {
    assert_eq!(MAX_NODES, 2000);
    let spacers = |n: usize| stack(vec![json!({ "type": "Spacer" }); n]);
    ok(Slot::Expanded, &spacers(1999));
    let e = rejects(&spacers(2000));
    assert!(e.message.contains("2000 nodes"), "{e}");
}

#[test]
fn dropped_nodes_do_not_count_toward_the_limit() {
    let mut children = vec![json!({ "type": "Spacer" }); 1999];
    children.push(json!({ "type": "Chart" }));
    ok(Slot::Expanded, &stack(children));
}

fn nested(depth: usize) -> Value {
    (1..depth).fold(json!({ "type": "Spacer" }), |child, _| stack(vec![child]))
}

#[test]
fn a_tree_may_be_at_most_32_deep() {
    assert_eq!(MAX_DEPTH, 32);
    ok(Slot::Expanded, &nested(32));
    let e = rejects(&nested(33));
    assert!(e.message.contains("32 levels"), "{e}");
}

#[test]
fn the_tree_text_is_limited_to_256_kb() {
    assert_eq!(MAX_TREE_BYTES, 262_144);
    // Pad with JSON whitespace so the size is exact without changing the tree.
    let base = json!({ "type": "Spacer" }).to_string();
    let exact = format!("{base}{}", " ".repeat(MAX_TREE_BYTES - base.len()));
    assert!(validate(Slot::Expanded, &exact, Mode::Dev).is_ok());
    let e = validate(Slot::Expanded, &format!("{exact} "), Mode::Dev).unwrap_err();
    assert_eq!(e.path, "expanded");
    assert!(e.message.contains("262144 bytes"), "{e}");
}

// ---- Children -----------------------------------------------------------------------------------

#[test]
fn only_containers_take_children() {
    for kind in ["Stack", "Overlay", "List", "Pressable"] {
        let node = root(&json!({ "type": kind, "children": [text("a")] }));
        assert_eq!(node.children.len(), 1, "{kind}");
    }
    let e =
        rejects(&json!({ "type": "Text", "props": { "value": "hi" }, "children": [text("a")] }));
    assert_eq!(e.path, "expanded > Text[0]");
    assert!(e.message.contains("`Text` takes no children"), "{e}");
}

#[test]
fn an_empty_children_list_is_fine_anywhere() {
    root(&json!({ "type": "Spacer", "children": [] }));
}

#[test]
fn grow_outside_a_stack_is_allowed_and_has_no_effect_to_check() {
    let tree = json!({ "type": "Overlay", "children": [
        { "type": "Text", "props": { "value": "x", "grow": 1, "padding": 4 } }
    ] });
    let validated = ok(Slot::Expanded, &tree);
    assert!(validated.warnings.is_empty(), "{:?}", validated.warnings);
    let wire = serde_json::to_value(validated.root).unwrap();
    assert_eq!(wire["children"][0]["props"]["grow"], json!(1.0));
}

// ---- The render corpus (spec §17) and box style (T-1110b) ---------------------------------------

const RENDER_CORPUS: &str = include_str!("fixtures/render-corpus.json");

fn render_corpus() -> Vec<Value> {
    serde_json::from_str(RENDER_CORPUS).expect("the corpus is JSON")
}

fn corpus_case(name: &str) -> Value {
    render_corpus()
        .into_iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("{name} is in the corpus"))
}

#[test]
fn every_render_corpus_tree_is_valid_in_its_slot() {
    for case in render_corpus() {
        let slot = *Slot::ALL
            .iter()
            .find(|s| case["slot"] == s.name())
            .expect("a slot");
        // Production: nested-keyed has duplicate keys on purpose.
        let validated = validate(slot, &case["tree"].to_string(), Mode::Production)
            .unwrap_or_else(|e| panic!("{}: {e}", case["name"]));
        let dropped = validated.warnings.iter().find(|w| w.contains("dropped"));
        assert_eq!(dropped, None, "{}", case["name"]);
    }
}

/// `tree` without the box style props, as a core older than them forwards it: it drops a prop it
/// doesn't know (§10.2).
fn without_box_style(mut tree: Value) -> Value {
    if let Some(props) = tree.get_mut("props").and_then(Value::as_object_mut) {
        for prop in [
            "background",
            "radius",
            "borderColor",
            "borderWidth",
            "opacity",
        ] {
            props.remove(prop);
        }
    }
    if let Some(children) = tree.get_mut("children").and_then(Value::as_array_mut) {
        for child in children {
            *child = without_box_style(child.take());
        }
    }
    tree
}

#[test]
fn an_older_core_draws_a_box_card_unstyled_and_laid_out_the_same() {
    let (card, older) = (corpus_case("box-card"), corpus_case("box-older-core"));
    assert_eq!(without_box_style(card["tree"].clone()), older["tree"]);
    // The box style changes no layout, so dropping it keeps every box where it was.
    assert_eq!(card["expect"], older["expect"]);
}

#[test]
fn box_style_props_are_known_on_containers_and_dropped_on_leaves() {
    let v = ok(
        Slot::Expanded,
        &json!({
            "type": "Stack",
            "props": { "background": "red", "radius": 4, "borderWidth": 1, "opacity": 0.5 },
            "children": [{ "type": "Text", "props": { "value": "x", "background": "red", "opacity": 0.5 } }]
        }),
    );
    assert_eq!(
        v.warnings,
        ["expanded > Stack[0] > Text[0].background: unknown prop dropped"]
    );
}

#[test]
fn an_out_of_range_box_style_value_rejects_the_frame() {
    for (props, prop) in [
        (json!({ "opacity": 1.5 }), "opacity"),
        (json!({ "opacity": -0.1 }), "opacity"),
        (json!({ "radius": -1 }), "radius"),
        (json!({ "borderWidth": -1 }), "borderWidth"),
    ] {
        let e = rejects(&json!({ "type": "Overlay", "props": props }));
        assert_eq!(e.prop.as_deref(), Some(prop), "{props}");
    }
    // JSON can't carry NaN or Infinity, and a number too big for f64 is refused with the text.
    for text in [
        r#"{"type":"Stack","props":{"opacity":NaN}}"#,
        r#"{"type":"Stack","props":{"radius":Infinity}}"#,
        r#"{"type":"Stack","props":{"borderWidth":1e400}}"#,
    ] {
        assert!(validate(Slot::Expanded, text, Mode::Dev).is_err(), "{text}");
    }
}

// ---- Pressable (T-1110c) ------------------------------------------------------------------------

fn pressable(handler: &str, children: Vec<Value>) -> Value {
    json!({ "type": "Pressable", "handlers": { "onPress": handler }, "children": children })
}

#[test]
fn a_pressable_holds_any_children_with_or_without_any() {
    let button =
        json!({ "type": "Button", "props": { "label": "Go" }, "handlers": { "onPress": "h3" } });
    let tree = pressable("h1", vec![pressable("h2", vec![text("inner")]), button]);
    let v = ok(Slot::Expanded, &tree);
    assert!(v.warnings.is_empty(), "{:?}", v.warnings);
    let node = v.root.expect("a root");
    assert_eq!(node.handlers["onPress"].as_str(), "h1");
    assert_eq!(node.children[0].handlers["onPress"].as_str(), "h2");
    assert_eq!(node.children[1].handlers["onPress"].as_str(), "h3");
    assert!(root(&pressable("h1", vec![])).children.is_empty());
    assert!(root(&json!({ "type": "Pressable" })).handlers.is_empty());
}

#[test]
fn a_pressable_in_a_compact_slot_rejects_the_frame() {
    for slot in [Slot::CompactLeading, Slot::CompactTrailing] {
        let e = err(
            slot,
            &stack(vec![pressable("h1", vec![text("a")])]),
            Mode::Dev,
        );
        assert_eq!(e.path, format!("{} > Stack[0] > Pressable[0]", slot.name()));
    }
}

#[test]
fn a_core_older_than_pressable_drops_it_with_a_warning() {
    // Such a core knows no `Pressable`: it reads one as any component it doesn't know (§10.2), so
    // the node goes with its children and the plugin falls back on `supports` (§21).
    let tree = stack(vec![text("before"), pressable("h1", vec![text("inside")])]);
    let older = tree.to_string().replace("\"Pressable\"", "\"Unknown\"");
    let v = validate(Slot::Expanded, &older, Mode::Dev).expect("valid");
    assert_eq!(v.root.expect("a root").children.len(), 1);
    assert_eq!(
        v.warnings,
        ["expanded > Stack[0] > Unknown[1]: unknown component `Unknown` dropped"]
    );
}

// ---- Accessibility value (T-1110d) --------------------------------------------------------------

#[test]
fn an_accessibility_value_over_4_kb_rejects_the_frame() {
    let valued =
        |value: String| json!({ "type": "Stack", "props": { "accessibilityValue": value } });
    ok(Slot::Expanded, &valued("é".repeat(2048)));
    let e = rejects(&valued(format!("{}a", "é".repeat(2048))));
    assert_eq!(e.prop.as_deref(), Some("accessibilityValue"));
    assert!(e.message.contains("4096"), "{e}");
}

#[test]
fn an_unknown_accessibility_role_rejects_the_frame_with_its_path() {
    let e = rejects(&stack(vec![
        json!({ "type": "Text", "props": { "value": "x", "accessibilityRole": "switch" } }),
    ]));
    assert_eq!(e.path, "expanded > Stack[0] > Text[0]");
    assert_eq!(e.prop.as_deref(), Some("accessibilityRole"));
}

// ---- Sparkline (T-1110k) ------------------------------------------------------------------------

#[test]
fn a_sparkline_draws_in_every_slot_and_takes_no_children_or_handlers() {
    let line = json!({ "type": "Sparkline", "props": { "values": [1, 3, 2] } });
    for slot in [Slot::CompactLeading, Slot::CompactTrailing, Slot::Expanded] {
        assert!(ok(slot, &stack(vec![line.clone()])).warnings.is_empty());
    }
    let mut parent = line.clone();
    parent["children"] = json!([text("a")]);
    assert!(validate(Slot::Expanded, &parent.to_string(), Mode::Dev).is_err());
    let mut pressed = line;
    pressed["handlers"] = json!({ "onPress": "h1" });
    assert!(validate(Slot::Expanded, &pressed.to_string(), Mode::Dev).is_err());
}

// ---- Text marquee (T-1110l) ---------------------------------------------------------------------

#[test]
fn a_core_older_than_the_marquee_drops_it_and_draws_the_text() {
    // Such a core knows no `marquee`: it drops the prop as unknown (§10.2) and the text stays, cut
    // to the plugin's `lines`, so a plugin checks `ctx.supports("prop.Text.marquee")` (§21).
    let tree = stack(vec![
        json!({ "type": "Text", "props": { "value": "Song", "lines": 1, "unknown": true } }),
    ]);
    let v = ok(Slot::CompactLeading, &tree);
    assert_eq!(v.root.expect("a root").children.len(), 1);
    assert_eq!(
        v.warnings,
        ["compactLeading > Stack[0] > Text[0].unknown: unknown prop dropped"]
    );
    let marquee = stack(vec![
        json!({ "type": "Text", "props": { "value": "Song", "marquee": { "speed": 20 } } }),
    ]);
    assert!(ok(Slot::CompactLeading, &marquee).warnings.is_empty());
}

// ---- Menu (T-1110m) -----------------------------------------------------------------------------

fn item(label: &str, handler: &str) -> Value {
    json!({ "type": "MenuItem", "props": { "label": label }, "handlers": { "onSelect": handler } })
}

fn menu(children: Vec<Value>) -> Value {
    json!({ "type": "Menu", "props": { "label": "More" }, "children": children })
}

#[test]
fn a_menu_holds_menu_items_with_on_select_in_the_expanded_slot() {
    let node = root(&stack(vec![menu(vec![
        item("Copy", "h1"),
        item("Paste", "h2"),
    ])]));
    let menu = &node.children[0];
    assert_eq!(menu.component.name(), "Menu");
    assert_eq!(menu.children.len(), 2);
    assert_eq!(menu.children[1].handlers["onSelect"].as_str(), "h2");
    for slot in [Slot::CompactLeading, Slot::CompactTrailing] {
        let e = err(slot, &menu_tree(), Mode::Dev);
        assert!(
            e.message.contains("only allowed in the expanded slot"),
            "{e}"
        );
    }
}

fn menu_tree() -> Value {
    menu(vec![item("Copy", "h1")])
}

#[test]
fn an_empty_menu_is_valid() {
    let node = root(&menu(vec![]));
    assert!(node.children.is_empty());
}

#[test]
fn a_menu_takes_only_menu_items_so_a_submenu_rejects() {
    for child in [text("a"), menu(vec![item("Copy", "h1")])] {
        let e = rejects(&menu(vec![item("Copy", "h1"), child]));
        assert_eq!(e.path, "expanded > Menu[0]");
        assert!(e.message.contains("takes only `MenuItem` children"), "{e}");
    }
    // An unknown component from a newer SDK is dropped first, as anywhere.
    let node = root(&menu(vec![
        json!({ "type": "MenuSection" }),
        item("Copy", "h1"),
    ]));
    assert_eq!(node.children.len(), 1);
}

#[test]
fn a_menu_item_outside_a_menu_rejects() {
    for tree in [item("Copy", "h1"), stack(vec![item("Copy", "h1")])] {
        let e = rejects(&tree);
        assert!(e.message.contains("only in a `Menu`"), "{e}");
    }
    let e = rejects(&stack(vec![item("Copy", "h1")]));
    assert_eq!(e.path, "expanded > Stack[0] > MenuItem[0]");
}

#[test]
fn a_menu_takes_no_handlers_and_a_menu_item_no_children() {
    let mut pressed = menu_tree();
    pressed["handlers"] = json!({ "onSelect": "h1" });
    assert!(rejects(&pressed).message.contains("takes no handlers"));
    let mut parent = item("Copy", "h1");
    parent["children"] = json!([text("a")]);
    assert!(
        rejects(&menu(vec![parent]))
            .message
            .contains("takes no children")
    );
}
