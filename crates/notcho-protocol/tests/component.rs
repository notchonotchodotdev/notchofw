//! Component registry (spec §10.4, §10.5): typed props parsed from a plugin's JSON.

use notcho_protocol::component::{
    Align, AnimationHint, ButtonVariant, Color, Component, DateLength, DateStyle, Direction,
    HandlerId, IconName, ImageFit, ImageSrc, Justify, Marquee, MenuItemProps, MenuProps, Notation,
    NumberStyle, OverlayAlign, ProgressBarProps, ProgressRingProps, RelativeUnit, SparklineKind,
    SparklineProps, TextFormat, TextStyle, TextWeight,
};
use serde_json::{Value, json};

fn parse(kind: &str, props: Value) -> Component {
    Component::parse(kind, props)
        .unwrap_or_else(|e| panic!("{kind} should parse: {e}"))
        .component
}

fn rejects(kind: &str, props: Value) -> String {
    match Component::parse(kind, props.clone()) {
        Ok(c) => panic!("{kind} {props} should be rejected, got {c:?}"),
        Err(e) => e.to_string(),
    }
}

// ---- Every component, with defaults ------------------------------------------------------------

#[test]
fn every_component_parses_with_only_its_required_props() {
    let cases = [
        ("Stack", json!({})),
        ("Overlay", json!({})),
        ("Spacer", json!({})),
        ("Divider", json!({})),
        ("Text", json!({ "value": "hi" })),
        ("DateText", json!({ "style": "clock" })),
        ("Icon", json!({ "name": "timer" })),
        ("Image", json!({ "src": "img/a.png" })),
        ("Button", json!({ "label": "Go" })),
        ("Toggle", json!({ "value": true, "label": "Wi-Fi" })),
        ("Slider", json!({ "value": 0.5, "min": 0, "max": 1 })),
        ("ProgressBar", json!({ "value": 0.25 })),
        ("ProgressRing", json!({ "value": 0.25 })),
        ("TextField", json!({ "value": "" })),
        ("List", json!({})),
        ("Pressable", json!({})),
        ("Sparkline", json!({ "values": [] })),
        ("Menu", json!({ "label": "More" })),
        ("MenuItem", json!({ "label": "Copy" })),
    ];
    assert_eq!(
        cases.len(),
        Component::NAMES.len(),
        "one case per component"
    );
    for (kind, props) in cases {
        let c = parse(kind, props);
        assert_eq!(c.name(), kind);
        assert!(Component::NAMES.contains(&kind));
    }
}

#[test]
fn defaults_are_applied() {
    let Component::Stack(s) = parse("Stack", json!({})) else {
        unreachable!()
    };
    assert_eq!(
        (s.direction, s.spacing, s.align, s.justify),
        (Direction::Column, 0.0, Align::Start, Justify::Start)
    );
    assert!(!s.accessibility_hidden);
    let Component::Overlay(o) = parse("Overlay", json!({})) else {
        unreachable!()
    };
    assert_eq!(o.align, OverlayAlign::Center);
    let Component::Text(t) = parse("Text", json!({ "value": "hi" })) else {
        unreachable!()
    };
    assert_eq!(
        (t.style, t.weight, t.color, t.lines),
        (TextStyle::Body, TextWeight::Regular, None, None)
    );
    let Component::Icon(i) = parse("Icon", json!({ "name": "timer" })) else {
        unreachable!()
    };
    assert_eq!((i.size, i.color), (16.0, None));
    let Component::Image(i) = parse("Image", json!({ "src": "a.png" })) else {
        unreachable!()
    };
    assert_eq!(
        (i.width, i.height, i.fit, i.radius),
        (None, None, ImageFit::Contain, 0.0)
    );
    let Component::Button(b) = parse("Button", json!({ "icon": "play" })) else {
        unreachable!()
    };
    assert_eq!((b.variant, b.label), (ButtonVariant::Secondary, None));
    let Component::DateText(d) = parse("DateText", json!({ "style": "clock" })) else {
        unreachable!()
    };
    assert_eq!((d.date, d.counts_down), (None, false));
    let Component::ProgressRing(r) = parse("ProgressRing", json!({})) else {
        unreachable!()
    };
    assert_eq!((r.value, r.size, r.line_width), (None, 20.0, 3.0));
    let Component::Slider(s) = parse("Slider", json!({ "value": 1, "min": 0, "max": 2 })) else {
        unreachable!()
    };
    assert_eq!(s.step, None);
}

#[test]
fn all_props_are_read_in_camel_case() {
    let Component::Stack(s) = parse(
        "Stack",
        json!({ "direction": "row", "spacing": 8, "align": "stretch", "justify": "between", "accessibilityHidden": true }),
    ) else {
        unreachable!()
    };
    assert_eq!(
        (
            s.direction,
            s.spacing,
            s.align,
            s.justify,
            s.accessibility_hidden
        ),
        (Direction::Row, 8.0, Align::Stretch, Justify::Between, true)
    );
    let Component::Spacer(s) = parse("Spacer", json!({ "minLength": 4 })) else {
        unreachable!()
    };
    assert_eq!(s.min_length, Some(4.0));
    let Component::Text(t) = parse(
        "Text",
        json!({ "value": "x", "style": "caption", "color": "orange", "lines": 2, "weight": "bold" }),
    ) else {
        unreachable!()
    };
    assert_eq!(
        (
            t.value.as_deref(),
            t.style,
            t.weight,
            t.lines.map(u32::from)
        ),
        (Some("x"), TextStyle::Caption, TextWeight::Bold, Some(2))
    );
    assert_eq!(t.color, Some(Color::Named("orange".into())));
    let Component::DateText(d) = parse(
        "DateText",
        json!({ "date": 1_766_400_000_000_i64, "style": "timer", "countsDown": true }),
    ) else {
        unreachable!()
    };
    assert_eq!(
        (d.date, d.style, d.counts_down),
        (Some(1_766_400_000_000), DateStyle::Timer, true)
    );
    let Component::Image(i) = parse(
        "Image",
        json!({ "src": "https://example.com/a.png", "width": 20, "height": 10, "fit": "cover", "radius": 4 }),
    ) else {
        unreachable!()
    };
    assert_eq!(
        (i.src, i.width, i.height, i.fit, i.radius),
        (
            ImageSrc::Remote("https://example.com/a.png".into()),
            Some(20.0),
            Some(10.0),
            ImageFit::Cover,
            4.0
        )
    );
    let Component::Button(b) = parse(
        "Button",
        json!({ "label": "Go", "icon": "play", "variant": "destructive", "accessibilityLabel": "Start" }),
    ) else {
        unreachable!()
    };
    assert_eq!(
        (
            b.label.as_deref(),
            b.icon.as_ref().map(IconName::as_str),
            b.variant,
            b.accessibility_label.as_deref()
        ),
        (
            Some("Go"),
            Some("play"),
            ButtonVariant::Destructive,
            Some("Start")
        )
    );
    let Component::Toggle(t) = parse("Toggle", json!({ "value": false, "label": "x" })) else {
        unreachable!()
    };
    assert_eq!((t.value, t.label.as_str()), (false, "x"));
    let Component::Slider(s) = parse(
        "Slider",
        json!({ "value": 3, "min": 1, "max": 5, "step": 0.5 }),
    ) else {
        unreachable!()
    };
    assert_eq!((s.value, s.min, s.max, s.step), (3.0, 1.0, 5.0, Some(0.5)));
    let Component::ProgressRing(r) = parse(
        "ProgressRing",
        json!({ "value": 1, "size": 30, "lineWidth": 4, "color": "#fff" }),
    ) else {
        unreachable!()
    };
    assert_eq!(
        (r.value, r.size, r.line_width, r.color),
        (Some(1.0), 30.0, 4.0, Some(Color::Hex("#fff".into())))
    );
    let Component::TextField(f) =
        parse("TextField", json!({ "value": "a", "placeholder": "Name" }))
    else {
        unreachable!()
    };
    assert_eq!(
        (f.value.as_str(), f.placeholder.as_deref()),
        ("a", Some("Name"))
    );
    let Component::ProgressBar(p) = parse("ProgressBar", json!({ "value": 0, "color": "accent" }))
    else {
        unreachable!()
    };
    assert_eq!(
        (p.value, p.color),
        (Some(0.0), Some(Color::Named("accent".into())))
    );
}

