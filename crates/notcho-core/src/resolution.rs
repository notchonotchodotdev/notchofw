//! The OS timer's resolution while a deadline is near (spec §5.1). Windows ends waits, the actor's
//! condition variable included, on the system timer tick: 15.6 ms unless a process asks for finer,
//! which left frames at 31 ms apart instead of the 60 fps limit's 16.7 ms. The actor asks for 1 ms
//! while its next deadline is within [`NEAR`] and lets go after, so an idle core costs no power.

use std::cell::Cell;
use std::time::Duration;

/// Within this of a deadline, the actor holds the fine resolution. Over 47 ms (three tick lengths),
/// so a wait that starts coarse, two thirds of the time left plus a 15.6 ms tick late, still wakes
/// before the deadline, and the waits that end the approach run fine.
pub(crate) const NEAR: Duration = Duration::from_millis(100);

/// The OS's timer resolution.
pub(crate) trait TimerResolution {
    /// Asks for the finest resolution; each call is matched by one [`Self::coarse`].
    fn fine(&self);
    /// Gives the request back.
    fn coarse(&self);
}

/// The real one: `timeBeginPeriod(1)` on Windows, per process since Windows 10 2004. Other OSes
/// already end waits within tens of microseconds, so there it does nothing.
pub(crate) struct System;

impl TimerResolution for System {
    fn fine(&self) {
        // SAFETY: no pointers; 1 ms is always in range, and `coarse` ends it with the same value.
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Media::timeBeginPeriod(1)
        };
    }

    fn coarse(&self) {
        // SAFETY: as in `fine`, which this matches.
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Media::timeEndPeriod(1)
        };
    }
}

/// Holds the fine resolution while the next deadline is near, and gives it back when dropped.
pub(crate) struct Resolution<R: TimerResolution> {
    os: R,
    held: Cell<bool>,
}

impl<R: TimerResolution> Resolution<R> {
    pub(crate) const fn new(os: R) -> Self {
        Self {
            os,
            held: Cell::new(false),
        }
    }

    /// Before each wait: `left` is the time until the next deadline, if there is one.
    pub(crate) fn before_wait(&self, left: Option<Duration>) {
        let near = left.is_some_and(|left| left < NEAR);
        if near != self.held.replace(near) {
            if near {
                self.os.fine();
            } else {
                self.os.coarse();
            }
        }
    }
}

impl<R: TimerResolution> Drop for Resolution<R> {
    fn drop(&mut self) {
        self.before_wait(None);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::time::Duration;

    use super::{NEAR, Resolution, System, TimerResolution};

    #[derive(Default)]
    struct Calls(RefCell<Vec<&'static str>>);

    impl TimerResolution for &Calls {
        fn fine(&self) {
            self.0.borrow_mut().push("fine");
        }
        fn coarse(&self) {
            self.0.borrow_mut().push("coarse");
        }
    }

    const JUST_UNDER: Duration = NEAR.checked_sub(Duration::from_nanos(1)).unwrap();

    #[test]
    fn a_near_deadline_asks_once_and_a_far_one_or_none_gives_it_back() {
        let calls = Calls::default();
        let resolution = Resolution::new(&calls);
        resolution.before_wait(Some(JUST_UNDER));
        resolution.before_wait(Some(Duration::ZERO));
        assert_eq!(*calls.0.borrow(), ["fine"]);
        resolution.before_wait(Some(NEAR));
        resolution.before_wait(None);
        assert_eq!(*calls.0.borrow(), ["fine", "coarse"]);
        resolution.before_wait(Some(Duration::from_millis(1)));
        resolution.before_wait(None);
        assert_eq!(*calls.0.borrow(), ["fine", "coarse", "fine", "coarse"]);
    }

    #[test]
    fn far_or_no_deadlines_never_ask() {
        let calls = Calls::default();
        let resolution = Resolution::new(&calls);
        resolution.before_wait(None);
        resolution.before_wait(Some(NEAR));
        resolution.before_wait(Some(Duration::from_secs(60)));
        drop(resolution);
        assert!(calls.0.borrow().is_empty());
    }

    #[test]
    fn dropped_while_held_it_gives_the_request_back() {
        let calls = Calls::default();
        let resolution = Resolution::new(&calls);
        resolution.before_wait(Some(JUST_UNDER));
        drop(resolution);
        assert_eq!(*calls.0.borrow(), ["fine", "coarse"]);
    }

    #[test]
    fn a_coarse_wait_that_starts_just_over_near_ends_before_the_deadline() {
        let tick = Duration::from_micros(15_625);
        let left = NEAR + Duration::from_nanos(1);
        assert!(left * 2 / 3 + tick < left);
    }

    #[test]
    fn the_system_resolution_can_be_asked_for_and_given_back() {
        let resolution = Resolution::new(System);
        resolution.before_wait(Some(Duration::ZERO));
        resolution.before_wait(None);
    }

    /// Windows only: held, a short condition-variable wait ends within a few ms, not on the
    /// 15.6 ms tick. The median of 21 waits against 8 ms leaves room for a loaded runner.
    #[cfg(windows)]
    #[test]
    fn held_on_windows_a_short_wait_ends_well_before_the_system_tick() {
        use std::sync::{Condvar, Mutex};
        use std::time::Instant;

        let resolution = Resolution::new(System);
        resolution.before_wait(Some(Duration::ZERO));
        let (lock, ready) = (Mutex::new(()), Condvar::new());
        let mut waits: Vec<Duration> = (0..21)
            .map(|_| {
                let guard = lock.lock().unwrap();
                let start = Instant::now();
                drop(ready.wait_timeout(guard, Duration::from_millis(1)).unwrap());
                start.elapsed()
            })
            .collect();
        waits.sort_unstable();
        assert!(waits[10] < Duration::from_millis(8), "{waits:?}");
    }
}
