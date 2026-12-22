//! `Scheduler` port (spec §3.2, ADR 0004): one-shot and repeating timers with deadlines in [`Clock`] monotonic time.
//!
//! The scheduler never waits. Its owner sleeps until [`Scheduler::next_deadline`] (or until did-wake) and then calls
//! [`Scheduler::fire_due`], which fires every passed deadline once, in deadline order, and keeps the rest armed.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::clock::Clock;

/// A timer's handle. Ids are never reused, so cancelling a stale one is harmless.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TimerId(u64);

/// One-shot and repeating timers.
pub trait Scheduler: Send + Sync {
    /// Arms a timer that fires once, `delay` from now.
    fn set_timeout(&self, delay: Duration) -> TimerId;
    /// Arms a timer that fires every `period`, the first time `period` from now.
    fn set_interval(&self, period: Duration) -> TimerId;
    /// Disarms a timer. Does nothing if it has already fired or been cancelled.
    fn cancel(&self, id: TimerId);
    /// Disarms every timer, as when the core restarts.
    fn clear(&self);
    /// The earliest armed deadline, in [`Clock::monotonic`] time; `None` when nothing is armed.
    fn next_deadline(&self) -> Option<Duration>;
    /// Calls `fire` for each timer due now, by deadline then creation order.
    ///
    /// Timers armed during the pass, and intervals it re-arms, wait for a later pass; a timer cancelled during the
    /// pass doesn't fire. An interval fires at most once per pass, however many periods it missed.
    fn fire_due(&self, fire: &mut dyn FnMut(TimerId));
}

/// The scheduler on any [`Clock`]: on the system clock it is the real adapter, on the virtual clock the test fake.
pub struct ClockScheduler {
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    last_id: u64,
    timers: HashMap<TimerId, Timer>,
}

struct Timer {
    deadline: Duration,
    period: Option<Duration>,
}

impl ClockScheduler {
    #[must_use]
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            state: Mutex::default(),
        }
    }

    fn arm(&self, delay: Duration, period: Option<Duration>) -> TimerId {
        let deadline = self.clock.monotonic() + delay;
        let mut state = self.lock();
        state.last_id += 1;
        let id = TimerId(state.last_id);
        state.timers.insert(id, Timer { deadline, period });
        id
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // Every update leaves the map consistent, so a panic elsewhere can't leave it broken.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Scheduler for ClockScheduler {
    fn set_timeout(&self, delay: Duration) -> TimerId {
        self.arm(delay, None)
    }

    fn set_interval(&self, period: Duration) -> TimerId {
        self.arm(period, Some(period))
    }

    fn cancel(&self, id: TimerId) {
        self.lock().timers.remove(&id);
    }

    fn clear(&self) {
        self.lock().timers.clear();
    }

    fn next_deadline(&self) -> Option<Duration> {
        self.lock().timers.values().map(|t| t.deadline).min()
    }

    fn fire_due(&self, fire: &mut dyn FnMut(TimerId)) {
        let now = self.clock.monotonic();
        let mut due: Vec<_> = self
            .lock()
            .timers
            .iter()
            .filter(|(_, t)| t.deadline <= now)
            .map(|(&id, t)| (t.deadline, id))
            .collect();
        due.sort_unstable();
        for (_, id) in due {
            // Re-checked per timer, unlocked around `fire`, so callbacks can arm and cancel timers.
            let mut state = self.lock();
            let Some(timer) = state.timers.get_mut(&id) else {
                continue; // cancelled by an earlier callback in this pass
            };
            match timer.period {
                // setInterval semantics: the next repeat is timed from now, so missed periods are dropped.
                Some(period) => timer.deadline = now + period,
                None => {
                    state.timers.remove(&id);
                }
            }
            drop(state);
            fire(id);
        }
    }
}