// ---- Unknown components, props and enum values ---------------------------------------------------

#[test]
fn an_unknown_component_is_rejected() {
    let e = rejects("Marquee", json!({}));
    assert!(e.contains("Marquee"), "{e}");
}

#[test]
fn an_unknown_prop_is_skipped_and_reported() {
    // A newer SDK may send props this version doesn't know (§10.2): keep the node, list the prop.
    let parsed = Component::parse(
        "Text",
        json!({ "value": "x", "colour": "red", "shadow": { "x": 1 } }),
    )
    .unwrap();
    assert_eq!(parsed.unknown_props, ["colour", "shadow"]);
    let Component::Text(t) = parsed.component else {
        unreachable!()
    };
    assert_eq!(t.value.as_deref(), Some("x"));
    assert!(
        Component::parse("Divider", json!({}))
            .unwrap()
            .unknown_props
            .is_empty()
    );
}

#[test]
fn props_must_be_an_object() {
    rejects("Divider", json!(null));
    rejects("Divider", json!([]));
}

#[test]
fn each_enum_prop_rejects_an_unknown_value() {
    let cases = [
        ("Stack", json!({ "direction": "diagonal" })),
        ("Stack", json!({ "align": "middle" })),
        ("Stack", json!({ "justify": "around" })),
        ("Overlay", json!({ "align": "middle" })),
        ("Text", json!({ "value": "x", "style": "huge" })),
        ("Text", json!({ "value": "x", "weight": "black" })),
        ("DateText", json!({ "style": "calendar" })),
        ("Image", json!({ "src": "a.png", "fit": "stretch" })),
        ("Button", json!({ "label": "x", "variant": "link" })),
        ("Text", json!({ "value": "x", "style": "Body" })),
    ];
    for (kind, props) in cases {
        let e = rejects(kind, props.clone());
        assert!(e.contains("unknown variant"), "{kind} {props}: {e}");
    }
}

#[test]
fn every_enum_value_is_accepted() {
    for v in ["row", "column"] {
        parse("Stack", json!({ "direction": v }));
    }
    for v in ["start", "center", "end", "stretch"] {
        parse("Stack", json!({ "align": v }));
    }
    for v in ["start", "center", "end", "between"] {
        parse("Stack", json!({ "justify": v }));
    }
    for v in [
        "topStart",
        "top",
        "topEnd",
        "start",
        "center",
        "end",
        "bottomStart",
        "bottom",
        "bottomEnd",
    ] {
        parse("Overlay", json!({ "align": v }));
    }
    for v in [
        "largeTitle",
        "title",
        "headline",
        "body",
        "callout",
        "subheadline",
        "footnote",
        "caption",
    ] {
        parse("Text", json!({ "value": "x", "style": v }));
    }
    for v in ["regular", "medium", "semibold", "bold"] {
        parse("Text", json!({ "value": "x", "weight": v }));
    }
    for v in ["clock", "time", "timer", "relative"] {
        parse("DateText", json!({ "style": v, "date": 0 }));
    }
    for v in ["contain", "cover"] {
        parse("Image", json!({ "src": "a.png", "fit": v }));
    }
    for v in ["primary", "secondary", "plain", "destructive"] {
        parse("Button", json!({ "label": "x", "variant": v }));
    }
}

#[test]
fn a_wrong_type_is_rejected() {
    rejects("Text", json!({ "value": 5 }));
    rejects("Toggle", json!({ "value": "yes", "label": "x" }));
    rejects("Stack", json!({ "spacing": "8" }));
}

#[test]
fn required_props_are_required() {
    rejects("Text", json!({}));
    rejects("Icon", json!({}));
    rejects("Image", json!({}));
    rejects("DateText", json!({}));
    rejects("Toggle", json!({ "value": true }));
    rejects("Slider", json!({ "value": 0, "min": 0 }));
    rejects("TextField", json!({}));
}

// ---- Numbers ----------------------------------------------------------------------------------------

#[test]
fn progress_value_is_between_zero_and_one_or_left_out() {
    // Left out, not `null`, is indeterminate (§10.5, §10.2): `null` is refused as for every number.
    for v in [
        json!(-0.01),
        json!(1.01),
        json!(-1),
        json!(2),
        json!(null),
        json!("0.5"),
    ] {
        let e = rejects("ProgressBar", json!({ "value": v }));
        assert!(e.starts_with("ProgressBar.value"), "{v}: {e}");
        rejects("ProgressRing", json!({ "value": v }));
    }
    for (v, want) in [(json!(0), Some(0.0)), (json!(1), Some(1.0))] {
        let Component::ProgressBar(p) = parse("ProgressBar", json!({ "value": v })) else {
            unreachable!()
        };
        assert_eq!(p.value, want);
    }
    for kind in ["ProgressBar", "ProgressRing"] {
        let c = parse(kind, json!({}));
        let (Component::ProgressBar(ProgressBarProps { value, .. })
        | Component::ProgressRing(ProgressRingProps { value, .. })) = &c
        else {
            unreachable!()
        };
        assert_eq!(*value, None, "{kind}: a missing value is indeterminate");
        let wire = serde_json::to_value(&c).unwrap();
        assert!(
            wire["props"].get("value").is_none(),
            "{kind} sends no value: {wire}"
        );
    }
}

#[test]
fn slider_range_and_step_are_checked() {
    let slider = |value: f64, min: f64, max: f64, step: Option<f64>| {
        let mut p = json!({ "value": value, "min": min, "max": max });
        if let Some(s) = step {
            p["step"] = json!(s);
        }
        Component::parse("Slider", p)
    };
    assert!(
        slider(5.0, 10.0, 0.0, None)
            .unwrap_err()
            .to_string()
            .contains("min"),
        "min > max"
    );
    assert!(
        slider(5.0, 5.0, 5.0, None).is_err(),
        "min == max is an empty range"
    );
    assert!(
        slider(0.5, 0.0, 1.0, Some(0.0))
            .unwrap_err()
            .to_string()
            .contains("step")
    );
    assert!(slider(0.5, 0.0, 1.0, Some(-0.1)).is_err());
    assert!(
        slider(-0.1, 0.0, 1.0, None)
            .unwrap_err()
            .to_string()
            .contains("value")
    );
    assert!(slider(1.1, 0.0, 1.0, None).is_err());
    assert!(slider(0.0, 0.0, 1.0, Some(0.1)).is_ok(), "value at min");
    assert!(slider(1.0, 0.0, 1.0, None).is_ok(), "value at max");
    assert!(slider(-5.0, -10.0, -1.0, None).is_ok(), "a negative range");
}

#[test]
fn lengths_must_be_finite_and_not_negative() {
    rejects("Stack", json!({ "spacing": -1 }));
    rejects("Spacer", json!({ "minLength": -1 }));
    rejects("Image", json!({ "src": "a.png", "radius": -1 }));
    rejects("Image", json!({ "src": "a.png", "width": 0 }));
    rejects("Image", json!({ "src": "a.png", "height": -3 }));
    rejects("Icon", json!({ "name": "timer", "size": 0 }));
    rejects("ProgressRing", json!({ "size": 0 }));
    rejects("ProgressRing", json!({ "lineWidth": 0 }));
    // JSON has no NaN or Infinity: serde_json writes them as null, which is not a number.
    rejects("Stack", json!({ "spacing": f64::INFINITY }));
    parse("Stack", json!({ "spacing": 0 }));
    parse("Spacer", json!({ "minLength": 0 }));
}

#[test]
fn text_lines_is_a_positive_integer() {
    rejects("Text", json!({ "value": "x", "lines": 0 }));
    rejects("Text", json!({ "value": "x", "lines": 1.5 }));
    rejects("Text", json!({ "value": "x", "lines": -1 }));
    parse("Text", json!({ "value": "x", "lines": 1 }));
}

// ---- Colours ----------------------------------------------------------------------------------------

