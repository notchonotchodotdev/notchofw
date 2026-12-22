//! A time-zone change moves neither clock: wall time is UTC, and the zone is applied only when formatting.
//! Its own test binary, so changing `TZ` races no other thread.

use std::time::{Duration, SystemTime};

use notcho_core::clock::{Clock, SystemClock};

#[test]
fn time_zone_change_moves_neither_clock() {
    let clock = SystemClock;
    let (mono, wall) = (clock.monotonic(), clock.wall());

    // SAFETY: this binary has one test and no other threads, so nothing reads the environment concurrently.
    unsafe { std::env::set_var("TZ", "Pacific/Kiritimati") }; // UTC+14

    let (mono_after, wall_after) = (clock.monotonic(), clock.wall());
    assert!(mono_after >= mono && mono_after - mono < Duration::from_secs(60));
    assert!(
        within_a_minute(wall, wall_after),
        "wall moved from {wall:?} to {wall_after:?}"
    );
    assert!(within_a_minute(wall_after, SystemTime::now()));
}

fn within_a_minute(earlier: SystemTime, later: SystemTime) -> bool {
    later
        .duration_since(earlier)
        .is_ok_and(|d| d < Duration::from_secs(60))
}
