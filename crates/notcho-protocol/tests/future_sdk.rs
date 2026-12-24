//! Forward compatibility (spec §10.2, §14.2, §21): what a peer or plugin built against a newer 1.x
//! protocol sends this version. The cases are the shared corpus in tests/fixtures/future-sdk.json;
//! its `$comment` explains the format.

use notcho_protocol::frame::{RenderFrame, Seq};
use notcho_protocol::manifest::Manifest;
use notcho_protocol::tree::Mode;
use notcho_protocol::wire::{
    Envelope, Hello, Incoming, MessageType, PROTOCOL_VERSIONS, PluginLog, WireError, host_event,
    negotiate,
};
use serde_json::Value;

const CORPUS: &str = include_str!("fixtures/future-sdk.json");

fn corpus() -> Value {
    serde_json::from_str(CORPUS).expect("the corpus is JSON")
}

fn cases<'a>(corpus: &'a Value, section: &str) -> &'a [Value] {
    corpus[section].as_array().expect("a list of cases")
}

fn name(case: &Value) -> &str {
    case["name"].as_str().expect("a case has a name")
}

#[test]
fn hello_agrees_on_the_highest_common_version_or_closes() {
    for case in cases(&corpus(), "hello") {
        let theirs: Vec<u32> = serde_json::from_value(case["versions"].clone()).unwrap();
        let agreed = negotiate(PROTOCOL_VERSIONS, &theirs);
        match case["agreed"].as_u64() {
            Some(v) => assert_eq!(agreed, Ok(v as u32), "{}", name(case)),
            None => {
                let e = agreed.expect_err(name(case));
                assert_eq!(Some(e.code()), case["refuse"].as_str(), "{}", name(case));
                assert!(e.closes_connection(), "{}", name(case));
            }
        }
    }
}

/// What this version makes of a message: `accepted` once its payload reads as this version's type.
fn outcome(text: &str) -> Result<&'static str, WireError> {
    let envelope = match Envelope::parse(text)? {
        Incoming::Ignored(_) => return Ok("ignored"),
        Incoming::Message(envelope) => envelope,
    };
    let payload = envelope.payload;
    let invalid = |e: serde_json::Error| WireError::InvalidPayload(e.to_string());
    match envelope.kind {
        MessageType::HostEvent => {
            if host_event(payload)?.is_none() {
                return Ok("ignored");
            }
        }
        MessageType::Hello => drop(serde_json::from_value::<Hello>(payload).map_err(invalid)?),
        MessageType::PluginLog => {
            drop(serde_json::from_value::<PluginLog>(payload).map_err(invalid)?)
        }
        other => panic!("the corpus has no `{}` case", other.name()),
    }
    Ok("accepted")
}

#[test]
fn messages_from_a_newer_peer_are_read_ignored_or_refused_as_the_spec_says() {
    let corpus = corpus();
    for case in cases(&corpus, "toCore")
        .iter()
        .chain(cases(&corpus, "toClient"))
    {
        let got = outcome(&case["message"].to_string());
        match case["expect"].as_str() {
            Some(expect) => assert_eq!(got, Ok(expect), "{}", name(case)),
            None => {
                let e = got.expect_err(name(case));
                assert_eq!(
                    Some(e.code()),
                    case["expect"]["error"].as_str(),
                    "{}",
                    name(case)
                );
                assert!(!e.closes_connection(), "{}", name(case));
            }
        }
    }
}

#[test]
fn a_newer_sdks_frame_loses_only_what_this_version_does_not_know() {
    let corpus = corpus();
    let frame = &corpus["frame"];
    let (want, none) = RenderFrame::parse(
        Seq::default(),
        "com.example.future",
        &frame["expect"]["frame"].to_string(),
        Mode::Dev,
    )
    .expect("the expected frame is valid");
    assert_eq!(none, Vec::<String>::new());
    let mut want_warnings: Vec<String> =
        serde_json::from_value(frame["expect"]["warnings"].clone()).unwrap();
    want_warnings.sort();
    for mode in [Mode::Dev, Mode::Production] {
        let (got, mut warnings) = RenderFrame::parse(
            Seq::default(),
            "com.example.future",
            &frame["rendered"].to_string(),
            mode,
        )
        .expect("a newer SDK's frame is accepted");
        assert_eq!(got, want, "{mode:?}");
        warnings.sort();
        assert_eq!(warnings, want_warnings, "{mode:?}");
    }
}

#[test]
fn a_new_value_for_a_known_prop_rejects_the_frame() {
    for case in cases(&corpus()["frame"], "refused") {
        let e = RenderFrame::parse(
            Seq::default(),
            "com.example.future",
            &case["rendered"].to_string(),
            Mode::Dev,
        )
        .expect_err(name(case));
        assert_eq!(
            Some(e.path.as_str()),
            case["path"].as_str(),
            "{}",
            name(case)
        );
        assert_eq!(e.prop.as_deref(), case["prop"].as_str(), "{}", name(case));
    }
}

#[test]
fn a_newer_sdks_manifest_is_read_but_loads_only_where_its_engines_allow() {
    let corpus = corpus();
    let manifest = &corpus["manifest"];
    let (parsed, mut warnings) = Manifest::parse(&manifest["text"].to_string()).unwrap();
    let mut want: Vec<String> = serde_json::from_value(manifest["warnings"].clone()).unwrap();
    warnings.sort();
    want.sort();
    assert_eq!(warnings, want);
    for host in cases(manifest, "loadsOn") {
        assert!(parsed.supports_host(host.as_str().unwrap()), "{host}");
    }
    for host in cases(manifest, "refusedBy") {
        assert!(!parsed.supports_host(host.as_str().unwrap()), "{host}");
    }
}
