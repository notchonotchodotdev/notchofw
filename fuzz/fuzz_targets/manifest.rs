//! The manifest validator (spec §12.2) on any text: it must never panic.
#![no_main]

use libfuzzer_sys::fuzz_target;
use notcho_protocol::manifest::Manifest;

fuzz_target!(|text: &str| {
    let _ = Manifest::parse(text);
});
