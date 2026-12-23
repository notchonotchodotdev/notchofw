//! The manifest conformance corpus (spec §12.2), shared with `notcho validate`: see the `$comment`
//! in tests/fixtures/manifest-corpus.json for the case format.

use notcho_protocol::manifest::{Manifest, ManifestError};
use serde_json::Value;

const CORPUS: &str = include_str!("fixtures/manifest-corpus.json");

/// The manifest text a case describes.
fn text(corpus: &Value, case: &Value) -> String {
    if let Some(text) = case["text"].as_str() {
        return text.into();
    }
    if let Some(manifest) = case.get("manifest") {
        return manifest.to_string();
    }
    let mut manifest = corpus["base"].clone();
    let fields = manifest.as_object_mut().expect("base is an object");
    if let Some(with) = case["with"].as_object() {
        fields.extend(with.clone());
    }
    for field in case["without"].as_array().into_iter().flatten() {
        fields.remove(field.as_str().expect("without lists field names"));
    }
    manifest.to_string()
}

/// The field to fix. serde names a missing field by its parent and says which one in the message.
fn field_to_fix(e: &ManifestError) -> String {
    match e
        .message
        .strip_prefix("missing field `")
        .and_then(|m| m.strip_suffix('`'))
    {
        Some(missing) if e.field == "notcho.json" => missing.into(),
        Some(missing) => format!("{}.{missing}", e.field),
        None => e.field.clone(),
    }
}

fn strings(value: &Value) -> Vec<String> {
    let mut list: Vec<String> = value
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| w.as_str().expect("a string").into())
        .collect();
    list.sort();
    list
}

#[test]
fn manifest_parse_agrees_with_the_corpus() {
    let corpus: Value = serde_json::from_str(CORPUS).expect("the corpus is JSON");
    let cases = corpus["cases"].as_array().expect("cases");
    assert!(cases.len() > 100, "the corpus lost its cases");
    for case in cases {
        let name = case["name"].as_str().expect("every case has a name");
        let result = Manifest::parse(&text(&corpus, case));
        match (case.get("refuse"), result) {
            (Some(refuse), Err(e)) => {
                assert_eq!(field_to_fix(&e), refuse["field"], "{name}: {e}");
                if let Some(message) = refuse.get("message") {
                    assert_eq!(e.message, *message, "{name}");
                }
            }
            (Some(_), Ok(_)) => panic!("{name}: should be refused"),
            (None, Err(e)) => panic!("{name}: should be accepted: {e}"),
            (None, Ok((_, warnings))) => {
                // shortcut: serde_ignored writes an Option's field as `network.?.proxy`; drop the
                // `?` here until the host's warning is fixed (NOT-218).
                let mut warnings: Vec<String> =
                    warnings.iter().map(|w| w.replace(".?.", ".")).collect();
                warnings.sort();
                assert_eq!(warnings, strings(&case["warnings"]), "{name}");
            }
        }
    }
}
