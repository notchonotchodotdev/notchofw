//! The tree validator (spec §10.2) on any text, in every slot and both modes: it must never panic.
#![no_main]

use libfuzzer_sys::fuzz_target;
use notcho_protocol::tree::{Mode, Slot, validate};

fuzz_target!(|text: &str| {
    for slot in Slot::ALL {
        for mode in [Mode::Dev, Mode::Production] {
            let _ = validate(slot, text, mode);
        }
    }
});
