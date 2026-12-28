//! Typed payloads of the wire messages (spec §14.2): geometry, host events, frames, `hello`,
//! `plugin.*` and `error`. Every payload survives a JSON round trip, and JSON input goes through the
//! same checks as the constructors.

use std::collections::BTreeMap;
use std::fmt::Debug;

use notcho_protocol::bridge::{ColorScheme, NotchAppearance, Platform, Shadow};
use notcho_protocol::component::{Color, HandlerId};
use notcho_protocol::event::{
    Appearance, HostEvent, Key, KeyEvent, Modifiers, PointerEvent, PointerKind, RequestId,
    SystemEvent, UiEvent, UiValue,
};
use notcho_protocol::frame::{Animation, RenderFrame, Seq, Spring, StateFrame, VisiblePlugins};
use notcho_protocol::geometry::{DisplayId, DisplayInfo, Point, Rect, Size};
use notcho_protocol::permission::{
    Permission, PermissionDecision, PermissionRequest, Replaces, Signer,
};
use notcho_protocol::state::{NotchState, OpenedBy};
use notcho_protocol::tree::{Mode, Slot};
use notcho_protocol::wire::{
    AlertDecision, AlertReason, Arbitration, ClipboardRead, ClipboardWrite, CompactOwnership,
    DevLoad, DevReload, ErrorPayload, Hello, HostNotice, ImageReady, LogLevel, NetworkExchange,
    PermissionDismiss, PermissionSet, PlatformSet, PluginArbitration, PluginError, PluginLoaded,
    PluginLog, PluginPermissions, PluginStorage, PluginUnloaded, Severity, StorageSet, UrlOpen,
    WireError, host_event,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, from_value, json, to_value};

/// Serialize `v`, check it reads back the same, and return the JSON.
fn round_trip<T: Serialize + DeserializeOwned + PartialEq + Debug>(v: &T) -> Value {
    let json = to_value(v).unwrap();
    assert_eq!(&from_value::<T>(json.clone()).unwrap(), v, "{json}");
    json
}

fn id() -> DisplayId {
    DisplayId::new("main").unwrap()
}

fn display() -> DisplayInfo {
    DisplayInfo::new(
        id(),
        Rect::new(0.0, 0.0, 1512.0, 982.0).unwrap(),
        2.0,
        Some(Rect::new(656.0, 0.0, 200.0, 32.0).unwrap()),
        37.0,
        true,
    )
    .unwrap()
}

fn display_json() -> Value {
    json!({
        "id": "main",
        "bounds": { "x": 0.0, "y": 0.0, "width": 1512.0, "height": 982.0 },
        "scale": 2.0,
        "notch": { "x": 656.0, "y": 0.0, "width": 200.0, "height": 32.0 },
        "menuBarHeight": 37.0,
        "isBuiltin": true,
    })
}

// ---- Geometry -----------------------------------------------------------------------------------

#[test]
fn geometry_is_plain_json() {
    assert_eq!(round_trip(&display()), display_json());
    assert_eq!(
        round_trip(&Point::new(1.5, -2.0).unwrap()),
        json!({ "x": 1.5, "y": -2.0 })
    );
    assert_eq!(
        round_trip(&Size::new(3.0, 0.0).unwrap()),
        json!({ "width": 3.0, "height": 0.0 })
    );
    assert_eq!(round_trip(&id()), json!("main"));
    let external = DisplayInfo::new(
        DisplayId::new("ext").unwrap(),
        Rect::new(1512.0, -200.0, 2560.0, 1440.0).unwrap(),
        1.0,
        None,
        25.0,
        false,
    )
    .unwrap();
    assert_eq!(round_trip(&external)["notch"], Value::Null);
}

