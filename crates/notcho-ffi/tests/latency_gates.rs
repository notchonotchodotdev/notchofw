//! Which of the latency bench's budgets fail it where (spec §20): `benches/latency/gates.rs`.

#[path = "../benches/latency/gates.rs"]
mod gates;

use gates::{PACING_REPORT_ONLY, pacing_report_only, passed};

#[test]
fn every_budget_holds_by_default() {
    assert!(passed(true, true, false));
    assert!(!passed(true, false, false), "frame to frame over");
    assert!(!passed(false, true, false), "core event to frame over");
}

#[test]
fn on_a_ci_vm_frame_to_frame_is_only_reported() {
    assert!(passed(true, false, true));
    assert!(passed(true, true, true));
}

#[test]
fn core_event_to_frame_holds_everywhere() {
    assert!(!passed(false, true, true));
    assert!(!passed(false, false, true));
}

#[test]
fn only_1_makes_frame_to_frame_report_only() {
    assert!(pacing_report_only(Some("1")));
    for value in [None, Some(""), Some("0"), Some("true"), Some(" 1")] {
        assert!(!pacing_report_only(value), "{value:?}");
    }
}

#[test]
fn the_switch_is_named_for_the_workflow() {
    assert_eq!(PACING_REPORT_ONLY, "NOTCHO_LATENCY_PACING_REPORT_ONLY");
}
