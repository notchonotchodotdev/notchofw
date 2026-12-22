//! `Clock` port (spec §3.2, §8.2): monotonic time that counts sleep, and UTC wall time.
//!
//! Deadlines use [`Clock::monotonic`], never `std::time::Instant`, which stops while a Mac sleeps (ADR 0004).

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

/// Monotonic and wall time.
pub trait Clock: Send + Sync {
    /// Time since an arbitrary origin, including time asleep. Never goes backwards.
    fn monotonic(&self) -> Duration;
    /// UTC wall time. Jumps when the user or NTP sets the clock; a time-zone change doesn't move it.
    fn wall(&self) -> SystemTime;
}

/// The real clock: the platform's sleep-counting monotonic clock and the system wall clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn monotonic(&self) -> Duration {
        platform::monotonic()
    }

    fn wall(&self) -> SystemTime {
        SystemTime::now()
    }
}

#[cfg(unix)]
mod platform {
    use std::time::Duration;

    // macOS: CLOCK_MONOTONIC_RAW is mach_continuous_time in ns (counts sleep, unlike CLOCK_UPTIME_RAW).
    #[cfg(target_vendor = "apple")]
    const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC_RAW;
    // Linux: CLOCK_BOOTTIME counts suspend, unlike CLOCK_MONOTONIC.
    #[cfg(not(target_vendor = "apple"))]
    const CLOCK: libc::clockid_t = libc::CLOCK_BOOTTIME;

    pub fn monotonic() -> Duration {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `ts` is a valid, writable timespec; the clock id is supported on this platform, so this can't fail.
        unsafe { libc::clock_gettime(CLOCK, &raw mut ts) };
        #[expect(
            clippy::cast_sign_loss,
            reason = "this clock is never before its origin"
        )]
        Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
    }
}

#[cfg(windows)]
mod platform {
    use std::time::Duration;

    // QueryInterruptTimePrecise counts sleep and hibernation (the Unbiased variants don't) at sub-tick resolution.
    pub fn monotonic() -> Duration {
        let mut ticks = 0u64;
        // SAFETY: `ticks` is a valid, writable u64.
        unsafe {
            windows_sys::Win32::System::WindowsProgramming::QueryInterruptTimePrecise(
                &raw mut ticks,
            )
        };
        Duration::from_nanos(ticks * 100) // 100 ns units
    }
}

/// The test fake: time moves only when told to.
#[derive(Debug)]
pub struct VirtualClock {
    now: Mutex<(Duration, SystemTime)>,
}

impl VirtualClock {
    /// Monotonic starts at zero; wall starts at `wall`.
    #[must_use]
    pub fn new(wall: SystemTime) -> Self {
        Self {
            now: Mutex::new((Duration::ZERO, wall)),
        }
    }

    /// Lets `by` pass on both clocks, as running or sleeping does.
    pub fn advance(&self, by: Duration) {
        let mut now = self.lock();
        now.0 += by;
        now.1 += by;
    }

    /// Sets the wall clock, as the user or NTP does; monotonic is untouched.
    pub fn set_wall(&self, to: SystemTime) {
        self.lock().1 = to;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, (Duration, SystemTime)> {
        // The guarded values are always consistent, so a panic elsewhere can't leave them broken.
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Clock for VirtualClock {
    fn monotonic(&self) -> Duration {
        self.lock().0
    }

    fn wall(&self) -> SystemTime {
        self.lock().1
    }
}