#[test]
fn json_geometry_goes_through_the_constructors_checks() {
    let with = |field: &str, value: Value| {
        let mut d = display_json();
        d[field] = value;
        d
    };
    let cases = [
        (
            with(
                "bounds",
                json!({ "x": 0, "y": 0, "width": -1, "height": 982 }),
            ),
            "width and height must not be negative",
        ),
        (
            with(
                "bounds",
                json!({ "x": 0, "y": 0, "width": 0, "height": 982 }),
            ),
            "a display must have a non-zero size",
        ),
        (with("id", json!("  ")), "a display id must not be blank"),
        (
            with("scale", json!(0)),
            "the scale must be a finite number above zero",
        ),
        (
            with("scale", json!(-2)),
            "the scale must be a finite number above zero",
        ),
        (
            with("menuBarHeight", json!(-1)),
            "the menu bar height must be between zero and the display height",
        ),
        (
            with("menuBarHeight", json!(983)),
            "the menu bar height must be between zero and the display height",
        ),
        (
            with(
                "notch",
                json!({ "x": 1400, "y": 0, "width": 200, "height": 32 }),
            ),
            "the notch must be a non-empty rect inside the display",
        ),
        (
            with(
                "notch",
                json!({ "x": 656, "y": 0, "width": 0, "height": 32 }),
            ),
            "the notch must be a non-empty rect inside the display",
        ),
    ];
    for (json, want) in cases {
        let e = from_value::<DisplayInfo>(json.clone()).unwrap_err();
        assert!(e.to_string().contains(want), "{json}: {e}");
    }
    let e = from_value::<Size>(json!({ "width": 1, "height": -0.5 })).unwrap_err();
    assert!(e.to_string().contains("must not be negative"), "{e}");
}

