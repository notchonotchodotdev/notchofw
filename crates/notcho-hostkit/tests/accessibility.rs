//! What a screen reader reads and where Tab goes (spec §19, §15.2): `NotchoHostKit`'s
//! `AccessibilityTests` and `AccessibilityRoleTests`, less the VoiceOver traits.

use notcho_hostkit::accessibility::AccessibilityDescription;
use notcho_hostkit::date_text::TextFormatter;
use notcho_hostkit::render::{Identity, RenderNode};
use notcho_protocol::component::{AccessibilityRole, RelativeUnit, TextFormat};
use notcho_protocol::tree::{Mode, Slot, validate};

struct Fake;

impl TextFormatter for Fake {
    fn format(&self, format: &TextFormat) -> String {
        match format {
            TextFormat::Number { value, .. } => value.to_string(),
            _ => "formatted".into(),
        }
    }

    fn time(&self, at: f64) -> String {
        format!("time {at}")
    }

    fn relative(&self, value: i64, unit: RelativeUnit) -> String {
        format!("{value} {unit:?}")
    }
}

const NOW: f64 = 1_000.0;

/// `node` (JSON) as the expanded slot's tree, as the core forwards it.
fn tree(node: &str) -> RenderNode {
    RenderNode::new(
        &validate(Slot::Expanded, node, Mode::Production)
            .unwrap()
            .root
            .unwrap(),
    )
}

