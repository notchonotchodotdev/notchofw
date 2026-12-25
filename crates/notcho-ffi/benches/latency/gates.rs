//! Which of the latency bench's budgets fail it (spec §20); `tests/latency_gates.rs` tests it.

/// Set to `1` where frame pacing measures a virtual machine, not the OS: GitHub's macOS runners
/// have no display, so there frame to frame is printed but not enforced (the nightly workflow).
pub const PACING_REPORT_ONLY: &str = "NOTCHO_LATENCY_PACING_REPORT_ONLY";

/// Whether [`PACING_REPORT_ONLY`]'s value makes frame to frame report-only: `1` only, so a typo
/// still enforces it.
pub fn pacing_report_only(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Whether the bench passes: core event to frame must be within budget everywhere; frame to
/// frame too, unless it is report-only.
pub fn passed(event_ok: bool, pacing_ok: bool, report_only: bool) -> bool {
    event_ok && (pacing_ok || report_only)
}
