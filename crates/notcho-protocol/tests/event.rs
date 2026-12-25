//! Events a host pushes into the core (spec §6), and the UI events a handler fires (§10.3).

use notcho_protocol::bridge::ColorScheme;
use notcho_protocol::event::{
    Appearance, HostEvent, Key, KeyEvent, Modifiers, PointerEvent, PointerKind, RequestId,
    SystemEvent, UiEvent, UiValue, check_value,
};
use notcho_protocol::geometry::{DisplayId, Point};
use serde_json::json;

fn ui(json: serde_json::Value) -> Result<UiEvent, serde_json::Error> {
    serde_json::from_value(json)
}

// ---- UI events ----------------------------------------------------------------------------------

#[test]
fn a_ui_event_carries_its_revision_handler_and_value() {
    let e = ui(json!({ "revision": 4, "handler": "h9", "value": 0.5 })).unwrap();
    assert_eq!(e.revision, 4);
    assert_eq!(e.handler.as_str(), "h9");
    assert_eq!(e.value, UiValue::Number(0.5));
}

#[test]
fn a_ui_event_without_a_value_has_none() {
    assert_eq!(
        ui(json!({ "revision": 0, "handler": "h" })).unwrap().value,
        UiValue::None
    );
    assert_eq!(
        ui(json!({ "revision": 0, "handler": "h", "value": null }))
            .unwrap()
            .value,
        UiValue::None
    );
}

#[test]
fn values_keep_their_json_type() {
    let value = |v| {
        ui(json!({ "revision": 0, "handler": "h", "value": v }))
            .unwrap()
            .value
    };
    assert_eq!(value(json!(true)), UiValue::Bool(true));
    assert_eq!(value(json!("hi")), UiValue::Text("hi".into()));
    assert_eq!(value(json!(3)), UiValue::Number(3.0));
}

#[test]
fn a_ui_event_without_a_revision_is_rejected() {
    let e = ui(json!({ "handler": "h", "value": 1 })).unwrap_err();
    assert!(e.to_string().contains("revision"), "{e}");
}

#[test]
fn a_ui_event_with_a_bad_field_is_rejected() {
    for bad in [
        json!({ "revision": -1, "handler": "h" }),
        json!({ "revision": 0, "handler": " " }),
        json!({ "revision": 0 }),
        json!({ "revision": 0, "handler": "h", "value": [1] }),
        json!({ "revision": 0, "handler": "h", "value": { "a": 1 } }),
    ] {
        assert!(ui(bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn a_value_must_have_the_type_its_handler_expects() {
    let ok = [
        ("Button", "onPress", UiValue::None),
        ("Pressable", "onPress", UiValue::None),
        ("MenuItem", "onSelect", UiValue::None),
        ("Toggle", "onChange", UiValue::Bool(false)),
        ("Slider", "onChange", UiValue::Number(0.5)),
        ("Slider", "onCommit", UiValue::Number(1.0)),
        ("TextField", "onChange", UiValue::Text("a".into())),
        ("TextField", "onSubmit", UiValue::Text(String::new())),
    ];
    for (component, handler, value) in ok {
        assert_eq!(
            check_value(component, handler, &value),
            Ok(()),
            "{component}.{handler}"
        );
    }
    let wrong = [
        (
            "Slider",
            "onChange",
            UiValue::Text("0.5".into()),
            "a number",
        ),
        ("Toggle", "onChange", UiValue::None, "true or false"),
        ("TextField", "onSubmit", UiValue::Number(1.0), "text"),
        ("Button", "onPress", UiValue::Bool(true), "no value"),
        ("Pressable", "onPress", UiValue::Number(1.0), "no value"),
        (
            "MenuItem",
            "onSelect",
            UiValue::Text("Copy".into()),
            "no value",
        ),
    ];
    for (component, handler, value, expected) in wrong {
        let e = check_value(component, handler, &value).unwrap_err();
        assert!(e.contains(&format!("{component}.{handler}")), "{e}");
        assert!(e.contains(expected), "{e}");
    }
}

#[test]
fn a_handler_the_component_does_not_have_is_refused() {
    let e = check_value("Text", "onPress", &UiValue::None).unwrap_err();
    assert!(e.contains("no handler `onPress`"), "{e}");
    assert!(check_value("Button", "onChange", &UiValue::None).is_err());
}

// ---- Keys ---------------------------------------------------------------------------------------

#[test]
fn a_key_event_shows_its_modifiers_in_the_standard_order() {
    let all = Modifiers {
        control: true,
        option: true,
        shift: true,
        command: true,
    };
    let cases = [
        (
            KeyEvent {
                key: Key::Character('n'),
                modifiers: Modifiers {
                    control: true,
                    option: true,
                    ..Modifiers::default()
                },
            },
            "⌃⌥N",
        ),
        (
            KeyEvent {
                key: Key::Escape,
                modifiers: Modifiers::default(),
            },
            "⎋",
        ),
        (
            KeyEvent {
                key: Key::Return,
                modifiers: Modifiers {
                    command: true,
                    ..Modifiers::default()
                },
            },
            "⌘↩",
        ),
        (
            KeyEvent {
                key: Key::Left,
                modifiers: all,
            },
            "⌃⌥⇧⌘←",
        ),
        (
            KeyEvent {
                key: Key::Right,
                modifiers: Modifiers {
                    shift: true,
                    ..Modifiers::default()
                },
            },
            "⇧→",
        ),
        (
            KeyEvent {
                key: Key::Tab,
                modifiers: Modifiers::default(),
            },
            "⇥",
        ),
        (
            KeyEvent {
                key: Key::Function(5),
                modifiers: Modifiers::default(),
            },
            "F5",
        ),
    ];
    for (event, shown) in cases {
        assert_eq!(event.to_string(), shown);
    }
}

#[test]
fn modifiers_report_whether_any_is_held() {
    assert!(Modifiers::default().is_empty());
    for m in [
        Modifiers {
            control: true,
            ..Modifiers::default()
        },
        Modifiers {
            option: true,
            ..Modifiers::default()
        },
        Modifiers {
            shift: true,
            ..Modifiers::default()
        },
        Modifiers {
            command: true,
            ..Modifiers::default()
        },
    ] {
        assert!(!m.is_empty(), "{m:?}");
    }
}

// ---- Host events --------------------------------------------------------------------------------

#[test]
fn host_events_carry_what_the_core_needs() {
    let display = DisplayId::new("built-in").unwrap();
    let events = [
        HostEvent::Pointer(PointerEvent {
            display: display.clone(),
            kind: PointerKind::Click(Point::new(1.0, 2.0).unwrap()),
        }),
        HostEvent::System(SystemEvent::FullScreenChanged {
            display: display.clone(),
            on: true,
        }),
        HostEvent::AppearanceChanged(Appearance {
            reduce_motion: true,
            increase_contrast: false,
            locale: "en-CA".into(),
            right_to_left: false,
            languages: vec!["ar-EG".into(), "en".into()],
            color_scheme: ColorScheme::Dark,
        }),
        HostEvent::ClipboardText {
            request_id: RequestId(1),
            text: None,
        },
        HostEvent::Hotkey {
            display: DisplayId::new("A").unwrap(),
        },
    ];
    assert_eq!(events.len(), 5);
    assert_ne!(
        events[3],
        HostEvent::ClipboardText {
            request_id: RequestId(2),
            text: None
        }
    );
}
