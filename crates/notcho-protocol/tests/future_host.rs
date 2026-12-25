//! Backward compatibility (spec §21): what a newer 1.x core gives a bundle built with this SDK.
//! The cases are the shared corpus in tests/fixtures/future-host.json, which @notcho/sdk runs; this
//! checks the corpus itself: its load info is one this version reads, and its new values are new.

use notcho_protocol::bridge::{Environment, LoadInfo, Platform};
use notcho_protocol::event::UiEvent;
use notcho_protocol::state::PublicState;
use notcho_protocol::tree::Slot;
use serde::de::DeserializeOwned;
use serde_json::Value;

const CORPUS: &str = include_str!("fixtures/future-host.json");

fn corpus() -> Value {
    serde_json::from_str(CORPUS).expect("the corpus is JSON")
}

fn reads<T: DeserializeOwned>(value: &Value) -> bool {
    serde_json::from_value::<T>(value.clone()).is_ok()
}

#[test]
fn the_newer_load_info_is_this_versions_plus_fields_it_ignores() {
    let corpus = corpus();
    let info: LoadInfo = serde_json::from_value(corpus["loadInfo"].clone()).expect("a load info");
    assert_eq!(info.host_version, "1.6.0");
    assert!(reads::<UiEvent>(&corpus["event"]));
}

#[test]
fn the_newer_states_and_slots_are_ones_this_version_lacks() {
    let corpus = corpus();
    let states = corpus["states"].as_array().expect("states");
    for case in states.iter().chain([&corpus["loadState"]]) {
        assert!(reads::<PublicState>(&case["reads"]), "{case}");
        let known = case["state"] == case["reads"];
        assert_eq!(reads::<PublicState>(&case["state"]), known, "{case}");
    }
    for slot in corpus["slots"].as_array().expect("slots") {
        assert!(Slot::ALL.iter().all(|s| s.name() != slot), "{slot}");
    }
}

#[test]
fn the_newer_platform_is_one_this_version_lacks() {
    assert!(!reads::<Platform>(&corpus()["platform"]));
}

#[test]
fn the_newer_environment_is_one_this_version_lacks() {
    assert!(!reads::<Environment>(&corpus()["environment"]));
}
