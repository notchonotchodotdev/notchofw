//! The CPU budget's clock (spec §13.2, ADR 0005). The strike count is the core's (`Strikes`).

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

// Windows only, in a file of its own so the mutation run (on Linux) can leave it out
// (.cargo/mutants.toml).
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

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
