//! The tree validator (spec §10.2) on any text, in every slot and both modes: it must never panic,
//! and a tree dev mode accepts, production accepts the same way (dev is only ever stricter).
#![no_main]

use libfuzzer_sys::fuzz_target;
use notcho_protocol::tree::{Mode, Slot, validate};

fuzz_target!(|text: &str| {
    for slot in Slot::ALL {
        let dev = validate(slot, text, Mode::Dev);
        let production = validate(slot, text, Mode::Production);
        if dev.is_ok() {
            assert_eq!(dev, production);
        }
    }
});
