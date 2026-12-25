//! The wire envelope parser (spec §14.2) on any text: it must never panic, and a message it
//! accepts, written back as `{ v, id?, type, payload }`, parses to the same envelope.
#![no_main]

use libfuzzer_sys::fuzz_target;
use notcho_protocol::wire::{Envelope, Incoming};
use serde_json::json;

fuzz_target!(|text: &str| {
    let Ok(Incoming::Message(envelope)) = Envelope::parse(text) else {
        return;
    };
    let mut written =
        json!({ "v": envelope.v, "type": envelope.kind.name(), "payload": envelope.payload });
    if let Some(id) = &envelope.id {
        written["id"] = json!(id);
    }
    let again = Envelope::parse(&written.to_string());
    assert_eq!(again, Ok(Incoming::Message(envelope)));
});
