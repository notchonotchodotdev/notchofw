//! The wire protocol over WebSocket or stdio (spec §14.2): envelopes, `hello` negotiation and
//! request ids.

use notcho_protocol::handoff::MAX_REGISTER_BYTES;
use notcho_protocol::wire::{
    Envelope, Incoming, MAX_DEV_LOAD_BYTES, MAX_MESSAGE_BYTES, MessageType, WireError, negotiate,
    request_id, unserved,
};
use serde_json::json;

fn parse(text: &str) -> Result<Incoming, WireError> {
    Envelope::parse(text)
}

fn message(value: serde_json::Value) -> Envelope {
    match parse(&value.to_string()) {
        Ok(Incoming::Message(e)) => e,
        other => panic!("{value} should parse, got {other:?}"),
    }
}

// ---- hello --------------------------------------------------------------------------------------

#[test]
fn the_highest_common_version_wins() {
    assert_eq!(negotiate(&[1, 2, 3], &[2, 3, 4]), Ok(3));
    assert_eq!(negotiate(&[1], &[1]), Ok(1));
    assert_eq!(
        negotiate(&[3, 1, 2], &[2, 1]),
        Ok(2),
        "order doesn't matter"
    );
}

#[test]
fn no_common_version_closes_the_connection() {
    let e = negotiate(&[1], &[2, 3]).unwrap_err();
    assert_eq!(
        e,
        WireError::NoCommonVersion {
            ours: vec![1],
            theirs: vec![2, 3]
        }
    );
    assert!(e.closes_connection());
    assert_eq!(e.code(), "no-common-version");
    assert!(
        e.to_string().contains("[1]") && e.to_string().contains("[2, 3]"),
        "{e}"
    );
    assert!(negotiate(&[1], &[]).is_err());
}

// ---- Envelopes ----------------------------------------------------------------------------------

#[test]
fn an_envelope_carries_its_type_id_and_payload() {
    let e = message(
        json!({ "v": 1, "id": "r1", "type": "test.advanceTime", "payload": { "ms": 500 } }),
    );
    assert_eq!(e.v, 1);
    assert_eq!(e.id.as_deref(), Some("r1"));
    assert_eq!(e.kind, MessageType::Test("advanceTime".into()));
    assert_eq!(e.payload, json!({ "ms": 500 }));
}

#[test]
fn every_known_type_parses() {
    let cases = [
        ("hello", MessageType::Hello),
        ("host.event", MessageType::HostEvent),
        ("state.frame", MessageType::StateFrame),
        ("render.frame", MessageType::RenderFrame),
        ("plugin.loaded", MessageType::PluginLoaded),
        ("plugin.unloaded", MessageType::PluginUnloaded),
        ("plugin.error", MessageType::PluginError),
        ("plugin.log", MessageType::PluginLog),
        ("error", MessageType::Error),
        ("clipboard.read", MessageType::ClipboardRead),
        ("clipboard.write", MessageType::ClipboardWrite),
        ("url.open", MessageType::UrlOpen),
        ("permission.prompt", MessageType::PermissionPrompt),
        ("permission.dismiss", MessageType::PermissionDismiss),
        ("host.notice", MessageType::HostNotice),
        ("image.ready", MessageType::ImageReady),
        ("settings.set", MessageType::SettingsSet),
        ("plugin.permissions", MessageType::PluginPermissions),
        ("permission.set", MessageType::PermissionSet),
        ("network.exchange", MessageType::NetworkExchange),
        ("arbitration", MessageType::Arbitration),
        ("plugin.storage", MessageType::PluginStorage),
        ("storage.set", MessageType::StorageSet),
        ("platform.set", MessageType::PlatformSet),
        ("dev.reload", MessageType::DevReload),
        ("handoff.register", MessageType::HandoffRegister),
        ("handoff.unregister", MessageType::HandoffUnregister),
        ("handoff.storage", MessageType::HandoffStorage),
        ("handoff.grants", MessageType::HandoffGrants),
        ("handoff.yield", MessageType::HandoffYield),
        ("handoff.notice", MessageType::HandoffNotice),
        ("handoff.join", MessageType::HandoffJoin),
        ("handoff.outdated", MessageType::HandoffOutdated),
        ("handoff.license", MessageType::HandoffLicense),
    ];
    for (name, kind) in cases {
        let e = message(json!({ "v": 1, "type": name, "payload": null }));
        assert_eq!(e.kind, kind);
        assert_eq!(e.kind.name(), name);
    }
    for (name, kind) in [
        ("dev.load", MessageType::DevLoad),
        ("cancel", MessageType::Cancel),
    ] {
        let e = message(json!({ "v": 1, "id": "x", "type": name, "payload": null }));
        assert_eq!((e.kind.name(), e.kind), (name.to_string(), kind));
    }
    assert_eq!(MessageType::Test("grant".into()).name(), "test.grant");
}

