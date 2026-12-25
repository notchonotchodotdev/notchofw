//! The Windows monotonic clock behind `SystemClock`.

use std::time::Duration;

// QueryInterruptTimePrecise counts sleep and hibernation (the Unbiased variants don't) at sub-tick resolution.
pub fn monotonic() -> Duration {
    let mut ticks = 0u64;
    // SAFETY: `ticks` is a valid, writable u64.
    unsafe {
        windows_sys::Win32::System::WindowsProgramming::QueryInterruptTimePrecise(&raw mut ticks)
    };
    Duration::from_nanos(ticks * 100) // 100 ns units
}
