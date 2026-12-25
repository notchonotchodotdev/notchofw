//! The render-tree model (spec §10.1, §10.5): `NotchoHostKit`'s `RenderTreeTests` that aren't
//! parsing, which the protocol's validator does and tests.

use notcho_hostkit::look::{Border, NotchColor};
use notcho_hostkit::render::{BoxStyle, Identity, Layout, RenderNode, right_to_left};
use notcho_protocol::component::{AccessibilityRole, AccessibilityState, Component};
use notcho_protocol::tree::{Mode, Slot, validate};

/// `node` (JSON) as the expanded slot's tree, as the core forwards it.
fn tree(node: &str) -> RenderNode {
    let root = validate(Slot::Expanded, node, Mode::Production)
        .unwrap()
        .root
        .unwrap();
    RenderNode::new(&root)
}

/// A node of `kind` with `props` (JSON object members).
fn node(kind: &str, props: &str) -> RenderNode {
    tree(&format!(r#"{{"type":"{kind}","props":{{{props}}}}}"#))
}

/// The layout props every component takes (spec §10.6).
const LAYOUT: &str = r#""padding":4,"width":40,"height":20,"minWidth":10,"maxWidth":80,"grow":2"#;

/// Every component, with the props it needs.
const COMPONENTS: [(&str, &str); 17] = [
    ("Stack", ""),
    ("Overlay", ""),
    ("Spacer", ""),
    ("Divider", ""),
    ("Text", r#""value":"a","#),
    ("DateText", r#""style":"clock","#),
    ("Icon", r#""name":"play","#),
    ("Image", r#""src":"a.png","#),
    ("Button", r#""label":"Go","#),
    ("Toggle", r#""value":true,"label":"On","#),
    ("Slider", r#""value":1,"min":0,"max":2,"#),
    ("ProgressBar", ""),
    ("ProgressRing", ""),
    ("TextField", r#""value":"","#),
    ("List", ""),
    ("Pressable", ""),
    ("Menu", r#""label":"More","#),
];

#[test]
fn every_component_reads_the_layout_opacity_and_accessibility_props() {
    for (kind, own) in COMPONENTS {
        let read = node(
            kind,
            &format!(
                r#"{own}{LAYOUT},"opacity":0.5,"accessibilityHidden":true,"accessibilityRole":"tab","accessibilityState":{{"selected":true}},"accessibilityValue":"2 of 3""#
            ),
        );
        assert_eq!(read.component.name(), kind);
        assert_eq!(
            read.layout,
            Layout {
                padding: Some(4.0),
                width: Some(40.0),
                height: Some(20.0),
                min_width: Some(10.0),
                max_width: Some(80.0),
                grow: Some(2.0),
            },
            "{kind}"
        );
        assert_eq!(read.style.opacity, 0.5, "{kind}");
        let a = &read.accessibility;
        assert!(a.hidden, "{kind}");
        assert_eq!(a.role, Some(AccessibilityRole::Tab), "{kind}");
        assert_eq!(a.state.selected, Some(true), "{kind}");
        assert_eq!(a.value.as_deref(), Some("2 of 3"), "{kind}");
    }
}

#[test]
fn a_node_without_props_takes_the_defaults() {
    for (kind, own) in COMPONENTS {
        let read = node(kind, own.trim_end_matches(','));
        assert_eq!(read.layout, Layout::default(), "{kind}");
        assert_eq!(read.style, BoxStyle::default(), "{kind}");
        let a = &read.accessibility;
        assert_eq!(a.label, None, "{kind}");
        assert!(!a.hidden, "{kind}");
        assert_eq!(a.role, None, "{kind}");
        assert_eq!(a.state, AccessibilityState::default(), "{kind}");
        assert_eq!(a.value, None, "{kind}");
        assert!(read.handlers.is_empty(), "{kind}");
        assert!(read.children.is_empty(), "{kind}");
    }
}

/// The interactive components take an `accessibilityLabel`; the core drops it from any other.
#[test]
fn the_controls_read_their_accessibility_label() {
    for (kind, own) in [
        ("Button", r#""label":"Go","#),
        ("Toggle", r#""value":true,"label":"On","#),
        ("Slider", r#""value":1,"min":0,"max":2,"#),
        ("TextField", r#""value":"","#),
        ("Pressable", ""),
        ("Menu", r#""icon":"more-horizontal","#),
    ] {
        let read = node(kind, &format!(r#"{own}"accessibilityLabel":"Start""#));
        assert_eq!(read.accessibility.label.as_deref(), Some("Start"), "{kind}");
    }
}

#[test]
fn handlers_are_read() {
    let button = tree(r#"{"type":"Button","props":{"label":"Go"},"handlers":{"onPress":"1.2"}}"#);
    assert_eq!(button.handlers.len(), 1);
    assert_eq!(button.handlers["onPress"].as_str(), "1.2");
}

/// A container's box style and every component's opacity (spec §10.5), defaults applied.
#[test]
fn box_style_is_read() {
    for kind in ["Stack", "Overlay"] {
        let card = node(
            kind,
            r##""background":"#2C2C2E","radius":12,"borderColor":"orange","borderWidth":2,"opacity":0.9"##,
        );
        assert_eq!(
            card.style,
            BoxStyle {
                background: Some(NotchColor::from(
                    &notcho_protocol::component::Color::parse("#2C2C2E").unwrap()
                )),
                radius: 12.0,
                border: Some(Border {
                    width: 2.0,
                    color: NotchColor::Named("orange".into())
                }),
                opacity: 0.9,
            },
            "{kind}"
        );
        assert!(card.style.clips(), "a rounded box clips its children");
    }
    let plain = node("Overlay", "");
    assert_eq!(
        plain.style,
        BoxStyle {
            background: None,
            radius: 0.0,
            border: None,
            opacity: 1.0
        }
    );
    assert!(!plain.style.clips(), "a square box clips nothing");
    assert_eq!(
        node("Text", r#""value":"a","opacity":0"#).style,
        BoxStyle {
            opacity: 0.0,
            ..BoxStyle::default()
        }
    );
}

#[test]
fn a_border_takes_the_default_colour_or_width() {
    for (props, border) in [
        (
            r#""borderWidth":3"#,
            Some(Border {
                width: 3.0,
                color: BoxStyle::default_border_color(),
            }),
        ),
        (
            r#""borderColor":"white""#,
            Some(Border {
                width: 1.0,
                color: NotchColor::Named("white".into()),
            }),
        ),
        (r#""borderColor":"white","borderWidth":0"#, None),
        (r#""radius":4"#, None),
    ] {
        assert_eq!(node("Stack", props).style.border, border, "{props}");
    }
    assert_eq!(
        BoxStyle::default_border_color(),
        NotchColor::Named("tertiary".into())
    );
}

/// The core has already dropped a repeated key (spec §10.2), so a key names one sibling.
#[test]
fn siblings_are_known_by_key_else_position() {
    let root = tree(
        r#"{"type":"Stack","key":"root","props":{},"children":[{"type":"Divider","props":{}},
            {"type":"Divider","key":"a","props":{}},{"type":"Divider","key":"b","props":{}},
            {"type":"Divider","key":"b","props":{}}]}"#,
    );
    assert_eq!(root.id, Identity::Key("root".into()));
    assert_eq!(
        root.children
            .iter()
            .map(|c| c.id.clone())
            .collect::<Vec<_>>(),
        [
            Identity::Position(0),
            Identity::Key("a".into()),
            Identity::Key("b".into()),
            Identity::Position(3),
        ]
    );
    assert_eq!(node("Divider", "").id, Identity::Position(0));
}

#[test]
fn children_are_read_in_order() {
    let root = tree(
        r#"{"type":"Stack","props":{},"children":[{"type":"Divider","props":{}},
            {"type":"Overlay","props":{},"children":[{"type":"Spacer","props":{}}]}]}"#,
    );
    let names: Vec<_> = root.children.iter().map(|c| c.component.name()).collect();
    assert_eq!(names, ["Divider", "Overlay"]);
    assert!(matches!(
        root.children[1].children[0].component,
        Component::Spacer(_)
    ));
}

/// The core loads each `Image` the frame shows (spec §10.5); the host marks the same ones shown.
#[test]
fn a_tree_lists_its_image_sources_depth_first() {
    let image = |src: &str| format!(r#"{{"type":"Image","props":{{"src":"{src}"}}}}"#);
    let root = tree(&format!(
        r#"{{"type":"Stack","props":{{}},"children":[{},{{"type":"Overlay","props":{{}},"children":[{}]}},{}]}}"#,
        image("a.png"),
        image("https://x.example/b.png"),
        image("a.png")
    ));
    assert_eq!(
        root.image_sources(),
        ["a.png", "https://x.example/b.png", "a.png"]
    );
    assert!(node("Divider", "").image_sources().is_empty());
}

#[test]
fn rows_run_right_to_left_in_right_to_left_languages() {
    for (language, expected) in [
        ("ar", true),
        ("he-IL", true),
        ("fa", true),
        ("ur_PK", true),
        ("iw", true),
        ("az-Arab", true),
        ("en-US", false),
        ("ja", false),
        ("az-Latn", false),
        ("ku", false),
        ("", false),
    ] {
        assert_eq!(right_to_left(Some(language)), expected, "{language}");
    }
}

#[test]
fn no_language_runs_left_to_right() {
    assert!(!right_to_left(None));
}

/// A `MenuItem`, which goes only in a `Menu`, reads the props every component takes too.
#[test]
fn a_menu_item_reads_the_layout_opacity_and_accessibility_props() {
    let menu = tree(&format!(
        r#"{{"type":"Menu","props":{{"label":"More"}},"children":[{{"type":"MenuItem","props":{{"label":"Copy",{LAYOUT},"opacity":0.5,"accessibilityValue":"x"}},"handlers":{{"onSelect":"1"}}}}]}}"#
    ));
    let item = &menu.children[0];
    assert_eq!(item.component.name(), "MenuItem");
    assert_eq!(item.layout.width, Some(40.0));
    assert_eq!(item.style.opacity, 0.5);
    assert_eq!(item.accessibility.value.as_deref(), Some("x"));
    assert_eq!(item.accessibility.label, None);
}