#[test]
fn a_missing_payload_is_null() {
    assert_eq!(
        message(json!({ "v": 1, "type": "hello" })).payload,
        json!(null)
    );
}

#[test]
fn an_unknown_type_is_ignored() {
    assert_eq!(
        parse(&json!({ "v": 1, "type": "plugin.teleport", "payload": {} }).to_string()),
        Ok(Incoming::Ignored("plugin.teleport".into()))
    );
}

#[test]
fn an_unknown_request_type_is_refused_so_it_can_be_answered() {
    let e = parse(&json!({ "v": 1, "id": "r1", "type": "dev.profile", "payload": {} }).to_string())
        .unwrap_err();
    assert_eq!(e, WireError::UnknownType("dev.profile".into()));
    assert!(!e.closes_connection());
    assert_eq!(e.code(), "unknown-type");
    assert_eq!(e.to_string(), "unknown message type `dev.profile`");
}

#[test]
fn a_request_of_a_type_this_side_does_not_serve_is_answered() {
    let e = unserved(&MessageType::Test("grant".into()), Some("r2")).unwrap();
    assert_eq!(e, WireError::Unserved("test.grant".into()));
    assert!(!e.closes_connection());
    assert_eq!(e.code(), "unserved-type");
    assert_eq!(
        e.to_string(),
        "this side doesn't serve `test.grant` requests"
    );
    // Without an id nothing waits for an answer; `cancel`'s id names another request.
    assert_eq!(unserved(&MessageType::HostEvent, None), None);
    assert_eq!(unserved(&MessageType::Cancel, Some("r1")), None);
}

#[test]
fn malformed_json_closes_the_connection() {
    for bad in ["", "{", "not json", r#"{"v":1,"type":"hello""#] {
        let e = parse(bad).unwrap_err();
        assert!(matches!(e, WireError::Malformed(_)), "{bad}: {e:?}");
        assert!(e.closes_connection());
        assert_eq!(e.code(), "malformed");
        assert!(e.to_string().starts_with("malformed message: "), "{e}");
    }
}

#[test]
fn a_badly_shaped_envelope_is_malformed() {
    for bad in [
        json!([]),
        json!({ "type": "hello" }),
        json!({ "v": "1", "type": "hello" }),
        json!({ "v": 1 }),
        json!({ "v": 1, "type": 5 }),
        json!({ "v": 1, "type": "hello", "id": 7 }),
    ] {
        assert!(
            matches!(parse(&bad.to_string()), Err(WireError::Malformed(_))),
            "{bad}"
        );
    }
}

#[test]
fn a_message_over_4_mb_is_rejected_without_closing() {
    assert_eq!(MAX_MESSAGE_BYTES, 4 * 1024 * 1024);
    let base = json!({ "v": 1, "type": "hello" }).to_string();
    let exact = format!("{base}{}", " ".repeat(MAX_MESSAGE_BYTES - base.len()));
    assert!(parse(&exact).is_ok());
    let e = parse(&format!("{exact} ")).unwrap_err();
    assert_eq!(
        e,
        WireError::TooLarge {
            bytes: MAX_MESSAGE_BYTES + 1,
            limit: MAX_MESSAGE_BYTES
        }
    );
    assert!(!e.closes_connection());
    assert_eq!(e.code(), "too-large");
    assert!(e.to_string().contains("4194305"), "{e}");
    assert!(e.to_string().contains("4194304 bytes allowed"), "{e}");
    let text = "x".repeat(MAX_MESSAGE_BYTES + 1);
    assert!(
        matches!(parse(&text), Err(WireError::TooLarge { .. })),
        "too large before it is malformed"
    );
}

/// A `dev.load` of `len` bytes.
fn dev_load_of(len: usize) -> String {
    message_of("dev.load", len)
}

