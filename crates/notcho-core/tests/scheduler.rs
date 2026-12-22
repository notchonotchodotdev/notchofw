//! `Scheduler` port (spec §3.2, ADR 0004): deadlines in `Clock` monotonic time, fired in deadline order.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use notcho_core::clock::{Clock, SystemClock, VirtualClock};
use notcho_core::scheduler::{ClockScheduler, Scheduler, TimerId};

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn virtual_scheduler() -> (Arc<VirtualClock>, ClockScheduler) {
    let clock = Arc::new(VirtualClock::new(UNIX_EPOCH + secs(1_800_000_000)));
    let scheduler = ClockScheduler::new(Arc::clone(&clock) as Arc<dyn Clock>);
    (clock, scheduler)
}

/// Runs one fire pass and returns the timers it fired, in order.
fn fire(scheduler: &dyn Scheduler) -> Vec<TimerId> {
    let mut fired = Vec::new();
    scheduler.fire_due(&mut |id| fired.push(id));
    fired
}

// ---- Contract suite (Liskov): every clock the scheduler runs on passes it ---------------------

/// `pass` lets at least the given time go by on the scheduler's clock.
fn contract(scheduler: Arc<dyn Scheduler>, pass: &dyn Fn(Duration)) {
    assert_eq!(scheduler.next_deadline(), None);
    assert!(fire(&*scheduler).is_empty());

    let once = scheduler.set_timeout(Duration::from_millis(1));
    let every = scheduler.set_interval(Duration::from_millis(1));
    let cancelled = scheduler.set_timeout(Duration::from_millis(1));
    let later = scheduler.set_timeout(secs(3_600));
    assert_ne!(once, every);
    scheduler.cancel(cancelled);

    pass(Duration::from_millis(2));
    assert_eq!(fire(&*scheduler), [once, every]);
    // Usable from another thread (Send + Sync); the interval re-armed, the one-shot didn't.
    let shared = Arc::clone(&scheduler);
    pass(Duration::from_millis(2));
    let fired = thread::spawn(move || fire(&*shared)).join().unwrap();
    assert_eq!(fired, [every]);

    scheduler.cancel(every);
    scheduler.cancel(later);
    assert_eq!(scheduler.next_deadline(), None);
}

#[test]
fn scheduler_on_the_system_clock_passes_the_contract() {
    contract(
        Arc::new(ClockScheduler::new(Arc::new(SystemClock))),
        &thread::sleep,
    );
}

#[test]
fn scheduler_on_the_virtual_clock_passes_the_contract() {
    let (clock, scheduler) = virtual_scheduler();
    contract(Arc::new(scheduler), &move |d| clock.advance(d));
}

// ---- One-shot and repeating timers ------------------------------------------------------------

#[test]
fn a_timeout_fires_once_at_its_deadline_and_not_before() {
    let (clock, scheduler) = virtual_scheduler();
    clock.advance(secs(5));
    let id = scheduler.set_timeout(secs(10));
    assert_eq!(scheduler.next_deadline(), Some(secs(15)));

    clock.advance(secs(10) - Duration::from_nanos(1));
    assert!(fire(&scheduler).is_empty());
    clock.advance(Duration::from_nanos(1));
    assert_eq!(fire(&scheduler), [id]);
    assert!(fire(&scheduler).is_empty());
    assert_eq!(scheduler.next_deadline(), None);
}

#[test]
fn an_interval_fires_every_period_until_cancelled() {
    let (clock, scheduler) = virtual_scheduler();
    let id = scheduler.set_interval(secs(2));
    for tick in 1..=3 {
        clock.advance(secs(2));
        assert_eq!(fire(&scheduler), [id], "tick {tick}");
        assert_eq!(scheduler.next_deadline(), Some(secs(2 * tick + 2)));
    }
    scheduler.cancel(id);
    clock.advance(secs(2));
    assert!(fire(&scheduler).is_empty());
}

#[test]
fn a_late_interval_re_arms_one_period_after_it_fired() {
    // setInterval semantics: each repeat is timed from when the last one ran.
    let (clock, scheduler) = virtual_scheduler();
    let id = scheduler.set_interval(secs(10));
    clock.advance(Duration::from_millis(10_500));
    assert_eq!(fire(&scheduler), [id]);
    assert_eq!(
        scheduler.next_deadline(),
        Some(Duration::from_millis(20_500))
    );
}

#[test]
fn a_zero_delay_timeout_is_due_now() {
    let (clock, scheduler) = virtual_scheduler();
    clock.advance(secs(7));
    let id = scheduler.set_timeout(Duration::ZERO);
    assert_eq!(scheduler.next_deadline(), Some(secs(7)));
    assert_eq!(fire(&scheduler), [id]);
}

