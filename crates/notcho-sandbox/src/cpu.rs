//! The CPU budget's clock and the strike count (spec §13.2, ADR 0005).

use std::collections::VecDeque;
use std::time::Duration;

/// CPU time the calling thread has used: the port the CPU limit is measured with. Wall time would
/// charge a plugin for time the OS gave to other threads (ADR 0005).
pub trait CpuClock: Send + Sync {
    /// CPU time used so far by the calling thread.
    fn thread_time(&self) -> Duration;
}

/// The OS's per-thread CPU clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct ThreadCpuClock;

impl CpuClock for ThreadCpuClock {
    fn thread_time(&self) -> Duration {
        platform::thread_time()
    }
}

#[cfg(unix)]
mod platform {
    use std::time::Duration;

    pub fn thread_time() -> Duration {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `ts` is a valid, writable timespec, and every Unix we build for has this clock.
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut ts) };
        #[expect(clippy::cast_sign_loss, reason = "CPU time is never negative")]
        Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
    }
}

#[cfg(windows)]
mod platform {
    use std::time::Duration;

    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};

    // shortcut: these times advance in scheduler ticks (about 15.6 ms), so a job may run up to a
    // tick past its budget; use QueryThreadCycleTime if that proves too coarse.
    pub fn thread_time() -> Duration {
        let [mut creation, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
        // SAFETY: the current-thread pseudo-handle is always valid; the FILETIMEs are writable.
        unsafe {
            GetThreadTimes(
                GetCurrentThread(),
                &raw mut creation,
                &raw mut exit,
                &raw mut kernel,
                &raw mut user,
            )
        };
        super::kernel_plus_user(
            [kernel.dwHighDateTime, kernel.dwLowDateTime],
            [user.dwHighDateTime, user.dwLowDateTime],
        )
    }
}

/// Windows' thread CPU time: kernel plus user time, each a FILETIME split into its high and low
/// halves, counting 100 ns ticks. Kept out of the Windows-only code so every platform tests it.
#[cfg_attr(
    not(windows),
    allow(dead_code, reason = "only Windows reads FILETIMEs")
)]
fn kernel_plus_user(kernel: [u32; 2], user: [u32; 2]) -> Duration {
    let ticks = |[high, low]: [u32; 2]| (u64::from(high) << 32) + u64::from(low);
    Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_filetimes_add_up_in_100_ns_ticks() {
        assert_eq!(kernel_plus_user([0, 0], [0, 0]), Duration::ZERO);
        assert_eq!(kernel_plus_user([0, 3], [0, 4]), Duration::from_nanos(700));
        assert_eq!(
            kernel_plus_user([1, 0], [0, 1]),
            Duration::from_nanos(((1 << 32) + 1) * 100)
        );
        assert_eq!(
            kernel_plus_user([0, 1], [2, 5]),
            Duration::from_nanos(((2 << 32) + 6) * 100)
        );
    }
}

/// How many interrupts within [`STRIKE_WINDOW`] suspend a plugin.
const STRIKES_TO_SUSPEND: usize = 3;

/// Interrupts older than this are forgotten.
const STRIKE_WINDOW: Duration = Duration::from_secs(60);

/// A plugin's CPU-limit interrupts. Three within one minute suspend it (spec §13.2).
#[derive(Debug, Default)]
pub struct Strikes(VecDeque<Duration>);

impl Strikes {
    /// Records an interrupt at `now` on the core's monotonic clock. Returns whether the plugin
    /// must now be suspended.
    pub fn record(&mut self, now: Duration) -> bool {
        self.0
            .retain(|&strike| now.saturating_sub(strike) < STRIKE_WINDOW);
        self.0.push_back(now);
        self.0.len() >= STRIKES_TO_SUSPEND
    }
}