#[test]
fn json_cannot_carry_numbers_that_are_not_finite() {
    // serde_json refuses 1e400 rather than reading infinity, so `NotFinite` can't come from JSON.
    assert!(serde_json::from_str::<Point>(r#"{ "x": 1e400, "y": 0 }"#).is_err());
    assert!(from_value::<Point>(json!({ "x": 1 })).is_err(), "y missing");
}

// ---- Host events --------------------------------------------------------------------------------

fn every_host_event() -> Vec<HostEvent> {
    let point = Point::new(700.0, 10.0).unwrap();
    let pointer = |kind| {
        HostEvent::Pointer(PointerEvent {
            display: id(),
            kind,
        })
    };
    let key = |key, modifiers| HostEvent::Key(KeyEvent { key, modifiers });
    let ui = |value| {
        HostEvent::UiEvent(UiEvent {
            revision: 3,
            handler: HandlerId::try_from("h1".to_string()).unwrap(),
            value,
        })
    };
    let all = Modifiers {
        control: true,
        option: true,
        shift: true,
        command: true,
    };
    vec![
        HostEvent::DisplaysChanged(vec![display()]),
        HostEvent::DisplaysChanged(vec![]),
        pointer(PointerKind::Enter),
        pointer(PointerKind::Exit),
        pointer(PointerKind::Move(point)),
        pointer(PointerKind::Click(point)),
        pointer(PointerKind::ClickOutside),
        key(Key::Escape, Modifiers::default()),
        key(Key::Return, all),
        key(Key::Tab, Modifiers::default()),
        key(Key::Left, Modifiers::default()),
        key(Key::Right, Modifiers::default()),
        key(Key::Character('é'), all),
        key(Key::Function(12), Modifiers::default()),
        HostEvent::Hotkey { display: id() },
        HostEvent::Focus(true),
        HostEvent::Focus(false),
        ui(UiValue::None),
        ui(UiValue::Bool(false)),
        ui(UiValue::Number(0.25)),
        ui(UiValue::Text("hi".into())),
        HostEvent::AppearanceChanged(Appearance {
            reduce_motion: true,
            increase_contrast: false,
            locale: "ar-EG".into(),
            right_to_left: true,
            languages: vec!["ar-EG".into(), "en".into()],
            color_scheme: ColorScheme::Dark,
        }),
        HostEvent::System(SystemEvent::WillSleep),
        HostEvent::System(SystemEvent::DidWake),
        HostEvent::System(SystemEvent::ScreenLocked),
        HostEvent::System(SystemEvent::ScreenUnlocked),
        HostEvent::System(SystemEvent::ClockChanged),
        HostEvent::System(SystemEvent::FullScreenChanged {
            display: id(),
            on: true,
        }),
        HostEvent::ClipboardText {
            request_id: RequestId(7),
            text: Some("copied".into()),
        },
        HostEvent::ClipboardText {
            request_id: RequestId(8),
            text: None,
        },
        HostEvent::PermissionDecision(PermissionDecision {
            request_id: RequestId(2),
            granted: vec![Permission::NotchAlert, Permission::OpenUrl],
        }),
        HostEvent::PermissionCancelled {
            request_id: RequestId(3),
        },
        HostEvent::SelectPage {
            plugin: "com.example.a".into(),
        },
    ]
}

#[test]
fn every_host_event_round_trips() {
    for e in every_host_event() {
        round_trip(&e);
        assert_eq!(host_event(to_value(&e).unwrap()), Ok(Some(e)));
    }
}

#[test]
fn every_host_event_type_is_known() {
    let mut seen: Vec<String> = every_host_event()
        .iter()
        .map(|e| to_value(e).unwrap()["type"].as_str().unwrap().to_string())
        .collect();
    seen.dedup();
    assert_eq!(seen, HostEvent::TYPES);
}

#[test]
fn host_events_are_tagged_with_camel_case_names() {
    assert_eq!(
        to_value(HostEvent::Hotkey {
            display: DisplayId::new("A").unwrap()
        })
        .unwrap(),
        json!({ "type": "hotkey", "value": { "display": "A" } })
    );
    assert_eq!(
        to_value(HostEvent::ClipboardText {
            request_id: RequestId(7),
            text: None,
        })
        .unwrap(),
        json!({ "type": "clipboardText", "value": { "requestId": 7, "text": null } })
    );
    assert_eq!(
        to_value(HostEvent::Pointer(PointerEvent {
            display: id(),
            kind: PointerKind::Move(Point::new(1.0, 2.0).unwrap()),
        }))
        .unwrap(),
        json!({ "type": "pointer", "value": {
            "display": "main",
            "kind": { "type": "move", "value": { "x": 1.0, "y": 2.0 } },
        } })
    );
    assert_eq!(
        to_value(HostEvent::Key(KeyEvent {
            key: Key::Character('n'),
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
        }))
        .unwrap(),
        json!({ "type": "key", "value": {
            "key": { "type": "character", "value": "n" },
            "modifiers": { "control": true, "option": false, "shift": false, "command": false },
        } })
    );
    assert_eq!(
        to_value(HostEvent::PermissionDecision(PermissionDecision {
            request_id: RequestId(2),
            granted: vec![Permission::ClipboardRead],
        }))
        .unwrap(),
        json!({ "type": "permissionDecision", "value": { "requestId": 2, "granted": ["clipboard.read"] } })
    );
    assert_eq!(
        to_value(HostEvent::PermissionCancelled {
            request_id: RequestId(2)
        })
        .unwrap(),
        json!({ "type": "permissionCancelled", "value": { "requestId": 2 } })
    );
    assert_eq!(
        to_value(HostEvent::SelectPage {
            plugin: "com.example.a".into()
        })
        .unwrap(),
        json!({ "type": "selectPage", "value": { "plugin": "com.example.a" } })
    );
}

#[test]
fn an_unknown_host_event_type_is_ignored() {
    // Forward compatibility: a newer host may send events this core doesn't know.
    assert_eq!(
        host_event(json!({ "type": "batteryLow", "value": 5 })),
        Ok(None)
    );
}

#[test]
fn a_bad_host_event_is_answered_without_closing() {
    for payload in [
        json!({ "type": "focus", "value": "yes" }),
        json!({ "type": "focus" }),
        json!({ "type": "displaysChanged", "value": [{ "id": "" }] }),
        json!({ "type": 3 }),
        json!({ "value": true }),
        json!("hotkey"),
        Value::Null,
    ] {
        let e = host_event(payload.clone()).unwrap_err();
        assert!(
            matches!(e, WireError::InvalidPayload(_)),
            "{payload}: {e:?}"
        );
        assert_eq!(e.code(), "invalid-payload");
        assert!(!e.closes_connection());
        assert!(
            e.to_string().starts_with("invalid payload: "),
            "{payload}: {e}"
        );
    }
}

// ---- Frames -------------------------------------------------------------------------------------

#[test]
fn every_state_frame_round_trips() {
    let states = [
        NotchState::Hidden,
        NotchState::Idle,
        NotchState::Peek,
        NotchState::Expanding {
            opened_by: OpenedBy::User,
            focused: true,
        },
        NotchState::Expanded {
            opened_by: OpenedBy::Alert,
            focused: false,
        },
        NotchState::Collapsing,
    ];
    let animations = [
        Animation::None,
        Animation::Spring(Spring::new(0.5, 0.9)),
        Animation::CrossFade,
    ];
    for state in states {
        for animation in animations {
            round_trip(&StateFrame {
                seq: Seq::new(9),
                state,
                display: id(),
                frame: Rect::new(656.0, 0.0, 200.0, 32.0).unwrap(),
                animation,
                appearance: NotchAppearance::default(),
                visible: VisiblePlugins {
                    compact: Some("com.example.a".into()),
                    ..VisiblePlugins::default()
                },
            });
        }
    }
}

#[test]
fn a_state_frame_is_plain_json() {
    let frame = StateFrame {
        seq: Seq::new(9),
        state: NotchState::Expanded {
            opened_by: OpenedBy::User,
            focused: true,
        },
        display: id(),
        frame: Rect::new(656.0, 0.0, 200.0, 32.0).unwrap(),
        animation: Animation::Spring(Spring::default()),
        appearance: NotchAppearance {
            background: Some(Color::Hex("#000000".into())),
            shadow: Some(Shadow {
                radius: 8.0,
                opacity: 0.5,
            }),
            ..NotchAppearance::default()
        },
        visible: VisiblePlugins {
            compact: None,
            page: Some("com.example.a".into()),
            pages: vec!["com.example.a".into(), "com.example.b".into()],
        },
    };
    assert_eq!(
        to_value(&frame).unwrap(),
        json!({
            "seq": 9,
            "state": { "type": "expanded", "value": { "openedBy": "user", "focused": true } },
            "display": "main",
            "frame": { "x": 656.0, "y": 0.0, "width": 200.0, "height": 32.0 },
            "animation": { "type": "spring", "value": { "response": 0.38, "dampingFraction": 0.82 } },
            "appearance": { "background": "#000000", "shadow": { "radius": 8.0, "opacity": 0.5 } },
            "visible": {
                "compact": null,
                "page": "com.example.a",
                "pages": ["com.example.a", "com.example.b"],
            },
        })
    );
}

#[test]
fn a_state_frame_without_visible_plugins_shows_none() {
    let frame: StateFrame = from_value(json!({
        "seq": 1,
        "state": { "type": "idle" },
        "display": "main",
        "frame": { "x": 0, "y": 0, "width": 200, "height": 32 },
        "animation": { "type": "none" },
        "appearance": {},
    }))
    .unwrap();
    assert_eq!(frame.visible, VisiblePlugins::default());
}

#[test]
fn a_state_frame_from_a_core_without_pages_lists_none() {
    let frame: StateFrame = from_value(json!({
        "seq": 1,
        "state": { "type": "expanded", "value": { "openedBy": "user", "focused": false } },
        "display": "main",
        "frame": { "x": 0, "y": 0, "width": 200, "height": 32 },
        "animation": { "type": "none" },
        "appearance": {},
        "visible": { "compact": null, "page": "com.example.a" },
    }))
    .unwrap();
    assert!(frame.visible.pages.is_empty());
}

#[test]
fn a_json_spring_is_clamped_like_a_built_one() {
    let a: Animation =
        from_value(json!({ "type": "spring", "value": { "response": 5, "dampingFraction": 0 } }))
            .unwrap();
    assert_eq!(a, Animation::Spring(Spring::new(1.0, 0.5)));
}

#[test]
fn a_render_frame_serializes_to_the_tree_a_plugin_sends() {
    let input = json!({
        "revision": 4,
        "slots": {
            "compactLeading": { "type": "Icon", "props": { "name": "play" } },
            "compactTrailing": null,
            "expanded": {
                "type": "Stack",
                "key": "root",
                "props": { "spacing": 4 },
                "children": [
                    { "type": "Button", "props": { "label": "Play" }, "handlers": { "onPress": "h1" } },
                ],
            },
        },
    });
    let (frame, warnings) = RenderFrame::parse(
        Seq::new(2),
        "dev.example.music",
        &input.to_string(),
        Mode::Dev,
    )
    .unwrap();
    assert_eq!(warnings, Vec::<String>::new());
    let json = to_value(&frame).unwrap();
    assert_eq!(json["seq"], json!(2));
    assert_eq!(json["plugin"], json!("dev.example.music"));
    assert_eq!(json["slots"]["compactTrailing"], Value::Null);
    assert_eq!(json["slots"]["expanded"]["key"], json!("root"));
    assert_eq!(
        json["slots"]["expanded"]["children"][0]["handlers"],
        json!({ "onPress": "h1" })
    );
    let icon = &json["slots"]["compactLeading"];
    assert_eq!(icon["type"], json!("Icon"));
    for absent in ["key", "handlers", "children"] {
        assert!(
            icon.get(absent).is_none(),
            "{absent} is left out when empty"
        );
    }
    // What the core sends is itself a valid frame: parsing it again gives the same trees.
    let (again, warnings) = RenderFrame::parse(
        Seq::new(2),
        "dev.example.music",
        &json.to_string(),
        Mode::Dev,
    )
    .unwrap();
    assert_eq!(again, frame);
    assert_eq!(
        warnings,
        [
            "frame: unknown field `plugin` dropped",
            "frame: unknown field `seq` dropped"
        ]
    );
}

#[test]
fn a_render_frame_lists_only_the_slots_it_changes() {
    let frame = RenderFrame {
        seq: Seq::new(1),
        plugin: "p".into(),
        revision: 0,
        slots: BTreeMap::from([(Slot::Expanded, None)]),
    };
    assert_eq!(
        to_value(&frame).unwrap()["slots"],
        json!({ "expanded": null })
    );
}

// ---- hello, plugin.* and error ------------------------------------------------------------------

#[test]
fn message_payloads_round_trip() {
    assert_eq!(
        round_trip(&Hello { versions: vec![1] }),
        json!({ "versions": [1] })
    );
    assert_eq!(
        round_trip(&PluginLoaded {
            plugin: "dev.example.timer".into(),
            version: "1.2.0".into(),
        }),
        json!({ "plugin": "dev.example.timer", "version": "1.2.0" })
    );
    assert_eq!(
        round_trip(&PluginUnloaded {
            plugin: "dev.example.timer".into(),
        }),
        json!({ "plugin": "dev.example.timer" })
    );
    assert_eq!(
        round_trip(&PluginError {
            plugin: "p".into(),
            message: "boom".into(),
        }),
        json!({ "plugin": "p", "message": "boom" })
    );
    for (level, name) in [
        (LogLevel::Debug, "debug"),
        (LogLevel::Info, "info"),
        (LogLevel::Warn, "warn"),
        (LogLevel::Error, "error"),
    ] {
        assert_eq!(
            round_trip(&PluginLog {
                plugin: "p".into(),
                level,
                message: "m".into(),
            }),
            json!({ "plugin": "p", "level": name, "message": "m" })
        );
    }
}

#[test]
fn a_wire_error_becomes_an_error_payload() {
    let e = WireError::MissingId("dev.load".into());
    assert_eq!(
        round_trip(&e.payload(Some("r1".into()))),
        json!({
            "code": "missing-id",
            "message": "a `dev.load` request needs an `id`",
            "requestId": "r1",
        })
    );
    let p = WireError::TooLarge { bytes: 5, limit: 4 }.payload(None);
    assert_eq!(
        p,
        ErrorPayload {
            code: "too-large".into(),
            message: WireError::TooLarge { bytes: 5, limit: 4 }.to_string(),
            request_id: None,
        }
    );
    assert_eq!(
        round_trip(&p).get("requestId"),
        None,
        "left out when there is no request"
    );
}

// ---- host ports over the wire (T-1111) ---------------------------------------------------------

#[test]
fn host_port_calls_are_plain_json() {
    let cases = [
        (
            to_value(ClipboardRead {
                request_id: RequestId(3),
            }),
            json!({ "requestId": 3 }),
        ),
        (
            to_value(ClipboardWrite { text: "hi".into() }),
            json!({ "text": "hi" }),
        ),
        (
            to_value(UrlOpen {
                url: "https://example.com/".into(),
            }),
            json!({ "url": "https://example.com/" }),
        ),
        (
            to_value(PermissionDismiss {
                request_id: RequestId(4),
            }),
            json!({ "requestId": 4 }),
        ),
        (
            to_value(HostNotice {
                severity: Severity::Warning,
                plugin: Some("com.example.a".into()),
                message: "slow".into(),
            }),
            json!({ "severity": "warning", "plugin": "com.example.a", "message": "slow" }),
        ),
        (
            to_value(HostNotice {
                severity: Severity::Error,
                plugin: None,
                message: "bad package".into(),
            }),
            json!({ "severity": "error", "message": "bad package" }),
        ),
    ];
    for (value, expected) in cases {
        assert_eq!(value.unwrap(), expected);
    }
    round_trip(&HostNotice {
        severity: Severity::Info,
        plugin: None,
        message: "installed".into(),
    });
    round_trip(&ClipboardRead {
        request_id: RequestId(1),
    });
    round_trip(&ClipboardWrite { text: "x".into() });
    round_trip(&UrlOpen {
        url: "mailto:a@example.com".into(),
    });
    round_trip(&PermissionDismiss {
        request_id: RequestId(1),
    });
}

#[test]
fn a_permission_prompt_carries_what_the_prompt_shows() {
    let request = PermissionRequest {
        id: RequestId(9),
        plugin: "com.example.a".into(),
        name: "A".into(),
        author: None,
        version: "2.0.0".into(),
        permissions: vec![Permission::Network, Permission::NotchAlert],
        replaces: Some(Replaces {
            version: "3.0.0".into(),
            downgrade: true,
            paid: true,
        }),
        preselected: vec![Permission::Network],
        signer: None,
    };
    assert_eq!(
        round_trip(&request),
        json!({
            "id": 9, "plugin": "com.example.a", "name": "A", "version": "2.0.0",
            "permissions": ["network", "notch.alert"],
            "replaces": { "version": "3.0.0", "downgrade": true, "paid": true },
            "preselected": ["network"],
        })
    );
    let signed = PermissionRequest {
        signer: Some(Signer {
            fingerprint: "3475 0f98 bd59 fcfc".into(),
            marketplace: Some("notcho marketplace".into()),
            newly_signed: true,
        }),
        ..request.clone()
    };
    assert_eq!(
        round_trip(&signed)["signer"],
        json!({ "fingerprint": "3475 0f98 bd59 fcfc", "marketplace": "notcho marketplace", "newlySigned": true })
    );
    let verified = PermissionRequest {
        signer: Some(Signer {
            fingerprint: "3475 0f98 bd59 fcfc".into(),
            marketplace: None,
            newly_signed: false,
        }),
        ..request
    };
    assert_eq!(
        round_trip(&verified)["signer"],
        json!({ "fingerprint": "3475 0f98 bd59 fcfc", "newlySigned": false })
    );
}

#[test]
fn an_image_ready_names_its_plugin_source_size_and_where_its_pixels_are() {
    let ready = ImageReady {
        plugin: "com.example.a".into(),
        src: "https://example.com/a.png".into(),
        width: 640,
        height: 480,
        url: "/images/1.png?token=t".into(),
    };
    assert_eq!(
        round_trip(&ready),
        json!({ "plugin": "com.example.a", "src": "https://example.com/a.png",
                "width": 640, "height": 480, "url": "/images/1.png?token=t" })
    );
}

#[test]
fn plugin_storage_and_storage_set_name_the_plugin_its_values_and_an_edit() {
    let mut values = serde_json::Map::new();
    values.insert("count".into(), json!(2));
    let storage = PluginStorage {
        plugin: "com.example.a".into(),
        values: values.clone(),
        refused: None,
    };
    assert_eq!(
        round_trip(&storage),
        json!({ "plugin": "com.example.a", "values": { "count": 2 } })
    );
    let refused = PluginStorage {
        refused: Some("too big".into()),
        ..storage
    };
    assert_eq!(round_trip(&refused)["refused"], "too big");
    let set = StorageSet {
        plugin: "com.example.a".into(),
        key: "count".into(),
        value: Some("3".into()),
    };
    assert_eq!(
        round_trip(&set),
        json!({ "plugin": "com.example.a", "key": "count", "value": "3" })
    );
    let delete = StorageSet { value: None, ..set };
    assert_eq!(
        round_trip(&delete),
        json!({ "plugin": "com.example.a", "key": "count" })
    );
}

#[test]
fn platform_set_names_an_os_and_refuses_an_environment_or_an_unknown_one() {
    let set = PlatformSet {
        platform: Platform::Windows,
    };
    assert_eq!(round_trip(&set), json!({ "platform": "windows" }));
    for bad in ["simulator", "amiga"] {
        let payload = json!({ "platform": bad });
        assert!(
            serde_json::from_value::<PlatformSet>(payload).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn plugin_permissions_and_permission_set_name_the_plugin_and_its_permissions() {
    let permissions = PluginPermissions {
        plugin: "com.example.a".into(),
        declared: vec![Permission::Network, Permission::NotchAlert],
        granted: vec![Permission::Network],
    };
    assert_eq!(
        round_trip(&permissions),
        json!({ "plugin": "com.example.a", "declared": ["network", "notch.alert"],
                "granted": ["network"] })
    );
    let set = PermissionSet {
        plugin: "com.example.a".into(),
        granted: vec![],
    };
    assert_eq!(
        round_trip(&set),
        json!({ "plugin": "com.example.a", "granted": [] })
    );
}

#[test]
fn a_network_exchange_has_a_status_or_an_error_and_how_long_it_took() {
    let answered = NetworkExchange {
        plugin: "com.example.a".into(),
        method: "GET".into(),
        url: "https://example.com/".into(),
        status: Some(200),
        error: None,
        ms: 120,
    };
    assert_eq!(
        round_trip(&answered),
        json!({ "plugin": "com.example.a", "method": "GET", "url": "https://example.com/",
                "status": 200, "ms": 120 })
    );
    let failed = NetworkExchange {
        status: None,
        error: Some("blocked".into()),
        ..answered
    };
    assert_eq!(round_trip(&failed)["error"], "blocked");
    assert!(round_trip(&failed).get("status").is_none());
}

#[test]
fn arbitration_says_who_owns_the_compact_slots_and_each_plugin_s_last_alert_decision() {
    let arbitration = Arbitration {
        plugins: vec![
            PluginArbitration {
                plugin: "a".into(),
                compact: CompactOwnership::Owner,
                alert: Some(AlertDecision::Shown),
            },
            PluginArbitration {
                plugin: "b".into(),
                compact: CompactOwnership::OutRanked("a".into()),
                alert: Some(AlertDecision::Refused(AlertReason::BelowOwner("a".into()))),
            },
            PluginArbitration {
                plugin: "c".into(),
                compact: CompactOwnership::Inactive,
                alert: Some(AlertDecision::Waiting(AlertReason::FirstFrame)),
            },
            PluginArbitration {
                plugin: "d".into(),
                compact: CompactOwnership::Inactive,
                alert: None,
            },
        ],
    };
    assert_eq!(
        round_trip(&arbitration),
        json!({ "plugins": [
            { "plugin": "a", "compact": { "type": "owner" }, "alert": { "type": "shown" } },
            { "plugin": "b", "compact": { "type": "outRanked", "value": "a" },
              "alert": { "type": "refused", "value": { "type": "belowOwner", "value": "a" } } },
            { "plugin": "c", "compact": { "type": "inactive" },
              "alert": { "type": "waiting", "value": { "type": "firstFrame" } } },
            { "plugin": "d", "compact": { "type": "inactive" } },
        ] })
    );
}

// ---- dev.load -----------------------------------------------------------------------------------

#[test]
fn a_dev_load_carries_the_manifest_bundle_source_map_and_images() {
    let load: DevLoad = from_value(json!({
        "manifest": { "id": "com.example.a" },
        "bundle": "code",
        "sourceMap": "map",
        "assets": { "assets/a.png": "AAEC" },
    }))
    .unwrap();
    assert_eq!(load.manifest["id"], "com.example.a");
    assert_eq!(load.bundle, "code");
    assert_eq!(load.source_map.as_deref(), Some("map"));
    assert_eq!(load.assets["assets/a.png"], "AAEC");
    round_trip(&load);
}

#[test]
fn a_dev_load_needs_no_source_map_or_images() {
    let load: DevLoad = from_value(json!({ "manifest": {}, "bundle": "code" })).unwrap();
    assert_eq!(load.source_map, None);
    assert!(load.assets.is_empty());
    assert_eq!(
        round_trip(&load),
        json!({ "manifest": {}, "bundle": "code" }),
        "what is absent is left out"
    );
}

#[test]
fn a_dev_load_asks_for_a_hot_restart_only_when_it_says_so() {
    let load: DevLoad = from_value(json!({ "manifest": {}, "bundle": "code" })).unwrap();
    assert!(!load.restart, "a hot reload by default");
    let restart: DevLoad =
        from_value(json!({ "manifest": {}, "bundle": "code", "restart": true })).unwrap();
    assert!(restart.restart);
    assert_eq!(
        round_trip(&restart),
        json!({ "manifest": {}, "bundle": "code", "restart": true })
    );
}

#[test]
fn dev_reload_says_whether_to_restart() {
    let reload = DevReload { restart: true };
    assert_eq!(round_trip(&reload), json!({ "restart": true }));
    let plain: DevReload = from_value(json!({})).unwrap();
    assert!(!plain.restart, "a hot reload by default");
    assert!(from_value::<DevReload>(json!({ "restart": "yes" })).is_err());
}

#[test]
fn a_dev_load_without_a_bundle_is_refused() {
    let e = from_value::<DevLoad>(json!({ "manifest": {} })).unwrap_err();
    assert!(e.to_string().contains("bundle"), "{e}");
}

#[test]
fn a_dev_load_whose_manifest_is_not_an_object_is_refused() {
    for manifest in [json!("notcho.json"), json!([]), json!(null)] {
        let load = json!({ "manifest": manifest, "bundle": "code" });
        assert!(from_value::<DevLoad>(load).is_err(), "{manifest}");
    }
}

#[test]
fn a_dev_load_ignores_a_field_a_newer_cli_adds() {
    let load: DevLoad =
        from_value(json!({ "manifest": {}, "bundle": "code", "watch": true })).unwrap();
    assert_eq!(load.bundle, "code");
}

#[test]
fn a_dev_load_decodes_its_images() {
    let load: DevLoad = from_value(json!({
        "manifest": {}, "bundle": "code", "assets": { "assets/a.png": "AAEC", "assets/b.png": "" },
    }))
    .unwrap();
    let images = load.images().unwrap();
    assert_eq!(images["assets/a.png"], [0, 1, 2]);
    assert_eq!(images["assets/b.png"], [] as [u8; 0]);
}

#[test]
fn a_dev_load_image_that_is_not_base64_names_its_path() {
    let load: DevLoad = from_value(json!({
        "manifest": {}, "bundle": "code", "assets": { "assets/a.png": "AAEC", "assets/b.png": "%" },
    }))
    .unwrap();
    let e = load.images().unwrap_err();
    assert!(e.starts_with("assets: assets/b.png is not base64: "), "{e}");
}
