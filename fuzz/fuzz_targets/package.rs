//! The package reader (spec §12.1) on any bytes: it must never panic, and memory stays bounded,
//! which the nightly run enforces with libFuzzer's `-malloc_limit_mb`. A package it accepts holds
//! `notcho.json` and `index.js`, at most `MAX_ENTRIES` entries and at most `MAX_UNCOMPRESSED` bytes.
#![no_main]

use std::io::Cursor;

use libfuzzer_sys::fuzz_target;
use notcho_core::package::{MAX_ENTRIES, MAX_UNCOMPRESSED, ZipArchive, read_package};

fuzz_target!(|bytes: &[u8]| {
    let Ok(package) = read_package(&mut ZipArchive::new(bytes)) else {
        return;
    };
    // The zip crate's own listing is the oracle, not what the reader returned.
    let listing = zip::ZipArchive::new(Cursor::new(bytes)).expect("an accepted package is a zip");
    for required in ["notcho.json", "index.js"] {
        assert!(
            listing.index_for_name(required).is_some(),
            "{required} is missing"
        );
    }
    assert!(listing.len() <= MAX_ENTRIES);
    let total = package.manifest.len()
        + package.code.len()
        + package.source_map.as_ref().map_or(0, String::len)
        + package.assets.values().map(Vec::len).sum::<usize>();
    assert!(total as u64 <= MAX_UNCOMPRESSED);
});