#[test]
fn a_zero_period_interval_fires_once_per_pass() {
    let (_clock, scheduler) = virtual_scheduler();
    let id = scheduler.set_interval(Duration::ZERO);
    assert_eq!(fire(&scheduler), [id]);
    assert_eq!(fire(&scheduler), [id]);
}

#[test]
fn timer_ids_are_unique_and_never_reused() {
    let (_clock, scheduler) = virtual_scheduler();
    let a = scheduler.set_timeout(Duration::ZERO);
    fire(&scheduler);
    let b = scheduler.set_timeout(Duration::ZERO);
    let c = scheduler.set_interval(secs(1));
    assert!(a != b && b != c && a != c);
}

// ---- Ordering ---------------------------------------------------------------------------------

#[test]
fn timers_due_at_the_same_instant_fire_in_creation_order() {
    let (clock, scheduler) = virtual_scheduler();
    let a = scheduler.set_timeout(secs(3));
    let b = scheduler.set_interval(secs(3));
    let c = scheduler.set_timeout(secs(3));
    clock.advance(secs(3));
    assert_eq!(fire(&scheduler), [a, b, c]);
}

#[test]
fn creation_order_holds_however_many_timers_tie() {
    let (clock, scheduler) = virtual_scheduler();
    let ids: Vec<_> = (0..50).map(|_| scheduler.set_timeout(secs(1))).collect();
    clock.advance(secs(1));
    assert_eq!(fire(&scheduler), ids);
}

#[test]
fn timers_fire_in_deadline_order_not_creation_order() {
    let (clock, scheduler) = virtual_scheduler();
    let late = scheduler.set_timeout(secs(3));
    let early = scheduler.set_timeout(secs(1));
    let middle = scheduler.set_interval(secs(2));
    assert_eq!(scheduler.next_deadline(), Some(secs(1)));
    clock.advance(secs(3));
    assert_eq!(fire(&scheduler), [early, middle, late]);
}

// ---- Cancellation -----------------------------------------------------------------------------

#[test]
fn a_timer_cancelled_before_it_fires_never_fires() {
    let (clock, scheduler) = virtual_scheduler();
    let kept = scheduler.set_timeout(secs(1));
    let dropped = scheduler.set_timeout(secs(1));
    scheduler.cancel(dropped);
    clock.advance(secs(1));
    assert_eq!(fire(&scheduler), [kept]);
}

#[test]
fn cancelling_the_earliest_timer_moves_the_next_deadline() {
    let (_clock, scheduler) = virtual_scheduler();
    let early = scheduler.set_timeout(secs(1));
    scheduler.set_timeout(secs(5));
    scheduler.cancel(early);
    assert_eq!(scheduler.next_deadline(), Some(secs(5)));
}

#[test]
fn cancelling_an_already_cancelled_or_fired_timer_does_nothing() {
    let (clock, scheduler) = virtual_scheduler();
    let cancelled = scheduler.set_timeout(secs(1));
    let fired = scheduler.set_timeout(secs(1));
    let other = scheduler.set_timeout(secs(2));
    scheduler.cancel(cancelled);
    scheduler.cancel(cancelled);
    clock.advance(secs(1));
    assert_eq!(fire(&scheduler), [fired]);
    scheduler.cancel(fired);
    scheduler.cancel(cancelled);
    clock.advance(secs(1));
    assert_eq!(fire(&scheduler), [other]);
}

#[test]
fn a_timer_cancelled_by_an_earlier_callback_in_the_same_pass_does_not_fire() {
    let (clock, scheduler) = virtual_scheduler();
    let first = scheduler.set_timeout(secs(1));
    let second = scheduler.set_interval(secs(1));
    let third = scheduler.set_timeout(secs(1));
    clock.advance(secs(1));
    let mut fired = Vec::new();
    scheduler.fire_due(&mut |id| {
        fired.push(id);
        if id == first {
            scheduler.cancel(second);
        }
    });
    assert_eq!(fired, [first, third]);
    assert_eq!(scheduler.next_deadline(), None);
}

#[test]
fn an_interval_cancelling_itself_while_firing_stops_repeating() {
    let (clock, scheduler) = virtual_scheduler();
    let id = scheduler.set_interval(secs(1));
    clock.advance(secs(1));
    let mut fired = Vec::new();
    scheduler.fire_due(&mut |f| {
        fired.push(f);
        scheduler.cancel(f);
    });
    assert_eq!(fired, [id]);
    assert_eq!(scheduler.next_deadline(), None);
    clock.advance(secs(1));
    assert!(fire(&scheduler).is_empty());
}

#[test]
fn a_timeout_cancelling_itself_while_firing_is_harmless() {
    let (clock, scheduler) = virtual_scheduler();
    let id = scheduler.set_timeout(secs(1));
    clock.advance(secs(1));
    let mut fired = Vec::new();
    scheduler.fire_due(&mut |f| {
        fired.push(f);
        scheduler.cancel(f);
    });
    assert_eq!(fired, [id]);
}

