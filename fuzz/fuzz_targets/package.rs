//! The package reader (spec §12.1) on any bytes: it must never panic, and memory stays bounded,
//! which the nightly run enforces with libFuzzer's `-malloc_limit_mb`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use notcho_core::package::{ZipArchive, read_package};

fuzz_target!(|bytes: &[u8]| {
    let _ = read_package(&mut ZipArchive::new(bytes));
});