#[test]
fn hex_colours() {
    for ok in ["#fff", "#FFF", "#a1b2c3", "#A1B2C3", "#a1b2c3d4"] {
        let c = Color::parse(ok);
        assert!(matches!(c, Ok(Color::Hex(ref h)) if h == ok), "{ok}: {c:?}");
    }
    for bad in [
        "fff",
        "a1b2c3",
        "#000F",
        "#ggg",
        "#12345z",
        "#12",
        "#12345",
        "#1234567",
        "#123456789",
        "#",
        "",
        " #fff",
        "#fff ",
    ] {
        assert!(Color::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn named_colours() {
    for name in Color::NAMES {
        assert_eq!(Color::parse(name), Ok(Color::Named((*name).into())));
    }
    for bad in ["Orange", "grey", "transparent", "rebeccapurple"] {
        assert!(Color::parse(bad).is_err(), "{bad}");
    }
    let e = rejects("Text", json!({ "value": "x", "color": "fff" }));
    assert!(e.contains("colour"), "{e}");
}

// ---- Icons ------------------------------------------------------------------------------------------

#[test]
fn icon_names_come_from_the_curated_set() {
    assert!(IconName::NAMES.len() >= 100, "about 100 icons");
    let mut sorted = IconName::NAMES.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), IconName::NAMES.len(), "no duplicates");
    for name in IconName::NAMES {
        assert!(
            name.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "{name} is kebab-case"
        );
        assert_eq!(
            IconName::parse(name).map(|n| n.as_str().to_owned()),
            Ok((*name).to_owned())
        );
    }
    for bad in ["Timer", "rocket-ship", "", "timer "] {
        assert!(IconName::parse(bad).is_err(), "{bad:?}");
    }
    let e = rejects("Icon", json!({ "name": "unicorn" }));
    assert!(e.contains("unicorn"), "{e}");
    rejects("Button", json!({ "icon": "unicorn" }));
}

// ---- Images -----------------------------------------------------------------------------------------

#[test]
fn image_src_is_a_package_path_or_an_https_url() {
    for ok in [
        "a.png",
        "img/a.png",
        "img/sub/a.webp",
        "./a.png",
        "a..b.png",
    ] {
        assert_eq!(
            ImageSrc::parse(ok),
            Ok(ImageSrc::Package(ok.into())),
            "{ok}"
        );
    }
    assert_eq!(
        ImageSrc::parse("https://cdn.example.com/x.png"),
        Ok(ImageSrc::Remote("https://cdn.example.com/x.png".into()))
    );
    for bad in [
        "",
        "..",
        "../a.png",
        "img/../../a.png",
        "img/..",
        "/abs/a.png",
        "\\abs\\a.png",
        "img\\..\\a.png",
        "C:\\a.png",
        "c:/a.png",
        "http://example.com/a.png",
        "data:image/png;base64,AAAA",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "HTTPS://example.com/a.png",
        "https://",
        "//example.com/a.png",
    ] {
        assert!(ImageSrc::parse(bad).is_err(), "{bad:?}");
    }
    let e = rejects("Image", json!({ "src": "../secret.png" }));
    assert!(e.contains("src"), "{e}");
}

// ---- Cross-prop rules -------------------------------------------------------------------------------

#[test]
fn date_text_needs_a_date_unless_it_is_a_clock() {
    for style in ["time", "timer", "relative"] {
        let e = rejects("DateText", json!({ "style": style }));
        assert!(e.contains("date"), "{style}: {e}");
    }
    parse("DateText", json!({ "style": "clock" }));
    rejects("DateText", json!({ "style": "time", "date": 1.5 }));
}

#[test]
fn button_needs_a_label_or_an_icon() {
    let e = rejects("Button", json!({}));
    assert!(e.contains("label"), "{e}");
    parse("Button", json!({ "icon": "play" }));
}

#[test]
fn handler_ids_must_not_be_blank() {
    assert!(HandlerId::try_from(String::new()).is_err());
    assert!(HandlerId::try_from(" ".to_owned()).is_err());
    let id = HandlerId::try_from("h7".to_owned()).unwrap();
    assert_eq!(id.as_str(), "h7");
    assert_eq!(serde_json::to_value(&id).unwrap(), json!("h7"));
    assert!(serde_json::from_value::<HandlerId>(json!("")).is_err());
}

#[test]
fn handlers_live_on_the_node_and_only_interactive_components_take_them() {
    let expected = [
        ("Button", &["onPress"][..]),
        ("Toggle", &["onChange"][..]),
        ("Slider", &["onChange", "onCommit"][..]),
        ("TextField", &["onChange", "onSubmit"][..]),
        ("Pressable", &["onPress"][..]),
        ("MenuItem", &["onSelect"][..]),
    ];
    for name in Component::NAMES {
        let want = expected
            .iter()
            .find(|(n, _)| n == name)
            .map_or(&[][..], |(_, h)| *h);
        assert_eq!(Component::handler_names(name), want, "{name}");
    }
    assert!(Component::handler_names("Marquee").is_empty());
    // A handler written as a prop is not a prop: it is skipped and reported.
    let parsed = Component::parse("Button", json!({ "label": "x", "onPress": "h1" })).unwrap();
    assert_eq!(parsed.unknown_props, ["onPress"]);
}

// ---- Slots and accessibility ------------------------------------------------------------------------

#[test]
fn expanded_only_components() {
    let expanded_only = [
        "Divider",
        "Button",
        "Toggle",
        "Slider",
        "TextField",
        "List",
        "Pressable",
        "Menu",
        "MenuItem",
    ];
    for name in Component::NAMES {
        assert_eq!(
            Component::is_expanded_only(name),
            expanded_only.contains(name),
            "{name}"
        );
    }
    assert!(!Component::is_expanded_only("Marquee"));
}

#[test]
fn accessibility_label_only_on_interactive_components() {
    for (kind, props) in [
        ("Button", json!({ "label": "x" })),
        ("Toggle", json!({ "value": true, "label": "x" })),
        ("Slider", json!({ "value": 0, "min": 0, "max": 1 })),
        ("TextField", json!({ "value": "" })),
        ("Pressable", json!({})),
        ("Menu", json!({ "icon": "more-horizontal" })),
    ] {
        let mut p = props;
        p["accessibilityLabel"] = json!("label");
        p["accessibilityHidden"] = json!(true);
        parse(kind, p);
    }
    let parsed =
        Component::parse("Text", json!({ "value": "x", "accessibilityLabel": "y" })).unwrap();
    assert_eq!(
        parsed.unknown_props,
        ["accessibilityLabel"],
        "not interactive, so not a Text prop"
    );
    for name in Component::NAMES {
        let mut p = required(name);
        p["accessibilityHidden"] = json!(true);
        assert!(parse(name, p).accessibility_hidden(), "{name}");
    }
}

#[test]
fn components_round_trip_through_json() {
    let cases = [
        ("Text", json!({ "value": "x", "color": "orange" })),
        ("Text", json!({ "value": "x", "color": "#a1b2c3" })),
        ("Icon", json!({ "name": "timer" })),
        ("Image", json!({ "src": "img/a.png" })),
        ("Image", json!({ "src": "https://example.com/a.png" })),
        ("Button", json!({ "icon": "play" })),
        ("Stack", json!({ "direction": "row", "spacing": 4 })),
        ("Overlay", json!({ "align": "bottomEnd" })),
        ("Spacer", json!({ "minLength": 2 })),
        ("Divider", json!({})),
        ("DateText", json!({ "date": 5, "style": "relative" })),
        ("Toggle", json!({ "value": true, "label": "x" })),
        (
            "Slider",
            json!({ "value": 1, "min": 0, "max": 2, "step": 1 }),
        ),
        ("ProgressBar", json!({})),
        ("ProgressRing", json!({ "value": 0.5 })),
        ("TextField", json!({ "value": "", "placeholder": "p" })),
        ("List", json!({ "accessibilityHidden": true })),
        (
            "Pressable",
            json!({ "disabled": true, "accessibilityLabel": "Focus" }),
        ),
        (
            "Sparkline",
            json!({ "values": [1, 2.5], "kind": "bar", "min": 0, "max": 3, "fill": true }),
        ),
        (
            "Menu",
            json!({ "icon": "more-horizontal", "accessibilityLabel": "More" }),
        ),
        (
            "MenuItem",
            json!({ "label": "Delete", "icon": "trash", "destructive": true, "disabled": true }),
        ),
    ];
    assert!(
        cases
            .iter()
            .map(|(k, _)| *k)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            == Component::NAMES.len()
    );
    for (kind, props) in cases {
        let c = parse(kind, props);
        let wire = serde_json::to_value(&c).unwrap();
        assert_eq!(wire["type"], kind);
        assert_eq!(
            Component::parse(kind, wire["props"].clone())
                .unwrap()
                .component,
            c,
            "{kind}"
        );
    }
}

// ---- Which prop an error is about ---------------------------------------------------------------

#[test]
fn an_error_names_the_prop_it_is_about() {
    let prop = |kind: &str, props: Value| Component::parse(kind, props).unwrap_err().prop;
    assert_eq!(
        prop("Text", json!({ "value": 5 })).as_deref(),
        Some("value")
    );
    assert_eq!(
        prop("Image", json!({ "src": "a.png", "width": -1 })).as_deref(),
        Some("width")
    );
    assert_eq!(
        prop("DateText", json!({ "style": "time" })).as_deref(),
        Some("date")
    );
    assert_eq!(prop("Button", json!({})).as_deref(), Some("label"));
    let slider = |v: f64, step: f64| json!({ "value": v, "min": 0, "max": 1, "step": step });
    assert_eq!(
        prop("Slider", json!({ "value": 0, "min": 1, "max": 0 })).as_deref(),
        Some("min")
    );
    assert_eq!(prop("Slider", slider(0.5, 0.0)).as_deref(), Some("step"));
    assert_eq!(prop("Slider", slider(2.0, 0.1)).as_deref(), Some("value"));
    assert_eq!(prop("Text", json!({})).as_deref(), Some("value"));
    // No single prop to blame.
    assert_eq!(prop("Text", json!([])), None);
    assert_eq!(prop("Chart", json!({})), None);
}

#[test]
fn an_error_with_a_prop_shows_it_after_the_component() {
    let e = Component::parse("Text", json!({ "value": 5 })).unwrap_err();
    assert!(e.to_string().starts_with("Text.value: "), "{e}");
    let e = Component::parse("Text", json!([])).unwrap_err();
    assert!(e.to_string().starts_with("Text: "), "{e}");
}

#[test]
fn only_stack_overlay_list_pressable_and_menu_take_children() {
    let containers: Vec<_> = Component::NAMES
        .iter()
        .filter(|n| Component::takes_children(n))
        .collect();
    assert_eq!(
        containers,
        [&"Stack", &"Overlay", &"List", &"Pressable", &"Menu"]
    );
    assert!(!Component::takes_children("Chart"));
}

// ---- Layout (§10.6) -----------------------------------------------------------------------------

const LAYOUT: [&str; 6] = ["padding", "width", "height", "minWidth", "maxWidth", "grow"];

/// The least props `name` parses with.
fn required(name: &str) -> Value {
    match name {
        "Text" => json!({ "value": "x" }),
        "DateText" => json!({ "style": "clock" }),
        "Icon" => json!({ "name": "timer" }),
        "Image" => json!({ "src": "a.png" }),
        "Button" => json!({ "label": "x" }),
        "Toggle" => json!({ "value": true, "label": "x" }),
        "Slider" => json!({ "value": 0, "min": 0, "max": 1 }),
        "TextField" => json!({ "value": "" }),
        "Sparkline" => json!({ "values": [1] }),
        "Menu" | "MenuItem" => json!({ "label": "x" }),
        _ => json!({}),
    }
}

#[test]
fn every_component_takes_the_layout_props() {
    for name in Component::NAMES {
        let mut props = required(name);
        for (i, prop) in LAYOUT.iter().enumerate() {
            props[prop] = json!(i + 1);
        }
        let parsed = Component::parse(name, props.clone())
            .unwrap_or_else(|e| panic!("{name} should take layout props: {e}"));
        assert!(
            parsed.unknown_props.is_empty(),
            "{name}: {:?}",
            parsed.unknown_props
        );
        let wire = serde_json::to_value(&parsed.component).unwrap();
        for prop in LAYOUT {
            assert_eq!(
                wire["props"][prop].as_f64(),
                props[prop].as_f64(),
                "{name}.{prop}"
            );
        }
    }
}

#[test]
fn a_tree_from_an_older_sdk_without_layout_props_still_parses_and_sends_none() {
    for name in Component::NAMES {
        let wire = serde_json::to_value(parse(name, required(name))).unwrap();
        for prop in LAYOUT {
            assert!(wire["props"].get(prop).is_none(), "{name}.{prop}");
        }
    }
}

#[test]
fn layout_props_may_be_zero_but_not_negative_or_not_a_number() {
    for prop in LAYOUT {
        let mut zero = json!({});
        zero[prop] = json!(0);
        let wire = serde_json::to_value(parse("Stack", zero)).unwrap();
        assert_eq!(wire["props"][prop], json!(0.0), "{prop}");
        for bad in [json!(-1), json!(-0.5), json!("NaN"), json!(null)] {
            let mut props = json!({});
            props[prop] = bad.clone();
            let e = Component::parse("Stack", props).unwrap_err();
            assert_eq!(e.prop.as_deref(), Some(prop), "{prop} = {bad}");
        }
    }
}

#[test]
fn min_width_must_not_exceed_max_width() {
    parse(
        "Text",
        json!({ "value": "x", "minWidth": 40, "maxWidth": 40 }),
    );
    parse("Text", json!({ "value": "x", "minWidth": 400 }));
    parse("Text", json!({ "value": "x", "maxWidth": 4 }));
    let e = Component::parse(
        "Text",
        json!({ "value": "x", "minWidth": 41, "maxWidth": 40 }),
    )
    .unwrap_err();
    assert_eq!(e.prop.as_deref(), Some("minWidth"));
    assert!(e.message.contains("41") && e.message.contains("40"), "{e}");
}

#[test]
fn an_image_size_must_still_be_above_zero() {
    for prop in ["width", "height"] {
        let mut props = json!({ "src": "a.png" });
        props[prop] = json!(0);
        assert_eq!(
            Component::parse("Image", props)
                .unwrap_err()
                .prop
                .as_deref(),
            Some(prop)
        );
    }
}

// ---- Formatted text (host-formatted, §10.5) -------------------------------------------------------

fn formatted(format: Value) -> TextFormat {
    let Component::Text(t) = parse("Text", json!({ "format": format })) else {
        unreachable!()
    };
    assert_eq!(t.value, None, "a formatted Text has no value");
    t.format.expect("format kept")
}

#[test]
fn text_takes_a_number_date_or_relative_format_for_the_host_to_render() {
    assert_eq!(
        formatted(json!({ "number": { "value": 1234.5 } })),
        TextFormat::Number {
            value: 1234.5,
            style: NumberStyle::Decimal,
            currency: None,
            minimum_fraction_digits: None,
            maximum_fraction_digits: None,
            notation: Notation::Standard,
        }
    );
    assert_eq!(
        formatted(json!({ "date": { "value": 0 } })),
        TextFormat::Date {
            value: 0,
            date_style: None,
            time_style: None
        }
    );
    assert_eq!(
        formatted(json!({ "relative": { "value": -3, "unit": "day" } })),
        TextFormat::Relative {
            value: -3.0,
            unit: RelativeUnit::Day
        }
    );
}

#[test]
fn every_format_option_is_read_in_camel_case() {
    assert_eq!(
        formatted(
            json!({ "number": { "value": 0.25, "style": "currency", "currency": "EUR",
            "minimumFractionDigits": 1, "maximumFractionDigits": 2, "notation": "compact" } })
        ),
        TextFormat::Number {
            value: 0.25,
            style: NumberStyle::Currency,
            currency: Some("EUR".into()),
            minimum_fraction_digits: Some(1),
            maximum_fraction_digits: Some(2),
            notation: Notation::Compact,
        }
    );
    assert_eq!(
        formatted(json!({ "date": { "value": 1, "dateStyle": "full", "timeStyle": "short" } })),
        TextFormat::Date {
            value: 1,
            date_style: Some(DateLength::Full),
            time_style: Some(DateLength::Short)
        }
    );
    for style in ["decimal", "percent"] {
        formatted(json!({ "number": { "value": 1, "style": style } }));
    }
    for length in ["full", "long", "medium", "short"] {
        formatted(json!({ "date": { "value": 1, "dateStyle": length } }));
    }
    for unit in ["second", "minute", "hour", "day", "week", "month", "year"] {
        formatted(json!({ "relative": { "value": 1, "unit": unit } }));
    }
}

#[test]
fn text_needs_a_value_or_a_format_but_not_both() {
    let e = rejects("Text", json!({}));
    assert!(e.contains("value or a format"), "{e}");
    let both = json!({ "value": "x", "format": { "number": { "value": 1 } } });
    let e = rejects("Text", both);
    assert!(e.contains("not both"), "{e}");
}

#[test]
fn very_large_and_tiny_numbers_are_formatted_not_refused() {
    for value in [1e21, -1e300, f64::MAX, 5e-324, 0.0] {
        let TextFormat::Number { value: got, .. } =
            formatted(json!({ "number": { "value": value } }))
        else {
            unreachable!()
        };
        assert_eq!(got, value);
    }
}

#[test]
fn an_invalid_date_is_refused() {
    // JavaScript dates span ±8.64e15 ms around the epoch; anything else is an invalid date.
    for ok in [8_640_000_000_000_000_i64, -8_640_000_000_000_000] {
        formatted(json!({ "date": { "value": ok } }));
    }
    for bad in [
        json!(8_640_000_000_000_001_i64),
        json!(-8_640_000_000_000_001_i64),
        json!(1.5),
        json!("2026-01-01"),
        json!(null),
    ] {
        let e = rejects("Text", json!({ "format": { "date": { "value": bad } } }));
        assert!(e.starts_with("Text.format"), "{e}");
    }
}

#[test]
fn format_options_are_checked() {
    let number = |extra: Value| {
        let mut number = json!({ "value": 1 });
        number
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        Component::parse("Text", json!({ "format": { "number": number } }))
    };
    for bad in [
        json!({ "style": "currency" }),
        json!({ "currency": "EUR" }),
        json!({ "style": "currency", "currency": "eur" }),
        json!({ "style": "currency", "currency": "EURO" }),
        json!({ "maximumFractionDigits": 21 }),
        json!({ "minimumFractionDigits": -1 }),
        json!({ "minimumFractionDigits": 3, "maximumFractionDigits": 2 }),
        json!({ "notation": "scientific" }),
        json!({ "style": "unit" }),
    ] {
        let Err(e) = number(bad.clone()) else {
            panic!("{bad} should be refused")
        };
        assert_eq!(
            e.prop.as_deref().map(|p| p.starts_with("format")),
            Some(true),
            "{e}"
        );
    }
    for ok in [
        json!({ "maximumFractionDigits": 20, "minimumFractionDigits": 20 }),
        json!({ "minimumFractionDigits": 0, "maximumFractionDigits": 0 }),
        json!({ "style": "currency", "currency": "JPY" }),
    ] {
        assert!(number(ok.clone()).is_ok(), "{ok}");
    }
    rejects("Text", json!({ "format": { "relative": { "value": 1 } } }));
    rejects(
        "Text",
        json!({ "format": { "relative": { "value": 1, "unit": "days" } } }),
    );
    rejects(
        "Text",
        json!({ "format": { "date": { "value": 1, "dateStyle": "tiny" } } }),
    );
    rejects("Text", json!({ "format": { "currency": { "value": 1 } } }));
    rejects("Text", json!({ "format": { "value": 1 } }));
}

#[test]
fn formatted_text_keeps_its_text_props_and_round_trips() {
    let props = json!({
        "format": { "relative": { "value": 2, "unit": "hour" } },
        "style": "caption",
        "weight": "bold"
    });
    let text = parse("Text", props);
    let Component::Text(t) = &text else {
        unreachable!()
    };
    assert_eq!((t.style, t.weight), (TextStyle::Caption, TextWeight::Bold));
    let wire = serde_json::to_value(&text).unwrap();
    assert_eq!(
        wire["props"]["format"],
        json!({ "relative": { "value": 2.0, "unit": "hour" } })
    );
    assert!(wire["props"].get("value").is_none(), "no value on the wire");
    assert_eq!(serde_json::from_value::<Component>(wire).unwrap(), text);
}

#[test]
fn an_unknown_format_option_is_skipped_and_reported() {
    let parsed = Component::parse(
        "Text",
        json!({ "format": { "number": { "value": 1, "unitDisplay": "long" } } }),
    )
    .unwrap();
    let [unknown] = parsed.unknown_props.as_slice() else {
        panic!("one unknown option: {:?}", parsed.unknown_props)
    };
    // serde_ignored writes an enum variant as `?`.
    assert_eq!(unknown, "format.?.unitDisplay");
}

#[test]
fn a_relative_value_over_a_trillion_units_is_refused() {
    for ok in [1e12, -1e12, 0.5, 0.0] {
        let TextFormat::Relative { value, .. } =
            formatted(json!({ "relative": { "value": ok, "unit": "day" } }))
        else {
            unreachable!()
        };
        assert_eq!(value, ok);
    }
    for bad in [
        json!(1.000_000_000_1e12),
        json!(-1e300),
        json!("3"),
        json!(null),
    ] {
        let e = rejects(
            "Text",
            json!({ "format": { "relative": { "value": bad, "unit": "day" } } }),
        );
        assert!(e.starts_with("Text.format"), "{e}");
    }
}

#[test]
fn a_date_text_outside_javascripts_dates_is_refused() {
    for ok in [8_640_000_000_000_000_i64, -8_640_000_000_000_000] {
        let Component::DateText(d) = parse("DateText", json!({ "style": "timer", "date": ok }))
        else {
            unreachable!()
        };
        assert_eq!(d.date, Some(ok));
    }
    for bad in [8_640_000_000_000_001_i64, -8_640_000_000_000_001] {
        let e = rejects("DateText", json!({ "style": "timer", "date": bad }));
        assert!(e.starts_with("DateText.date"), "{e}");
    }
}

// ---- Tints (T-1712) -----------------------------------------------------------------------------

#[test]
fn button_and_slider_take_a_tint_colour() {
    let Component::Button(b) = parse(
        "Button",
        json!({ "label": "Start", "variant": "primary", "color": "#FFB547" }),
    ) else {
        unreachable!()
    };
    assert_eq!(b.color, Some(Color::Hex("#FFB547".into())));
    let Component::Slider(s) = parse(
        "Slider",
        json!({ "value": 1, "min": 0, "max": 2, "color": "mint" }),
    ) else {
        unreachable!()
    };
    assert_eq!(s.color, Some(Color::Named("mint".into())));
    // Left out: the variant's own colour, the system accent for a primary button.
    let Component::Button(b) = parse("Button", json!({ "label": "x" })) else {
        unreachable!()
    };
    assert_eq!(b.color, None);
    let Component::Slider(s) = parse("Slider", json!({ "value": 0, "min": 0, "max": 1 })) else {
        unreachable!()
    };
    assert_eq!(s.color, None);
}

#[test]
fn a_tint_is_checked_like_every_colour() {
    for (kind, mut props) in [
        ("Button", json!({ "label": "x" })),
        ("Slider", json!({ "value": 0, "min": 0, "max": 1 })),
    ] {
        for bad in [
            json!("fff"),
            json!("transparent"),
            json!("#12345"),
            json!(3),
        ] {
            props["color"] = bad.clone();
            let e = rejects(kind, props.clone());
            assert!(e.starts_with(&format!("{kind}.color")), "{kind} {bad}: {e}");
        }
    }
}

#[test]
fn a_tint_round_trips_and_is_left_out_when_absent() {
    for (kind, props) in [
        ("Button", json!({ "label": "x", "color": "orange" })),
        (
            "Slider",
            json!({ "value": 0, "min": 0, "max": 1, "color": "#a1b2c3" }),
        ),
    ] {
        let c = parse(kind, props.clone());
        let wire = serde_json::to_value(&c).unwrap();
        assert_eq!(wire["props"]["color"], props["color"], "{kind}");
    }
    let wire = serde_json::to_value(parse("Button", json!({ "label": "x" }))).unwrap();
    assert!(wire["props"].get("color").is_none());
}

// ---- Text styling for DateText, tabular digits (T-1713) -----------------------------------------

#[test]
fn date_text_takes_texts_style_weight_and_colour() {
    let Component::DateText(d) = parse(
        "DateText",
        json!({ "style": "timer", "date": 0, "textStyle": "largeTitle", "weight": "semibold", "color": "#6EE7A0", "tabularDigits": false }),
    ) else {
        unreachable!()
    };
    assert_eq!(
        (d.text_style, d.weight, d.color, d.tabular_digits),
        (
            TextStyle::LargeTitle,
            TextWeight::Semibold,
            Some(Color::Hex("#6EE7A0".into())),
            false
        )
    );
}

#[test]
fn date_text_defaults_to_body_regular_primary_and_tabular_digits() {
    let Component::DateText(d) = parse("DateText", json!({ "style": "clock" })) else {
        unreachable!()
    };
    // Tabular by default: a ticking time shouldn't jitter as its digits change.
    assert_eq!(
        (d.text_style, d.weight, d.color, d.tabular_digits),
        (TextStyle::Body, TextWeight::Regular, None, true)
    );
}

#[test]
fn text_may_ask_for_tabular_digits() {
    let Component::Text(t) = parse("Text", json!({ "value": "12:00" })) else {
        unreachable!()
    };
    assert!(!t.tabular_digits, "proportional by default");
    let Component::Text(t) = parse("Text", json!({ "value": "12:00", "tabularDigits": true }))
    else {
        unreachable!()
    };
    assert!(t.tabular_digits);
}

#[test]
fn date_text_styling_is_checked() {
    let date = |extra: Value| {
        let mut props = json!({ "style": "clock" });
        props
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        props
    };
    for (extra, prop) in [
        (json!({ "textStyle": "display" }), "textStyle"),
        (json!({ "weight": "black" }), "weight"),
        (json!({ "color": "fff" }), "color"),
        (json!({ "tabularDigits": "yes" }), "tabularDigits"),
    ] {
        let e = rejects("DateText", date(extra.clone()));
        assert!(e.starts_with(&format!("DateText.{prop}")), "{extra}: {e}");
    }
    let e = rejects("Text", json!({ "value": "x", "tabularDigits": 1 }));
    assert!(e.starts_with("Text.tabularDigits"), "{e}");
}

#[test]
fn date_text_styling_round_trips() {
    for (kind, props) in [
        (
            "DateText",
            json!({ "style": "timer", "date": 9, "textStyle": "title", "weight": "bold", "color": "red", "tabularDigits": false }),
        ),
        ("Text", json!({ "value": "1", "tabularDigits": true })),
    ] {
        let c = parse(kind, props);
        let wire = serde_json::to_value(&c).unwrap();
        assert_eq!(
            Component::parse(kind, wire["props"].clone())
                .unwrap()
                .component,
            c,
            "{kind}"
        );
    }
}

// ---- Circles (T-1714) ---------------------------------------------------------------------------

#[test]
fn the_icon_set_has_an_outlined_and_a_filled_circle() {
    let symbols = |name: &str| {
        IconName::SYMBOLS
            .iter()
            .find(|(n, _, _)| *n == name)
            .map(|(_, sf, lucide)| (*sf, *lucide))
    };
    assert_eq!(symbols("circle"), Some(("circle", "circle")));
    assert_eq!(symbols("circle-filled"), Some(("circle.fill", "circle")));
    parse("Icon", json!({ "name": "circle-filled", "size": 8 }));
    parse(
        "Button",
        json!({ "icon": "circle", "accessibilityLabel": "Dot" }),
    );
}

// ---- Box style (T-1110b) ------------------------------------------------------------------------

/// The cases with only their required props, one per component.
fn every_component() -> Vec<(&'static str, Value)> {
    vec![
        ("Stack", json!({})),
        ("Overlay", json!({})),
        ("Spacer", json!({})),
        ("Divider", json!({})),
        ("Text", json!({ "value": "hi" })),
        ("DateText", json!({ "style": "clock" })),
        ("Icon", json!({ "name": "timer" })),
        ("Image", json!({ "src": "img/a.png" })),
        ("Button", json!({ "label": "Go" })),
        ("Toggle", json!({ "value": true, "label": "Wi-Fi" })),
        ("Slider", json!({ "value": 0.5, "min": 0, "max": 1 })),
        ("ProgressBar", json!({ "value": 0.25 })),
        ("ProgressRing", json!({ "value": 0.25 })),
        ("TextField", json!({ "value": "" })),
        ("List", json!({})),
        ("Pressable", json!({})),
        ("Sparkline", json!({ "values": [1] })),
        ("Menu", json!({ "label": "More" })),
        ("MenuItem", json!({ "label": "Copy" })),
    ]
}

#[test]
fn stack_and_overlay_take_box_style_props() {
    let style = json!({
        "background": "#1C1C1E", "radius": 12, "borderColor": "white", "borderWidth": 1.5
    });
    let Component::Stack(s) = parse("Stack", style.clone()) else {
        unreachable!()
    };
    assert_eq!(s.background, Some(Color::Hex("#1C1C1E".into())));
    assert_eq!(s.radius, Some(12.0));
    assert_eq!(s.border_color, Some(Color::Named("white".into())));
    assert_eq!(s.border_width, Some(1.5));
    let Component::Overlay(o) = parse("Overlay", style) else {
        unreachable!()
    };
    assert_eq!(
        (o.background, o.radius, o.border_color, o.border_width),
        (
            Some(Color::Hex("#1C1C1E".into())),
            Some(12.0),
            Some(Color::Named("white".into())),
            Some(1.5)
        )
    );
    // Left out: no background, square corners, no border.
    let Component::Stack(s) = parse("Stack", json!({})) else {
        unreachable!()
    };
    assert_eq!(
        (s.background, s.radius, s.border_color, s.border_width),
        (None, None, None, None)
    );
    // A border width alone is allowed: the host draws it in the default border colour.
    let Component::Overlay(o) = parse("Overlay", json!({ "borderWidth": 2 })) else {
        unreachable!()
    };
    assert_eq!((o.border_color, o.border_width), (None, Some(2.0)));
    // A radius above half the side is allowed: the host draws a capsule.
    parse("Stack", json!({ "height": 16, "radius": 1000 }));
    // Zero is allowed for both lengths.
    parse("Stack", json!({ "radius": 0, "borderWidth": 0 }));
}

#[test]
fn box_lengths_must_be_zero_or_more() {
    for kind in ["Stack", "Overlay"] {
        for prop in ["radius", "borderWidth"] {
            for bad in [json!(-1), json!(-0.5), json!("4"), json!(null)] {
                let e = rejects(kind, json!({ prop: bad }));
                assert!(
                    e.starts_with(&format!("{kind}.{prop}")),
                    "{kind} {bad}: {e}"
                );
            }
        }
    }
}

#[test]
fn box_colours_are_checked_like_every_colour() {
    for kind in ["Stack", "Overlay"] {
        for prop in ["background", "borderColor"] {
            for bad in [
                json!("fff"),
                json!("transparent"),
                json!("#12345"),
                json!(3),
            ] {
                let e = rejects(kind, json!({ prop: bad }));
                assert!(
                    e.starts_with(&format!("{kind}.{prop}")),
                    "{kind} {bad}: {e}"
                );
            }
        }
    }
}

#[test]
fn every_component_takes_an_opacity_from_0_to_1() {
    for (kind, mut props) in every_component() {
        for ok in [0.0, 0.5, 1.0] {
            props["opacity"] = json!(ok);
            let wire = serde_json::to_value(parse(kind, props.clone())).unwrap();
            assert_eq!(wire["props"]["opacity"], json!(ok), "{kind}");
        }
        for bad in [json!(-0.01), json!(1.01), json!(2), json!("1"), json!(null)] {
            props["opacity"] = bad.clone();
            let e = rejects(kind, props.clone());
            assert!(
                e.starts_with(&format!("{kind}.opacity")),
                "{kind} {bad}: {e}"
            );
        }
    }
}

#[test]
fn box_style_round_trips_and_is_left_out_when_absent() {
    let props = json!({
        "background": "red", "radius": 8.0, "borderColor": "#FFF", "borderWidth": 1.0, "opacity": 0.4
    });
    for kind in ["Stack", "Overlay"] {
        let wire = serde_json::to_value(parse(kind, props.clone())).unwrap();
        assert_eq!(wire["props"], {
            let mut want = wire["props"].clone();
            want.as_object_mut()
                .unwrap()
                .extend(props.as_object().unwrap().clone());
            want
        });
        let plain = serde_json::to_value(parse(kind, json!({}))).unwrap();
        for prop in [
            "background",
            "radius",
            "borderColor",
            "borderWidth",
            "opacity",
        ] {
            assert!(plain["props"].get(prop).is_none(), "{kind}.{prop}");
        }
    }
}

#[test]
fn box_style_props_on_a_leaf_are_unknown_and_dropped() {
    // Only `Stack` and `Overlay` draw a box (§10.5); a leaf's are dropped with a warning (§10.2).
    let parsed = Component::parse(
        "Text",
        json!({ "value": "x", "background": "red", "radius": 4, "borderWidth": 1 }),
    )
    .unwrap();
    assert_eq!(
        parsed.unknown_props,
        ["background", "borderWidth", "radius"]
    );
}

// ---- Pressable (T-1110c) ------------------------------------------------------------------------

#[test]
fn pressable_is_enabled_unless_disabled_and_takes_a_label() {
    let Component::Pressable(p) = parse("Pressable", json!({})) else {
        unreachable!()
    };
    assert_eq!((p.disabled, p.accessibility_label), (false, None));
    let Component::Pressable(p) = parse(
        "Pressable",
        json!({ "disabled": true, "accessibilityLabel": "Focus" }),
    ) else {
        unreachable!()
    };
    assert_eq!(
        (p.disabled, p.accessibility_label.as_deref()),
        (true, Some("Focus"))
    );
    rejects("Pressable", json!({ "disabled": "yes" }));
}

#[test]
fn pressable_draws_no_box_style_of_its_own() {
    // Its look is its children's: a Stack inside carries the box style (§10.5).
    let parsed =
        Component::parse("Pressable", json!({ "background": "red", "radius": 4 })).unwrap();
    assert_eq!(parsed.unknown_props, ["background", "radius"]);
}

// ---- Accessibility role, state and value (T-1110d) ----------------------------------------------

const ROLES: [&str; 10] = [
    "button",
    "checkbox",
    "radio",
    "tab",
    "link",
    "header",
    "image",
    "progressbar",
    "adjustable",
    "alert",
];

#[test]
fn every_component_takes_a_role_a_state_and_a_value() {
    for (kind, mut props) in every_component() {
        for role in ROLES {
            props["accessibilityRole"] = json!(role);
            props["accessibilityState"] =
                json!({ "selected": true, "checked": false, "disabled": true });
            props["accessibilityValue"] = json!("3 of 5");
            let parsed = Component::parse(kind, props.clone()).unwrap();
            assert!(parsed.unknown_props.is_empty(), "{kind}: {parsed:?}");
            let wire = serde_json::to_value(parsed.component).unwrap();
            for prop in [
                "accessibilityRole",
                "accessibilityState",
                "accessibilityValue",
            ] {
                assert_eq!(wire["props"][prop], props[prop], "{kind}.{prop}");
            }
        }
    }
}

#[test]
fn accessibility_props_are_left_out_when_absent_and_state_keys_are_optional() {
    for (kind, props) in every_component() {
        let wire = serde_json::to_value(parse(kind, props)).unwrap();
        for prop in [
            "accessibilityRole",
            "accessibilityState",
            "accessibilityValue",
        ] {
            assert!(wire["props"].get(prop).is_none(), "{kind}.{prop}");
        }
    }
    let empty = serde_json::to_value(parse("Stack", json!({ "accessibilityState": {} }))).unwrap();
    assert!(empty["props"].get("accessibilityState").is_none());
    for state in [
        json!({ "selected": false }),
        json!({ "checked": true }),
        json!({ "disabled": false }),
    ] {
        let wire = serde_json::to_value(parse(
            "Stack",
            json!({ "accessibilityState": state.clone() }),
        ))
        .unwrap();
        assert_eq!(wire["props"]["accessibilityState"], state);
    }
}

#[test]
fn an_unknown_role_rejects_the_frame() {
    // An unknown value for a known prop is invalid, not dropped (§10.2).
    for bad in [json!("switch"), json!("Button"), json!(""), json!(3)] {
        let e = rejects("Stack", json!({ "accessibilityRole": bad }));
        assert!(e.starts_with("Stack.accessibilityRole"), "{bad}: {e}");
    }
}

#[test]
fn a_state_must_hold_booleans() {
    for key in ["selected", "checked", "disabled"] {
        for bad in [json!("true"), json!(1)] {
            let e = rejects(
                "Text",
                json!({ "value": "x", "accessibilityState": { key: bad } }),
            );
            assert!(
                e.starts_with(&format!("Text.accessibilityState.{key}")),
                "{key} {bad}: {e}"
            );
        }
    }
    for bad in [json!(true), json!("selected"), json!(null)] {
        let e = rejects("Stack", json!({ "accessibilityState": bad }));
        assert!(e.starts_with("Stack.accessibilityState"), "{bad}: {e}");
    }
    rejects("Stack", json!({ "accessibilityValue": 3 }));
}

#[test]
fn checked_on_a_role_other_than_checkbox_or_radio_is_allowed() {
    // The hosts ignore it (§19); the core keeps it, so the plugin isn't refused for it.
    for role in ["button", "tab", "link"] {
        parse(
            "Pressable",
            json!({ "accessibilityRole": role, "accessibilityState": { "checked": true } }),
        );
    }
    parse(
        "Text",
        json!({ "value": "x", "accessibilityState": { "checked": true } }),
    );
}

#[test]
fn an_unknown_state_key_is_dropped_with_a_warning() {
    let parsed = Component::parse(
        "Stack",
        json!({ "accessibilityState": { "expanded": true, "selected": true } }),
    )
    .unwrap();
    assert_eq!(parsed.unknown_props, ["accessibilityState.expanded"]);
}

// ---- Sparkline (T-1110k) ------------------------------------------------------------------------

fn sparkline(props: Value) -> SparklineProps {
    let Component::Sparkline(s) = parse("Sparkline", props) else {
        unreachable!()
    };
    s
}

#[test]
fn a_sparkline_defaults_to_a_line_of_its_values_own_range() {
    let s = sparkline(json!({ "values": [3, 1, 2] }));
    assert_eq!(s.values, [3.0, 1.0, 2.0]);
    assert_eq!(s.kind, SparklineKind::Line);
    assert_eq!((s.line_width, s.fill), (1.5, false));
    assert_eq!((s.min, s.max, s.color), (None, None, None));
    let s = sparkline(
        json!({ "values": [1], "kind": "bar", "color": "green", "lineWidth": 2,
        "fill": true, "min": -1, "max": 1 }),
    );
    assert_eq!(s.kind, SparklineKind::Bar);
    assert_eq!(
        (s.line_width, s.fill, s.min, s.max),
        (2.0, true, Some(-1.0), Some(1.0))
    );
}

#[test]
fn a_sparkline_takes_no_value_one_or_all_equal() {
    // Each draws: nothing, a flat line, a flat line at the middle (§10.5).
    assert!(sparkline(json!({ "values": [] })).values.is_empty());
    assert_eq!(sparkline(json!({ "values": [7] })).values, [7.0]);
    assert_eq!(sparkline(json!({ "values": [2, 2, 2] })).values, [2.0; 3]);
}

#[test]
fn a_sparkline_takes_at_most_256_values() {
    sparkline(json!({ "values": vec![0; 256] }));
    let e = rejects("Sparkline", json!({ "values": vec![0; 257] }));
    assert!(e.starts_with("Sparkline.values: "), "{e}");
    assert!(e.contains("at most 256"), "{e}");
}

#[test]
fn a_sparkline_value_that_is_not_a_number_rejects() {
    // JavaScript's `JSON.stringify` sends NaN and Infinity as `null`.
    for values in [json!([1, null]), json!([1, "2"]), json!(3)] {
        let e = rejects("Sparkline", json!({ "values": values }));
        assert!(e.starts_with("Sparkline.values"), "{e}");
    }
    rejects("Sparkline", json!({}));
}

#[test]
fn a_sparkline_range_needs_min_below_max() {
    for (min, max) in [(1, 1), (2, 1)] {
        let e = rejects(
            "Sparkline",
            json!({ "values": [1], "min": min, "max": max }),
        );
        assert!(e.starts_with("Sparkline.min: "), "{e}");
    }
    // One bound alone is checked against nothing: the values give the other.
    sparkline(json!({ "values": [1], "min": 5 }));
    sparkline(json!({ "values": [1], "max": -5 }));
}

#[test]
fn a_sparkline_rejects_an_unknown_kind_and_a_line_width_not_above_zero() {
    assert!(
        rejects("Sparkline", json!({ "values": [], "kind": "pie" })).contains("unknown variant")
    );
    for width in [0.0, -1.0] {
        rejects("Sparkline", json!({ "values": [], "lineWidth": width }));
    }
    rejects("Sparkline", json!({ "values": [], "fill": "yes" }));
    rejects("Sparkline", json!({ "values": [], "color": "beige" }));
}

// ---- Text marquee (T-1110l) ---------------------------------------------------------------------

fn marquee(value: Value) -> Option<Marquee> {
    let Component::Text(t) = parse(
        "Text",
        json!({ "value": "A long song title", "marquee": value }),
    ) else {
        unreachable!()
    };
    t.marquee
}

#[test]
fn a_text_scrolls_only_when_it_asks_to() {
    let Component::Text(t) = parse("Text", json!({ "value": "x" })) else {
        unreachable!()
    };
    assert_eq!(t.marquee, None);
    assert_eq!(marquee(json!(false)), None);
}

#[test]
fn a_marquee_is_true_or_its_speed_and_delay() {
    let defaults = Marquee {
        speed: 30.0,
        delay: 1.5,
    };
    assert_eq!(marquee(json!(true)), Some(defaults));
    assert_eq!(marquee(json!({})), Some(defaults));
    assert_eq!(
        marquee(json!({ "speed": 60, "delay": 0 })),
        Some(Marquee {
            speed: 60.0,
            delay: 0.0
        })
    );
}

#[test]
fn a_marquee_speed_is_above_zero_and_its_delay_not_below() {
    for value in [
        json!({ "speed": 0 }),
        json!({ "speed": -1 }),
        json!({ "delay": -1 }),
        json!({ "speed": "fast" }),
        json!("yes"),
        json!(1),
        json!(null),
    ] {
        let e = rejects("Text", json!({ "value": "x", "marquee": value }));
        assert!(e.starts_with("Text.marquee"), "{value}: {e}");
    }
}

#[test]
fn a_marquee_round_trips_as_its_options_and_is_left_out_when_off() {
    for value in [json!(true), json!({ "speed": 10, "delay": 2 })] {
        let c = parse("Text", json!({ "value": "x", "marquee": value }));
        let wire = serde_json::to_value(&c).unwrap();
        assert_eq!(parse("Text", wire["props"].clone()), c);
    }
    let wire =
        serde_json::to_value(parse("Text", json!({ "value": "x", "marquee": false }))).unwrap();
    assert!(wire["props"].get("marquee").is_none());
}

#[test]
fn only_text_takes_a_marquee() {
    let parsed =
        Component::parse("DateText", json!({ "style": "clock", "marquee": true })).unwrap();
    assert_eq!(parsed.unknown_props, ["marquee"]);
}

// ---- Animation hint (T-1110n) -------------------------------------------------------------------

#[test]
fn stack_and_icon_take_an_animation_none_by_default() {
    let Component::Stack(s) = parse("Stack", json!({})) else {
        unreachable!()
    };
    assert_eq!(s.animation, AnimationHint::None);
    for (value, want) in [
        ("none", AnimationHint::None),
        ("shimmer", AnimationHint::Shimmer),
        ("pulse", AnimationHint::Pulse),
    ] {
        let Component::Stack(s) = parse("Stack", json!({ "animation": value })) else {
            unreachable!()
        };
        assert_eq!(s.animation, want);
        let Component::Icon(i) = parse(
            "Icon",
            json!({ "name": "circle-filled", "animation": value }),
        ) else {
            unreachable!()
        };
        assert_eq!(i.animation, want);
    }
}

#[test]
fn an_animation_this_version_does_not_know_rejects_the_frame() {
    // A newer SDK's animation: the plugin checks `ctx.supports()` before it sends one (§10.2).
    for (kind, props) in [
        ("Stack", json!({ "animation": "bounce" })),
        ("Icon", json!({ "name": "timer", "animation": "spin" })),
        ("Stack", json!({ "animation": true })),
    ] {
        let e = rejects(kind, props);
        assert!(e.starts_with(&format!("{kind}.animation")), "{e}");
    }
}

#[test]
fn only_stack_and_icon_take_an_animation() {
    for (kind, mut props) in every_component() {
        if kind == "Stack" || kind == "Icon" {
            continue;
        }
        props["animation"] = json!("pulse");
        let parsed = Component::parse(kind, props).unwrap();
        assert_eq!(parsed.unknown_props, ["animation"], "{kind}");
    }
}

#[test]
fn an_animation_round_trips_and_none_is_left_out() {
    let c = parse("Icon", json!({ "name": "timer", "animation": "pulse" }));
    let wire = serde_json::to_value(&c).unwrap();
    assert_eq!(wire["props"]["animation"], "pulse");
    assert_eq!(parse("Icon", wire["props"].clone()), c);
    let wire = serde_json::to_value(parse("Stack", json!({ "animation": "none" }))).unwrap();
    assert!(wire["props"].get("animation").is_none());
}

// ---- Menu (T-1110m) -----------------------------------------------------------------------------

fn menu(props: Value) -> MenuProps {
    let Component::Menu(m) = parse("Menu", props) else {
        unreachable!()
    };
    m
}

fn menu_item(props: Value) -> MenuItemProps {
    let Component::MenuItem(m) = parse("MenuItem", props) else {
        unreachable!()
    };
    m
}

#[test]
fn a_menu_trigger_takes_a_label_an_icon_or_both() {
    let m = menu(json!({ "label": "More" }));
    assert_eq!((m.label.as_deref(), m.icon), (Some("More"), None));
    let m = menu(json!({ "icon": "more-horizontal", "accessibilityLabel": "More" }));
    assert_eq!(
        m.icon,
        Some(IconName::try_from("more-horizontal".to_owned()).unwrap())
    );
    assert_eq!(m.accessibility_label.as_deref(), Some("More"));
    let e = rejects("Menu", json!({}));
    assert!(e.starts_with("Menu.label: "), "{e}");
    rejects("Menu", json!({ "icon": "nope" }));
}

#[test]
fn a_menu_item_needs_a_label_and_defaults_to_enabled_and_not_destructive() {
    let i = menu_item(json!({ "label": "Copy" }));
    assert_eq!(i.label, "Copy");
    assert_eq!((i.icon, i.destructive, i.disabled), (None, false, false));
    let i = menu_item(
        json!({ "label": "Delete", "icon": "trash", "destructive": true, "disabled": true }),
    );
    assert_eq!((i.destructive, i.disabled), (true, true));
    assert!(i.icon.is_some());
    rejects("MenuItem", json!({}));
    rejects("MenuItem", json!({ "label": "x", "destructive": "yes" }));
    // A menu item's label is what VoiceOver reads: it takes no other.
    let parsed = Component::parse(
        "MenuItem",
        json!({ "label": "x", "accessibilityLabel": "y" }),
    )
    .unwrap();
    assert_eq!(parsed.unknown_props, ["accessibilityLabel"]);
}