/// A message of type `kind` and `len` bytes.
fn message_of(kind: &str, len: usize) -> String {
    let base = json!({ "v": 1, "id": "1", "type": kind, "payload": { "bundle": "" } });
    let base = base.to_string();
    let bundle = "x".repeat(len - base.len());
    base.replace(r#""bundle":"""#, &format!(r#""bundle":"{bundle}""#))
}

#[test]
fn a_dev_load_may_carry_a_package_s_images_up_to_its_own_cap() {
    // 50 MiB of package (§12.1) in base64, and room for the JSON around it.
    assert_eq!(MAX_DEV_LOAD_BYTES, 72 * 1024 * 1024);
    let exact = dev_load_of(MAX_DEV_LOAD_BYTES);
    assert_eq!(exact.len(), MAX_DEV_LOAD_BYTES);
    assert!(matches!(parse(&exact), Ok(Incoming::Message(e)) if e.kind == MessageType::DevLoad));
    let e = parse(&dev_load_of(MAX_DEV_LOAD_BYTES + 1)).unwrap_err();
    assert_eq!(
        e,
        WireError::TooLarge {
            bytes: MAX_DEV_LOAD_BYTES + 1,
            limit: MAX_DEV_LOAD_BYTES
        }
    );
    assert!(e.to_string().contains("75497472 bytes allowed"), "{e}");
}

#[test]
fn only_a_dev_load_gets_the_larger_cap() {
    let load = dev_load_of(MAX_MESSAGE_BYTES + 1);
    let other = load.replace(r#""type":"dev.load""#, r#""type":"host.event""#);
    assert!(parse(&load).is_ok());
    assert_eq!(
        parse(&other).unwrap_err(),
        WireError::TooLarge {
            bytes: other.len(),
            limit: MAX_MESSAGE_BYTES
        }
    );
}

#[test]
fn a_refused_message_s_request_id_is_read_when_it_has_one() {
    let big = "x".repeat(MAX_MESSAGE_BYTES);
    let load = json!({ "v": 1, "id": "7", "type": "dev.load", "payload": { "bundle": big } });
    assert_eq!(request_id(&load.to_string()), Some("7".to_owned()));
    for text in [
        r#"{ "v": 1, "type": "dev.load" }"#,
        r#"{ "v": 1, "id": 7, "type": "dev.load" }"#,
        r#"{ "v": 1, "id": "7", "#,
        "[1]",
    ] {
        assert_eq!(request_id(text), None, "{text}");
    }
}

#[test]
fn an_unsupported_envelope_version_is_rejected() {
    let e = parse(&json!({ "v": 2, "type": "hello" }).to_string()).unwrap_err();
    assert_eq!(e, WireError::UnsupportedVersion(2));
    assert!(!e.closes_connection());
    assert_eq!(e.code(), "unsupported-version");
    assert!(e.to_string().contains("version 2"), "{e}");
}

#[test]
fn a_request_without_an_id_is_rejected() {
    for kind in ["dev.load", "test.advanceTime", "cancel"] {
        let e = parse(&json!({ "v": 1, "type": kind, "payload": {} }).to_string()).unwrap_err();
        assert_eq!(e, WireError::MissingId(kind.into()));
        assert!(!e.closes_connection());
        assert_eq!(e.code(), "missing-id");
        assert!(e.to_string().contains(kind), "{e}");
    }
}

// ---- Round trips --------------------------------------------------------------------------------

/// Envelopes the fuzzer once broke (fuzz/fuzz_targets/envelope.rs); fuzz/seed.rs seeds them too.
const ENVELOPE_CORPUS: &str = include_str!("fixtures/envelope-corpus.json");

#[test]
fn an_envelope_written_back_parses_to_the_same_envelope() {
    let texts: Vec<String> = serde_json::from_str(ENVELOPE_CORPUS).expect("a list of envelopes");
    assert!(!texts.is_empty());
    for text in texts {
        let Ok(Incoming::Message(envelope)) = parse(&text) else {
            panic!("{text} should parse");
        };
        let mut written =
            json!({ "v": envelope.v, "type": envelope.kind.name(), "payload": envelope.payload });
        if let Some(id) = &envelope.id {
            written["id"] = json!(id);
        }
        assert_eq!(
            parse(&written.to_string()),
            Ok(Incoming::Message(envelope)),
            "{text}"
        );
    }
}

#[test]
fn a_number_parses_to_the_nearest_float_so_it_survives_a_round_trip() {
    // Without serde_json's `float_roundtrip` both were one ulp off.
    for text in [
        "100000016750638727377249164",
        "1.0000001675063873e26",
        "0.3",
    ] {
        let exact: f64 = text.parse().expect("a float");
        assert_eq!(
            serde_json::from_str::<f64>(text).ok(),
            Some(exact),
            "{text}"
        );
        let value: serde_json::Value = serde_json::from_str(text).expect("JSON");
        assert_eq!(value.to_string().parse::<f64>().ok(), Some(exact), "{text}");
    }
}

#[test]
fn a_handoff_register_may_carry_a_package_up_to_its_own_cap() {
    // 20 MB of package (§12.1) and an icon in base64, with room for storage and the JSON.
    assert_eq!(MAX_REGISTER_BYTES, 40 * 1024 * 1024);
    let of = |len| message_of("handoff.register", len);
    let exact = of(MAX_REGISTER_BYTES);
    assert!(
        matches!(parse(&exact), Ok(Incoming::Message(e)) if e.kind == MessageType::HandoffRegister)
    );
    let over = of(MAX_REGISTER_BYTES + 1);
    assert_eq!(
        parse(&over).unwrap_err(),
        WireError::TooLarge {
            bytes: over.len(),
            limit: MAX_REGISTER_BYTES
        }
    );
}