/// A node of `kind` with `props` (JSON object members) and `rest` (more node members).
fn node(kind: &str, props: &str, rest: &str) -> String {
    let rest = if rest.is_empty() {
        String::new()
    } else {
        format!(",{rest}")
    };
    format!(r#"{{"type":"{kind}","props":{{{props}}}{rest}}}"#)
}

fn leaf(kind: &str, props: &str) -> String {
    node(kind, props, "")
}

fn container(kind: &str, props: &str, children: &[String]) -> String {
    node(
        kind,
        props,
        &format!(r#""children":[{}]"#, children.join(",")),
    )
}

fn stack(children: &[String]) -> String {
    container("Stack", "", children)
}

fn spoken(json: &str) -> Option<String> {
    tree(json).spoken_text(&Fake, NOW)
}

// Spoken text.

#[test]
fn an_accessibility_label_is_read_instead_of_the_content() {
    assert_eq!(
        spoken(&leaf(
            "Button",
            r#""label":"Go","accessibilityLabel":"Start""#
        ))
        .as_deref(),
        Some("Start")
    );
    let chip = container(
        "Pressable",
        r#""accessibilityLabel":"All""#,
        &[leaf("Text", r#""value":"A""#)],
    );
    assert_eq!(spoken(&chip).as_deref(), Some("All"));
}

#[test]
fn a_missing_label_falls_back_to_the_text_content() {
    for (json, text) in [
        (leaf("Text", r#""value":"Hi""#), "Hi"),
        (leaf("Text", r#""format":{"number":{"value":3}}"#), "3"),
        (leaf("DateText", r#""date":934100,"style":"timer""#), "1:05"),
        (leaf("Button", r#""label":"Go""#), "Go"),
        (leaf("Toggle", r#""label":"Wi-Fi","value":true"#), "Wi-Fi"),
        (
            leaf("TextField", r#""value":"","placeholder":"Search""#),
            "Search",
        ),
    ] {
        assert_eq!(spoken(&json).as_deref(), Some(text), "{json}");
    }
}

#[test]
fn a_container_reads_its_children_in_tree_order() {
    let compact = stack(&[
        leaf("Text", r#""value":"Focus""#),
        leaf("Icon", r#""name":"timer""#),
        leaf("Text", r#""value":"12 minutes remaining""#),
    ]);
    assert_eq!(
        spoken(&compact).as_deref(),
        Some("Focus, 12 minutes remaining")
    );
}

#[test]
fn an_accessibility_hidden_subtree_is_not_read() {
    assert_eq!(
        spoken(&leaf("Text", r#""value":"Hi","accessibilityHidden":true"#)),
        None
    );
    let hidden = container(
        "Stack",
        r#""accessibilityHidden":true"#,
        &[leaf("Text", r#""value":"A""#)],
    );
    assert_eq!(
        spoken(&stack(&[hidden, leaf("Text", r#""value":"B""#)])).as_deref(),
        Some("B")
    );
}

#[test]
fn a_node_with_nothing_to_read_has_no_text() {
    for json in [
        leaf("Divider", ""),
        leaf("Icon", r#""name":"timer""#),
        // An icon-only button needs its accessibilityLabel.
        leaf("Button", r#""icon":"timer""#),
        leaf("Slider", r#""value":1,"min":0,"max":2"#),
        // The value is read as the field's value.
        leaf("TextField", r#""value":"typed""#),
        stack(&[]),
    ] {
        assert_eq!(spoken(&json), None, "{json}");
    }
}

#[test]
fn the_compact_slots_are_read_as_one_element() {
    let focus = tree(&leaf("Text", r#""value":"Focus""#));
    let left = tree(&leaf("Text", r#""value":"12 minutes remaining""#));
    let icon = tree(&leaf("Icon", r#""name":"timer""#));
    let summary = |leading, trailing| RenderNode::compact_summary(leading, trailing, &Fake, NOW);
    assert_eq!(
        summary(Some(&focus), Some(&left)).as_deref(),
        Some("Focus, 12 minutes remaining")
    );
    assert_eq!(
        summary(None, Some(&left)).as_deref(),
        Some("12 minutes remaining")
    );
    assert_eq!(summary(Some(&focus), Some(&icon)).as_deref(), Some("Focus"));
    assert_eq!(summary(None, None), None);
}

// Role, state and value.

fn described(props: &str) -> Option<AccessibilityDescription> {
    tree(&leaf("Stack", props)).accessibility_description()
}

#[test]
fn a_node_without_role_state_or_value_describes_nothing() {
    assert_eq!(described(""), None);
    assert_eq!(described(r#""accessibilityState":{}"#), None);
}

#[test]
fn the_role_state_and_value_are_read() {
    assert_eq!(
        described(
            r#""accessibilityRole":"tab","accessibilityState":{"selected":true,"disabled":true},"accessibilityValue":"2 of 3""#
        ),
        Some(AccessibilityDescription {
            role: Some(AccessibilityRole::Tab),
            selected: true,
            dimmed: true,
            value: Some("2 of 3".into()),
        })
    );
    assert_eq!(
        described(r#""accessibilityValue":"Half""#),
        Some(AccessibilityDescription {
            role: None,
            selected: false,
            dimmed: false,
            value: Some("Half".into()),
        })
    );
    assert_eq!(
        described(r#""accessibilityState":{"selected":false}"#),
        Some(AccessibilityDescription {
            role: None,
            selected: false,
            dimmed: false,
            value: None,
        })
    );
}

#[test]
fn every_role_is_read() {
    for (name, role) in [
        ("button", AccessibilityRole::Button),
        ("checkbox", AccessibilityRole::Checkbox),
        ("radio", AccessibilityRole::Radio),
        ("tab", AccessibilityRole::Tab),
        ("link", AccessibilityRole::Link),
        ("header", AccessibilityRole::Header),
        ("image", AccessibilityRole::Image),
        ("progressbar", AccessibilityRole::Progressbar),
        ("adjustable", AccessibilityRole::Adjustable),
        ("alert", AccessibilityRole::Alert),
    ] {
        let props = format!(r#""accessibilityRole":"{name}""#);
        assert_eq!(described(&props).unwrap().role, Some(role), "{name}");
    }
}

#[test]
fn checked_is_read_only_on_a_checkbox_or_a_radio() {
    let selected = |role: &str, checked: bool| {
        let props =
            format!(r#""accessibilityRole":"{role}","accessibilityState":{{"checked":{checked}}}"#);
        described(&props).unwrap().selected
    };
    for role in ["checkbox", "radio"] {
        assert!(selected(role, true), "{role}");
        assert!(!selected(role, false), "{role}");
    }
    for role in ["button", "tab", "link"] {
        assert!(!selected(role, true), "{role}");
    }
    assert!(
        !described(r#""accessibilityState":{"checked":true}"#)
            .unwrap()
            .selected,
        "no role"
    );
}

#[test]
fn accessibility_hidden_wins_over_the_role() {
    assert_eq!(
        described(
            r#""accessibilityHidden":true,"accessibilityRole":"button","accessibilityState":{"selected":true},"accessibilityValue":"x""#
        ),
        None
    );
}

/// A control reads its own state, so `disabled` dims only a node that isn't one.
#[test]
fn disabled_dims_a_node_but_a_control_reads_its_own_state() {
    let button = tree(&node(
        "Button",
        r#""label":"Go","accessibilityState":{"disabled":true}"#,
        r#""handlers":{"onPress":"1"}"#,
    ));
    assert!(!button.accessibility_description().unwrap().dimmed);
    assert!(button.is_enabled());
    assert!(
        !described(r#""accessibilityState":{"disabled":false}"#)
            .unwrap()
            .dimmed
    );
}

#[test]
fn the_controls_take_input() {
    for (json, control) in [
        (leaf("Button", r#""label":"Go""#), true),
        (leaf("Toggle", r#""label":"T","value":true"#), true),
        (leaf("Slider", r#""value":1,"min":0,"max":2"#), true),
        (leaf("TextField", r#""value":"""#), true),
        (leaf("Pressable", ""), true),
        (leaf("Menu", r#""label":"More""#), true),
        (leaf("Text", r#""value":"x""#), false),
        (stack(&[]), false),
    ] {
        assert_eq!(tree(&json).is_control(), control, "{json}");
    }
}

/// A control with a handler takes input, unless it is a disabled `Pressable`.
#[test]
fn a_control_is_enabled_by_its_handler() {
    let press = r#""handlers":{"onPress":"1"}"#;
    assert!(tree(&node("Pressable", "", press)).is_enabled());
    assert!(!tree(&node("Pressable", r#""disabled":true"#, press)).is_enabled());
    assert!(!tree(&leaf("Pressable", "")).is_enabled());
    assert!(!tree(&leaf("Button", r#""label":"Go""#)).is_enabled());
}

// Focus order.

const PRESS: &str = r#""handlers":{"onPress":"1"}"#;
const CHANGE: &str = r#""handlers":{"onChange":"2"}"#;

fn key(k: &str) -> Identity {
    Identity::Key(k.into())
}

fn at(p: usize) -> Identity {
    Identity::Position(p)
}

#[test]
fn focus_moves_between_enabled_visible_controls_in_tree_order() {
    let hidden = container(
        "Stack",
        r#""accessibilityHidden":true"#,
        &[node("Button", r#""label":"H""#, PRESS)],
    );
    let disabled = node("Pressable", r#""disabled":true"#, PRESS);
    let panel = tree(&stack(&[
        leaf("Text", r#""value":"Title""#),
        leaf("Button", r#""label":"Off""#),
        stack(&[
            node("Toggle", r#""label":"T","value":true"#, CHANGE),
            hidden,
        ]),
        node(
            "Button",
            r#""label":"Go""#,
            &format!(r#""key":"go",{PRESS}"#),
        ),
        node("Slider", r#""value":1,"min":0,"max":2"#, CHANGE),
        node("TextField", r#""value":"""#, CHANGE),
        disabled,
        container("Pressable", "", &[node("Button", r#""label":"In""#, PRESS)])
            .replace(r#""children""#, &format!(r#"{PRESS},"children""#)),
    ]));
    assert_eq!(
        panel.focus_order(),
        [
            vec![at(2), at(0)],
            vec![key("go")],
            vec![at(4)],
            vec![at(5)],
            vec![at(7)],
            vec![at(7), at(0)],
        ],
        "a Pressable before what it holds"
    );
    assert_eq!(
        tree(&node("Button", r#""label":"Go""#, PRESS)).focus_order(),
        [Vec::<Identity>::new()],
        "the root itself"
    );
}

#[test]
fn tab_wraps_around_the_controls_and_shift_tab_goes_back() {
    let button = node("Button", r#""label":"B""#, PRESS);
    let panel = tree(&stack(&[
        button.clone(),
        leaf("Text", r#""value":"x""#),
        button.clone(),
    ]));
    let (first, last) = (vec![at(0)], vec![at(2)]);
    let next = |current: Option<&[Identity]>, backward| panel.next_focus(current, backward);
    assert_eq!(next(None, false), Some(first.clone()));
    assert_eq!(next(Some(&first), false), Some(last.clone()));
    assert_eq!(next(Some(&last), false), Some(first.clone()));
    assert_eq!(next(None, true), Some(last.clone()));
    assert_eq!(next(Some(&last), true), Some(first.clone()));
    assert_eq!(next(Some(&first), true), Some(last.clone()));
    let gone = [key("gone")];
    assert_eq!(
        next(Some(&gone), false),
        Some(first.clone()),
        "focus on a control the tree dropped starts over"
    );
    assert_eq!(next(Some(&gone), true), Some(last.clone()));
    assert_eq!(
        tree(&leaf("Text", r#""value":"x""#)).next_focus(None, false),
        None
    );
    let three = tree(&stack(&[button.clone(), button.clone(), button]));
    assert_eq!(three.next_focus(Some(&[at(1)]), true), Some(vec![at(0)]));
    assert_eq!(three.next_focus(Some(&[at(1)]), false), Some(vec![at(2)]));
}

// Menu (T-1110m).

const SELECT: &str = r#""handlers":{"onSelect":"3"}"#;

fn menu(items: &[String]) -> String {
    container("Menu", r#""label":"More""#, items)
}

#[test]
fn a_menu_reads_its_label_and_each_item_its_own() {
    let panel = tree(&menu(&[node("MenuItem", r#""label":"Copy""#, SELECT)]));
    assert_eq!(panel.spoken_text(&Fake, NOW).as_deref(), Some("More"));
    assert_eq!(
        panel.children[0].spoken_text(&Fake, NOW).as_deref(),
        Some("Copy")
    );
    let icon = tree(&leaf(
        "Menu",
        r#""icon":"more-horizontal","accessibilityLabel":"Actions""#,
    ));
    assert_eq!(icon.spoken_text(&Fake, NOW).as_deref(), Some("Actions"));
}

/// A menu opens while it has an item to choose: one with `onSelect` that isn't disabled. Its items
/// are in its popup, not the panel's Tab order.
#[test]
fn a_menu_is_enabled_by_an_item_that_can_be_chosen() {
    let item = |props: &str, rest: &str| node("MenuItem", props, rest);
    assert!(tree(&menu(&[item(r#""label":"A""#, SELECT)])).is_enabled());
    assert!(!tree(&menu(&[])).is_enabled(), "an empty menu");
    assert!(!tree(&menu(&[item(r#""label":"A""#, "")])).is_enabled());
    assert!(!tree(&menu(&[item(r#""label":"A","disabled":true"#, SELECT)])).is_enabled());
    let panel = tree(&stack(&[
        menu(&[item(r#""label":"A""#, SELECT)]),
        menu(&[]),
    ]));
    assert!(!panel.children[0].children[0].is_control());
    assert!(panel.children[0].children[0].is_enabled());
    assert_eq!(panel.focus_order(), [vec![at(0)]]);
}