// ---- Scheduling from inside a callback --------------------------------------------------------

#[test]
fn a_timer_scheduled_from_a_callback_fires_in_a_later_pass_even_with_zero_delay() {
    let (clock, scheduler) = virtual_scheduler();
    let outer = scheduler.set_timeout(secs(1));
    clock.advance(secs(1));
    let mut fired = Vec::new();
    let mut inner = None;
    scheduler.fire_due(&mut |id| {
        fired.push(id);
        inner = Some(scheduler.set_timeout(Duration::ZERO));
    });
    assert_eq!(fired, [outer]);
    assert_eq!(scheduler.next_deadline(), Some(secs(1)));
    assert_eq!(fire(&scheduler), [inner.unwrap()]);
}

#[test]
fn a_timer_scheduled_from_a_callback_waits_for_its_own_delay() {
    let (clock, scheduler) = virtual_scheduler();
    scheduler.set_timeout(secs(1));
    clock.advance(secs(1));
    let mut inner = None;
    scheduler.fire_due(&mut |_| inner = Some(scheduler.set_timeout(secs(4))));
    assert_eq!(scheduler.next_deadline(), Some(secs(5)));
    clock.advance(secs(4));
    assert_eq!(fire(&scheduler), [inner.unwrap()]);
}

// ---- Sleep and wake (ADR 0004) ----------------------------------------------------------------

#[test]
fn did_wake_with_nothing_pending_fires_nothing() {
    let (clock, scheduler) = virtual_scheduler();
    clock.advance(secs(3_600));
    assert!(fire(&scheduler).is_empty());
    assert_eq!(scheduler.next_deadline(), None);
}

#[test]
fn one_deadline_due_during_sleep_fires_once_on_wake() {
    let (clock, scheduler) = virtual_scheduler();
    let focus_ends = scheduler.set_timeout(secs(25 * 60));
    clock.advance(secs(20 * 60));
    clock.advance(secs(10 * 60)); // asleep for 10 minutes
    assert_eq!(fire(&scheduler), [focus_ends]);
    assert!(fire(&scheduler).is_empty());
}

#[test]
fn several_deadlines_due_during_sleep_fire_once_each_in_deadline_order() {
    let (clock, scheduler) = virtual_scheduler();
    let c = scheduler.set_timeout(secs(300));
    let a = scheduler.set_timeout(secs(100));
    let b = scheduler.set_timeout(secs(200));
    clock.advance(secs(1_000));
    assert_eq!(fire(&scheduler), [a, b, c]);
    assert!(fire(&scheduler).is_empty());
}

#[test]
fn a_deadline_due_after_wake_is_re_armed_not_fired() {
    let (clock, scheduler) = virtual_scheduler();
    let during = scheduler.set_timeout(secs(60));
    let after = scheduler.set_timeout(secs(700));
    clock.advance(secs(600));
    assert_eq!(fire(&scheduler), [during]);
    assert_eq!(scheduler.next_deadline(), Some(secs(700)));
    clock.advance(secs(100));
    assert_eq!(fire(&scheduler), [after]);
}

#[test]
fn an_interval_that_missed_many_ticks_fires_once_with_no_catch_up_storm() {
    let (clock, scheduler) = virtual_scheduler();
    let tick = scheduler.set_interval(secs(1));
    let once = scheduler.set_timeout(secs(30));
    clock.advance(secs(600)); // 600 missed ticks
    assert_eq!(fire(&scheduler), [tick, once]);
    assert!(fire(&scheduler).is_empty());
    assert_eq!(scheduler.next_deadline(), Some(secs(601)));
    clock.advance(secs(1));
    assert_eq!(fire(&scheduler), [tick]);
}

#[test]
fn a_wall_clock_jump_does_not_move_deadlines() {
    let (clock, scheduler) = virtual_scheduler();
    let id = scheduler.set_timeout(secs(60));
    clock.set_wall(SystemTime::UNIX_EPOCH + secs(4_000_000_000));
    assert!(fire(&scheduler).is_empty());
    clock.set_wall(SystemTime::UNIX_EPOCH);
    clock.advance(secs(60));
    assert_eq!(fire(&scheduler), [id]);
}

#[test]
fn clear_disarms_every_timer() {
    let (clock, scheduler) = virtual_scheduler();
    scheduler.set_timeout(secs(1));
    scheduler.set_interval(secs(2));
    scheduler.clear();
    assert_eq!(scheduler.next_deadline(), None);
    clock.advance(secs(10));
    assert!(fire(&scheduler).is_empty());
    let after = scheduler.set_timeout(secs(1));
    clock.advance(secs(1));
    assert_eq!(
        fire(&scheduler),
        vec![after],
        "new timers work after a clear"
    );
}
