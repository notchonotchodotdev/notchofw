//! The wire envelope parser (spec §14.2) on any text: it must never panic.
#![no_main]

use libfuzzer_sys::fuzz_target;
use notcho_protocol::wire::Envelope;

fuzz_target!(|text: &str| {
    let _ = Envelope::parse(text);
});
