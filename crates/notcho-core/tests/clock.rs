//! `Clock` port (spec §3.2, §8.2, ADR 0004): the system adapter and the virtual clock pass one contract suite.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use notcho_core::clock::{Clock, SystemClock, VirtualClock};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn start() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_800_000_000)
}

// ---- Contract suite (Liskov): every adapter passes it -------------------------------------------

/// `pass` lets at least the given time go by on `clock`.
fn contract(clock: Arc<dyn Clock>, pass: &dyn Fn(Duration)) {
    // Monotonic never goes backwards between reads.
    let a = clock.monotonic();
    let b = clock.monotonic();
    assert!(b >= a, "monotonic went backwards: {a:?} then {b:?}");

    // Time passing moves monotonic forward by at least that much.
    pass(Duration::from_millis(5));
    let c = clock.monotonic();
    assert!(
        c >= b + Duration::from_millis(5),
        "monotonic moved {:?}, want ≥ 5 ms",
        c - b
    );

    // Wall time is after the epoch.
    assert!(clock.wall() > UNIX_EPOCH);

    // Usable from another thread (Send + Sync).
    let shared = Arc::clone(&clock);
    let later = thread::spawn(move || shared.monotonic()).join().unwrap();
    assert!(later >= c);
}

#[test]
fn system_clock_passes_the_contract() {
    contract(Arc::new(SystemClock), &thread::sleep);
}

#[test]
fn virtual_clock_passes_the_contract() {
    let clock = Arc::new(VirtualClock::new(start()));
    let driver = Arc::clone(&clock);
    contract(clock, &move |d| driver.advance(d));
}

// ---- System clock -----------------------------------------------------------------------------

#[test]
fn system_wall_clock_is_utc_now() {
    let before = SystemTime::now();
    let wall = SystemClock.wall();
    let after = SystemTime::now();
    assert!(
        before <= wall && wall <= after,
        "{before:?} <= {wall:?} <= {after:?}"
    );
}

// ---- Virtual clock ----------------------------------------------------------------------------

#[test]
fn virtual_clock_starts_at_zero_monotonic_and_the_given_wall_time() {
    let clock = VirtualClock::new(start());
    assert_eq!(clock.monotonic(), Duration::ZERO);
    assert_eq!(clock.wall(), start());
}

#[test]
fn virtual_clock_does_not_move_on_its_own() {
    let clock = VirtualClock::new(start());
    let _ = clock.monotonic();
    assert_eq!(clock.monotonic(), Duration::ZERO);
    assert_eq!(clock.wall(), start());
}

#[test]
fn advancing_by_zero_changes_nothing() {
    let clock = VirtualClock::new(start());
    clock.advance(Duration::from_secs(3));
    clock.advance(Duration::ZERO);
    assert_eq!(clock.monotonic(), Duration::from_secs(3));
    assert_eq!(clock.wall(), start() + Duration::from_secs(3));
}

#[test]
fn advances_add_up_on_both_clocks() {
    let clock = VirtualClock::new(start());
    clock.advance(Duration::from_secs(2));
    clock.advance(Duration::from_millis(500));
    assert_eq!(clock.monotonic(), Duration::from_millis(2_500));
    assert_eq!(clock.wall(), start() + Duration::from_millis(2_500));
}

#[test]
fn large_advances_of_days_are_exact() {
    let clock = VirtualClock::new(start());
    clock.advance(DAY * 400);
    clock.advance(Duration::from_nanos(1));
    assert_eq!(clock.monotonic(), DAY * 400 + Duration::from_nanos(1));
    assert_eq!(clock.wall(), start() + DAY * 400 + Duration::from_nanos(1));
}

#[test]
fn the_wall_clock_moves_by_exactly_the_time_advanced_in_steps_of_any_ns() {
    // Windows keeps a SystemTime in 100 ns units; stepping it by each frame's 16,666,667 ns would
    // drop 67 ns a step, and 1.5 s in frames would read 1,499 ms (PR #76's Windows failure).
    let clock = VirtualClock::new(start());
    for _ in 0..90 {
        clock.advance(Duration::from_nanos(16_666_667));
    }
    assert_eq!(clock.wall(), start() + Duration::from_nanos(1_500_000_030));
    assert_eq!(
        clock.wall().duration_since(start()).unwrap().as_millis(),
        1_500
    );

    // The same from a wall time the user set.
    clock.set_wall(start());
    for _ in 0..90 {
        clock.advance(Duration::from_nanos(16_666_667));
    }
    assert_eq!(clock.wall(), start() + Duration::from_nanos(1_500_000_030));
}

#[test]
fn monotonic_counts_a_simulated_sleep() {
    // ADR 0004: sleep is time passing on the sleep-counting clock, unlike std::time::Instant on macOS.
    let clock = VirtualClock::new(start());
    clock.advance(Duration::from_secs(60));
    let before_sleep = clock.monotonic();
    clock.advance(Duration::from_secs(10 * 60)); // the Mac sleeps for 10 minutes
    assert_eq!(
        clock.monotonic() - before_sleep,
        Duration::from_secs(10 * 60)
    );
    assert_eq!(clock.wall(), start() + Duration::from_secs(11 * 60));
}

#[test]
fn wall_clock_jumping_backwards_leaves_monotonic_steady() {
    let clock = VirtualClock::new(start());
    clock.advance(Duration::from_secs(30));
    clock.set_wall(start() - Duration::from_secs(3_600));
    assert_eq!(clock.wall(), start() - Duration::from_secs(3_600));
    assert_eq!(clock.monotonic(), Duration::from_secs(30));

    // Both keep running from where they are.
    clock.advance(Duration::from_secs(1));
    assert_eq!(clock.wall(), start() - Duration::from_secs(3_599));
    assert_eq!(clock.monotonic(), Duration::from_secs(31));
}

#[test]
fn wall_clock_jumping_forwards_leaves_monotonic_steady() {
    let clock = VirtualClock::new(start());
    clock.advance(Duration::from_secs(30));
    clock.set_wall(start() + DAY);
    assert_eq!(clock.wall(), start() + DAY);
    assert_eq!(clock.monotonic(), Duration::from_secs(30));
}
